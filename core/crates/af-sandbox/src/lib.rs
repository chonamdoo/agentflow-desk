//! Landlock allow-list profiles, ABI probe and process supervision (design §9,
//! §20.2 PR 8).
//!
//! - [`profile`]: the verify and reviewer profiles as pure data.
//! - [`backend`]: the Landlock capability probe (ABI >= 3, scope from 6),
//!   ruleset construction and the `pre_exec` confinement (capability drop,
//!   `PR_SET_NO_NEW_PRIVS`, `landlock_restrict_self`).
//! - [`protect`]: pre-launch refusal of host configuration links into the
//!   writable set (#321).
//! - [`supervise`]: `setsid`, `(pid, start_time)`, timeout SIGTERM -> 5 s ->
//!   SIGKILL, subreaper cleanup of descendants that left the group, output
//!   limit independent of the exit status.
//!
//! There is no unconfined fallback: without a backend nothing is launched.
//! The confinement bounds filesystem access (and, with ABI >= 6, signals
//! and abstract sockets); see [`backend`] for what it does not mediate.

pub mod backend;
pub mod cgroup;
pub mod epoch;
pub mod groups;
#[cfg(target_os = "linux")]
pub mod landlock;
pub mod network;
pub mod profile;
pub mod protect;
pub mod seatbelt;
pub mod supervise;

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

pub use backend::{Backend, PrepareError, REQUIRED_ABI, SCOPE_ABI, launchable, probe};
pub use network::{ISOLATION_FAILED_ERRNO, Network};
pub use profile::{
    AgyHomeException, ManagedProtection, ManagedWorkerPaths, Profile, ProfileKind, ReviewerPaths,
    SystemView, VerifyPaths, agy_managed_worker_profile, managed_worker_profile, reviewer_profile,
    verify_profile,
};
pub use protect::{Conflict, launchable_checked};
pub use supervise::{
    KILL_GRACE, LeafAdmission, LeafCleanupStatus, LeafPostCleanup, Limits, Outcome,
    PostCleanupReason, SpawnedPgrp, StdioMode, current_user_login_shell, flock_exclusive_slice,
    ignore_sigpipe_and_sighup, interrupt_handlers, interrupted, run_admitted_in_leaf,
    spawn_detached, spawn_detached_with_input, spawn_pgrp_piped, spawn_with_pdeathsig,
    still_running, terminate_pgrp_quiescent,
};

/// All disable switches (`AF_TEST_DISABLE`) registered by CONTRACTS.md §13.
#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "test-seams"))]
const KNOWN_DISABLE_DEVICES: &[&str] = &[
    "sweep",
    "guard",
    "timer",
    "sup_watch",
    "spawn_gate",
    "cgroup_kill",
    "intent",
    "lock_evidence",
    "frozen_wait",
    "pre_record_kill",
    "gate_recheck",
    "commit_gate",
    "relock_recheck",
    "landlock",
    "control_leaf",
    "sweep_handover",
    "sweep_requests",
    "run_scope_pin",
    "intent_fsync",
    "guard_validity",
    "inleaf_no_sweep",
    "empty_under_lock",
    "sup_identity",
    "gate_live_sup",
    "start_scope",
    "start_scope_unique",
    "origin_single_run",
    "relay_capability",
    "pin_verb_guard",
    "apply_human_only",
    "req_owner_check",
    "recheck_empty",
    "hold_obligation",
    "obligation_paused",
    "final_check_lock",
    "observe_mode",
    "disposable_checkout",
    "observe_order",
    "reexec",
    "worker_env",
    "fixed_root",
    "worker_dedicated_pgrp",
    "surface_neutral",
    "state_root_pin",
    "auto_register",
    "guard_parallel_reconcile",
    "start_common_checks",
    "kit_check",
    "embedded_routing_table",
    "task_gate",
    "runtasks_outside",
    "pause_cancels_tasks",
    "hold_drain",
    "global_guard",
    "clear_needs_drain",
    "role_gate_hold",
    "remote_quoting",
    "remote_principal_check",
];

#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "test-seams"))]
fn parse_disable_spec(spec: Option<&str>, device: &str) -> std::io::Result<bool> {
    if !KNOWN_DISABLE_DEVICES.contains(&device) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("unknown AF_TEST_DISABLE query device: {device}"),
        ));
    }
    let Some(spec) = spec.filter(|v| !v.trim().is_empty()) else {
        return Ok(false);
    };
    let mut matched = false;
    for raw in spec.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "empty device segment in AF_TEST_DISABLE",
            ));
        }
        if !KNOWN_DISABLE_DEVICES.contains(&token) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("unknown device in AF_TEST_DISABLE: {token}"),
            ));
        }
        if token == device {
            matched = true;
        }
    }
    Ok(matched)
}

/// Test-only disable seam (`AF_TEST_DISABLE=<comma-separated>`). Compiled out
/// completely in default builds so no new `AF_TEST_*` strings exist in release
/// binaries. Validates device names against CONTRACTS.md §13 so typos fail
/// loudly rather than silently returning `false`.
#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "test-seams"))]
pub(crate) fn seam_disabled_checked(device: &str) -> std::io::Result<bool> {
    let Some(raw) = std::env::var_os("AF_TEST_DISABLE") else {
        return parse_disable_spec(None, device);
    };
    let spec = raw.into_string().map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "non-UTF-8 value in AF_TEST_DISABLE",
        )
    })?;
    parse_disable_spec(Some(&spec), device)
}

#[cfg(not(all(any(target_os = "linux", target_os = "macos"), feature = "test-seams")))]
#[inline]
pub(crate) fn seam_disabled_checked(_device: &str) -> std::io::Result<bool> {
    Ok(false)
}

/// Why a sandboxed execution did not start.
#[derive(Debug)]
pub enum ExecError {
    /// No Landlock backend (or ABI below the minimum).
    Unavailable(Backend),
    /// A protected host configuration name resolves into the writable set.
    Protected(Conflict),
    Prepare(PrepareError),
    Io(std::io::Error),
}

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecError::Unavailable(backend) => match backend.abi() {
                None if cfg!(target_os = "macos") => {
                    write!(
                        f,
                        "sandbox backend unavailable: {} does not run",
                        seatbelt::SANDBOX_EXEC
                    )
                }
                Some(abi) => write!(
                    f,
                    "sandbox backend unavailable: landlock abi {abi} < {REQUIRED_ABI}"
                ),
                None => write!(f, "sandbox backend unavailable: landlock not supported"),
            },
            ExecError::Protected(conflict) => write!(f, "{conflict}"),
            ExecError::Prepare(error) => write!(f, "{error}"),
            ExecError::Io(error) => write!(f, "sandbox supervision: {error}"),
        }
    }
}

fn entry_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    names
}

/// The names that exist under `/` and `/etc` on this host.
pub fn system_view() -> SystemView {
    SystemView {
        root_entries: entry_names(Path::new("/")),
        etc_entries: entry_names(Path::new("/etc")),
    }
}

/// Run `argv` confined by `profile` under supervision. `protected_parents`
/// are the directories whose host configuration names must not resolve into
/// the profile's writable set (refused before anything runs).
pub fn execute(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
) -> Result<Outcome, ExecError> {
    execute_observed(
        backend,
        profile,
        protected_parents,
        argv,
        limits,
        &mut |_, _| {},
    )
}

/// [`execute`], telling `on_start` the confined child's `(pid, start_time)`.
pub fn execute_observed(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    on_start: &mut dyn FnMut(u32, Option<u64>),
) -> Result<Outcome, ExecError> {
    execute_started(
        backend,
        profile,
        protected_parents,
        argv,
        limits,
        Start::<()>::Observed(on_start),
        || Ok(()),
    )
}

/// Grade A in-worker-leaf [`execute`] (CONTRACTS.md §4.3(3)): never calls
/// `PR_SET_CHILD_SUBREAPER` or adopted-child PID kills; signals strictly `-pgid`.
pub fn execute_in_worker_leaf(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
) -> Result<Outcome, ExecError> {
    execute_observed_in_worker_leaf(
        backend,
        profile,
        protected_parents,
        argv,
        limits,
        &mut |_, _| {},
    )
}

/// Grade A in-worker-leaf [`execute_observed`] (CONTRACTS.md §4.3(3)): never calls
/// `PR_SET_CHILD_SUBREAPER` or adopted-child PID kills; signals strictly `-pgid`.
pub fn execute_observed_in_worker_leaf(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    on_start: &mut dyn FnMut(u32, Option<u64>),
) -> Result<Outcome, ExecError> {
    execute_started(
        backend,
        profile,
        protected_parents,
        argv,
        limits,
        Start::<()>::ObservedPgidOnly(on_start),
        || Ok(()),
    )
}

pub struct ObservedLaunch<'a> {
    pub in_worker_leaf: bool,
    pub on_start: &'a mut dyn FnMut(u32, Option<u64>),
    pub before_spawn: &'a mut dyn FnMut() -> std::io::Result<()>,
}

pub fn execute_observed_checked(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    launch: ObservedLaunch<'_>,
) -> Result<Outcome, ExecError> {
    let start = if launch.in_worker_leaf {
        Start::<()>::ObservedPgidOnly(launch.on_start)
    } else {
        Start::<()>::Observed(launch.on_start)
    };
    execute_started(
        backend,
        profile,
        protected_parents,
        argv,
        limits,
        start,
        launch.before_spawn,
    )
}

/// [`execute`] with a pre-exec ownership admission gate (§7.1a). Backend and
/// protected-path checks finish before a child is created; its callback must
/// durably publish exclusive ownership before returning success.
pub fn execute_admitted(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    admit: &mut (dyn FnMut(supervise::ProcessIdentity) -> std::io::Result<()> + Send),
) -> Result<Outcome, ExecError> {
    execute_admitted_with_guard(backend, profile, protected_parents, argv, limits, admit)
}

pub fn execute_admitted_with_guard<G>(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    admit: &mut (dyn FnMut(supervise::ProcessIdentity) -> std::io::Result<G> + Send),
) -> Result<Outcome, ExecError> {
    execute_started(
        backend,
        profile,
        protected_parents,
        argv,
        limits,
        Start::Admitted(admit),
        || Ok(()),
    )
}

fn prepare_checked_command(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    env_overrides: &[(String, String)],
) -> Result<(backend::Prepared, Command), ExecError> {
    let Some((program, args)) = argv.split_first() else {
        return Err(ExecError::Io(std::io::Error::other("empty argv")));
    };
    let prepared =
        backend::prepare(backend, profile, protected_parents).map_err(ExecError::Prepare)?;
    protect::check(protected_parents, prepared.writable_roots()).map_err(ExecError::Protected)?;
    protect::check_roots(&profile.protected_roots, prepared.writable_roots())
        .map_err(ExecError::Protected)?;
    protect::check_optional_roots(&profile.optional_deny_writes, prepared.writable_roots())
        .map_err(ExecError::Protected)?;
    let (program, args) = prepared.command_line(program, args);
    let mut command = Command::new(program);
    command.args(args).current_dir(&profile.cwd);
    if !profile.inherit_env {
        command.env_clear();
    }
    for (key, value) in env_overrides {
        command.env(key, value);
    }
    for (key, value) in &profile.env {
        command.env(key, value);
    }
    Ok((prepared, command))
}

/// [`execute_admitted`] inside a Grade A cgroup v2 [`cgroup::Leaf`] (CONTRACTS.md
/// §4.5, §5.1, §5.4). Forks on the calling thread, joins the leaf before `exec`,
/// applies profile confinement (and optional §5.4 cgroup2 write-blocking +
/// `clone3 -> ENOSYS` seccomp filter), verifies exact child membership in
/// `leaf.members()`, runs `admit` -> transmits byte `1` -> optional
/// `after_admit_byte`, and performs post-admission cleanup strictly through
/// `leaf_opts.post_cleanup` (`Direct` or §4.5 `Verified` hook).
pub fn execute_admitted_in_leaf(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    leaf_opts: supervise::LeafAdmission<'_>,
    admit: &mut (dyn FnMut(supervise::ProcessIdentity) -> std::io::Result<()> + Send),
) -> Result<Outcome, ExecError> {
    if profile.kind == ProfileKind::ManagedWorker
        && (profile.protected_roots.is_empty() || profile.inherit_env || !leaf_opts.confine)
    {
        return Err(ExecError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "managed worker requires pre-exec ownership, external protection, explicit environment and cgroup write confinement",
        )));
    }
    if !backend.is_available() {
        return Err(ExecError::Unavailable(backend));
    }
    let (mut prepared, command) =
        prepare_checked_command(backend, profile, protected_parents, argv, &[])?;
    // SAFETY: `Prepared::confine_in_child` is pre-built before `fork` and only
    // invokes async-signal-safe syscalls with zero heap allocation on success.
    unsafe {
        supervise::run_admitted_in_leaf_with_confinement(
            command,
            limits,
            leaf_opts,
            move || prepared.confine_in_child(),
            profile.kind == ProfileKind::ManagedWorker,
            admit,
        )
    }
    .map_err(ExecError::Io)
}

pub fn execute_admitted_in_group(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    group_opts: supervise::GroupAdmission<'_>,
    admit: &mut (dyn FnMut(supervise::ProcessIdentity) -> std::io::Result<()> + Send),
) -> Result<Outcome, ExecError> {
    if profile.kind == ProfileKind::ManagedWorker
        && (profile.protected_roots.is_empty() || profile.inherit_env)
    {
        return Err(ExecError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "managed worker requires pre-exec ownership, external protection and explicit environment",
        )));
    }
    if !backend.is_available() {
        return Err(ExecError::Unavailable(backend));
    }
    let (mut prepared, command) =
        prepare_checked_command(backend, profile, protected_parents, argv, &[])?;
    supervise::run_admitted_in_group_confined(
        command,
        limits,
        group_opts,
        move || prepared.confine_in_child(),
        admit,
    )
    .map_err(ExecError::Io)
}

enum Start<'a, G> {
    Observed(&'a mut dyn FnMut(u32, Option<u64>)),
    ObservedPgidOnly(&'a mut dyn FnMut(u32, Option<u64>)),
    Admitted(supervise::Admission<'a, G>),
}

fn execute_started<G>(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    limits: Limits,
    start: Start<'_, G>,
    before_spawn: impl FnOnce() -> std::io::Result<()>,
) -> Result<Outcome, ExecError> {
    if profile.kind == ProfileKind::ManagedWorker
        && (!matches!(&start, Start::Admitted(_))
            || profile.protected_roots.is_empty()
            || profile.inherit_env)
    {
        return Err(ExecError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "managed worker requires pre-exec ownership, external protection and explicit environment",
        )));
    }
    if !backend.is_available() {
        return Err(ExecError::Unavailable(backend));
    }
    let (mut prepared, command) =
        prepare_checked_command(backend, profile, protected_parents, argv, &[])?;
    before_spawn().map_err(ExecError::Io)?;
    match start {
        Start::Observed(on_start) => supervise::run_observed(
            command,
            limits,
            move || prepared.confine_in_child(),
            on_start,
        ),
        Start::ObservedPgidOnly(on_start) => supervise::run_observed_pgid_only(
            command,
            limits,
            move || prepared.confine_in_child(),
            on_start,
        ),
        Start::Admitted(admit) => supervise::run_admitted_with_guard(
            command,
            limits,
            move || prepared.confine_in_child(),
            admit,
        ),
    }
    .map_err(ExecError::Io)
}

pub fn spawn_confined_pgrp_piped(
    backend: Backend,
    profile: &Profile,
    protected_parents: &[std::path::PathBuf],
    argv: &[OsString],
    env_overrides: &[(String, String)],
) -> Result<SpawnedPgrp, ExecError> {
    if profile.kind == ProfileKind::ManagedWorker {
        if profile.protected_roots.is_empty() || profile.inherit_env {
            return Err(ExecError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "managed worker requires external protection and explicit environment",
            )));
        }
        let supported = match backend {
            Backend::Seatbelt => true,
            Backend::Landlock { abi } => abi >= SCOPE_ABI,
            Backend::Unavailable { .. } => false,
        };
        if !supported {
            return Err(ExecError::Unavailable(backend));
        }
    } else if !backend.is_available() {
        return Err(ExecError::Unavailable(backend));
    }
    let (mut prepared, command) =
        prepare_checked_command(backend, profile, protected_parents, argv, env_overrides)?;
    // SAFETY: `Prepared::confine_in_child` is pre-built before `fork` and only
    // invokes async-signal-safe syscalls with zero heap allocation on success.
    unsafe {
        supervise::spawn_pgrp_piped_with_confinement(command, move || prepared.confine_in_child())
    }
    .map_err(ExecError::Io)
}

/// Symbolic name of an errno reported by a failed spawn.
pub fn errno_name(errno: i32) -> String {
    let known = [
        (libc::ENOENT, "ENOENT"),
        (libc::EACCES, "EACCES"),
        (libc::ENOEXEC, "ENOEXEC"),
        (libc::EPERM, "EPERM"),
        (libc::ENOTDIR, "ENOTDIR"),
        (libc::ELOOP, "ELOOP"),
        (libc::E2BIG, "E2BIG"),
        (libc::EINVAL, "EINVAL"),
        (libc::ENOSPC, "ENOSPC"),
        (libc::EUSERS, "EUSERS"),
        (libc::ETXTBSY, "ETXTBSY"),
        (libc::ENOMEM, "ENOMEM"),
        (backend::RESTRICT_FAILED_ERRNO, "sandbox_restrict_failed"),
        (network::ISOLATION_FAILED_ERRNO, "network_isolation_failed"),
    ];
    known
        .iter()
        .find(|(code, _)| *code == errno)
        .map_or_else(|| format!("errno_{errno}"), |(_, name)| (*name).to_owned())
}

/// A JSON string literal for raw bytes (invalid UTF-8 replaced by U+FFFD).
pub fn json_string(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_opt<T: std::fmt::Display>(value: Option<T>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| v.to_string())
}

/// The probe as one JSON object with sorted keys.
pub fn probe_json(backend: Backend) -> String {
    let profiles: Vec<String> = launchable(backend, ProfileKind::DIAGNOSTIC.to_vec())
        .iter()
        .map(|kind| format!("\"{}\"", kind.name()))
        .collect();
    let name = backend
        .name()
        .map_or_else(|| "null".to_owned(), |n| format!("\"{n}\""));
    format!(
        "{{\"abi\": {}, \"backend\": {name}, \"launchable_profiles\": [{}], \"required_abi\": {REQUIRED_ABI}, \"scope\": {}}}",
        json_opt(backend.abi()),
        profiles.join(", "),
        backend.scope(),
    )
}

/// The outcome as one JSON object with sorted keys.
pub fn outcome_json(kind: ProfileKind, backend: Backend, outcome: &Outcome) -> String {
    let spawn_error = outcome
        .spawn_errno
        .map(|errno| json_string(errno_name(errno).as_bytes()));
    format!(
        concat!(
            "{{\"abi\": {}, \"exit_code\": {}, \"output_truncated\": {}, \"pgid\": {}, ",
            "\"pid\": {}, \"profile\": \"{}\", \"scope\": {}, \"signal\": {}, \"spawn_error\": {}, ",
            "\"start_time\": {}, \"stderr\": {}, \"stdout\": {}, \"timed_out\": {}, \"unreaped\": {}}}"
        ),
        json_opt(backend.abi()),
        json_opt(outcome.exit_code),
        outcome.output_truncated,
        json_opt(outcome.pgid),
        json_opt(outcome.pid),
        kind.name(),
        backend.scope(),
        json_opt(outcome.signal),
        json_opt(spawn_error),
        json_opt(outcome.start_time),
        json_string(&outcome.stderr),
        json_string(&outcome.stdout),
        outcome.timed_out,
        outcome.unreaped,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_managed_profile_requires_pre_exec_owner_and_protection() {
        let mut profile = reviewer_profile(
            &ReviewerPaths {
                checkout: "/".into(),
                scratch: "/tmp/private-worker".into(),
                provider_state: "/tmp/private-home".into(),
                toolchain_dirs: Vec::new(),
                input_files: Vec::new(),
            },
            &system_view(),
        );
        profile.kind = ProfileKind::ManagedWorker;
        let limits = Limits {
            timeout: std::time::Duration::from_secs(1),
            grace: KILL_GRACE,
            output_limit: 1024,
        };
        let mut called = false;
        let observed = execute_observed(
            Backend::Unavailable { abi: None },
            &profile,
            &[],
            &["/bin/true".into()],
            limits,
            &mut |_, _| called = true,
        );
        assert!(!called);
        assert!(
            matches!(observed, Err(ExecError::Io(ref e)) if e.kind() == std::io::ErrorKind::InvalidInput),
            "{observed:?}"
        );
        let admitted = execute_admitted(
            Backend::Unavailable { abi: None },
            &profile,
            &[],
            &["/bin/true".into()],
            limits,
            &mut |_| {
                called = true;
                Ok(())
            },
        );
        assert!(!called);
        assert!(
            matches!(admitted, Err(ExecError::Io(ref e)) if e.kind() == std::io::ErrorKind::InvalidInput),
            "{admitted:?}"
        );
    }

    #[test]
    fn probe_without_backend_lists_no_launchable_profile() {
        assert_eq!(
            probe_json(backend::classify_abi(0)),
            "{\"abi\": null, \"backend\": null, \"launchable_profiles\": [], \"required_abi\": 3, \"scope\": false}"
        );
        assert_eq!(
            probe_json(backend::classify_abi(2)),
            "{\"abi\": 2, \"backend\": null, \"launchable_profiles\": [], \"required_abi\": 3, \"scope\": false}"
        );
        assert_eq!(
            probe_json(backend::classify_abi(4)),
            "{\"abi\": 4, \"backend\": \"landlock\", \"launchable_profiles\": [\"reviewer\", \"verify\"], \"required_abi\": 3, \"scope\": false}"
        );
        assert_eq!(
            probe_json(backend::classify_abi(7)),
            "{\"abi\": 7, \"backend\": \"landlock\", \"launchable_profiles\": [\"reviewer\", \"verify\"], \"required_abi\": 3, \"scope\": true}"
        );
    }

    #[test]
    fn execute_refuses_to_run_without_a_backend() {
        let profile = reviewer_profile(
            &ReviewerPaths {
                checkout: "/".into(),
                scratch: "/nonexistent-fixture-scratch".into(),
                provider_state: "/nonexistent-fixture-state".into(),
                toolchain_dirs: Vec::new(),
                input_files: Vec::new(),
            },
            &system_view(),
        );
        let limits = Limits {
            timeout: std::time::Duration::from_secs(1),
            grace: KILL_GRACE,
            output_limit: 16,
        };
        for unavailable in [backend::classify_abi(0), backend::classify_abi(2)] {
            let result = execute(unavailable, &profile, &[], &["/bin/true".into()], limits);
            assert!(matches!(result, Err(ExecError::Unavailable(_))));
            let mut admitted = false;
            let result = execute_admitted(
                unavailable,
                &profile,
                &[],
                &["/bin/true".into()],
                limits,
                &mut |_| {
                    admitted = true;
                    Ok(())
                },
            );
            assert!(matches!(result, Err(ExecError::Unavailable(_))));
            assert!(
                !admitted,
                "unavailable sandbox must not claim launch ownership"
            );
        }
    }

    #[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "test-seams"))]
    #[test]
    fn seam_disable_parser_validates_known_devices() {
        assert!(!parse_disable_spec(None, "landlock").unwrap());
        assert!(!parse_disable_spec(Some("   "), "landlock").unwrap());
        assert!(parse_disable_spec(Some("start_scope_unique"), "start_scope_unique").unwrap());
        assert!(parse_disable_spec(Some("pin_verb_guard"), "pin_verb_guard").unwrap());
        assert!(parse_disable_spec(Some("apply_human_only"), "apply_human_only").unwrap());
        assert!(parse_disable_spec(Some("pin_write_guard"), "landlock").is_err());
        assert!(parse_disable_spec(Some("landlock"), "landlock").unwrap());
        assert!(parse_disable_spec(Some("guard, landlock"), "landlock").unwrap());
        assert!(!parse_disable_spec(Some("guard"), "landlock").unwrap());
        assert!(parse_disable_spec(Some("bogus_device"), "landlock").is_err());
        assert!(parse_disable_spec(Some("landlock,,guard"), "landlock").is_err());
        assert!(parse_disable_spec(Some(",landlock"), "landlock").is_err());
    }

    #[test]
    fn json_strings_escape_controls_and_replace_invalid_utf8() {
        assert_eq!(json_string(b"a\"b\\c\n\x01"), "\"a\\\"b\\\\c\\n\\u0001\"");
        assert_eq!(json_string(b"\xff"), "\"\u{fffd}\"");
    }

    #[test]
    fn errno_names_cover_exec_failures_and_confinement() {
        assert_eq!(errno_name(libc::ENOENT), "ENOENT");
        assert_eq!(
            errno_name(backend::RESTRICT_FAILED_ERRNO),
            "sandbox_restrict_failed"
        );
        assert_eq!(errno_name(9999), "errno_9999");
        assert_eq!(
            errno_name(network::ISOLATION_FAILED_ERRNO),
            "network_isolation_failed"
        );
        assert_eq!(errno_name(libc::EPERM), "EPERM");
    }

    /// macOS Seatbelt (§32.x feat/1b-darwin-port step 3): a verify-shaped
    /// profile reads only its rules, writes only its writable roots, keeps a
    /// protected host configuration name unwritable even inside a writable
    /// root, and an isolated child has no network. Runs on the macOS CI
    /// runner only.
    #[cfg(target_os = "macos")]
    #[test]
    fn seatbelt_confines_reads_writes_protected_names_and_network() {
        let backend = backend::probe();
        assert_eq!(backend, Backend::Seatbelt, "sandbox-exec must run on macOS");
        let base = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("af-seatbelt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (checkout, cache, scratch, outside) = (
            base.join("checkout"),
            base.join("cache"),
            base.join("scratch"),
            base.join("outside"),
        );
        for dir in [
            &checkout,
            &cache,
            &scratch,
            &outside,
            &scratch.join(".claude"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(outside.join("secret.txt"), "no\n").unwrap();
        std::fs::write(checkout.join("in.txt"), "yes\n").unwrap();
        let mut profile = verify_profile(
            &VerifyPaths {
                checkout: checkout.clone(),
                cache,
                scratch: scratch.clone(),
                toolchain_dirs: Vec::new(),
            },
            &system_view(),
        );
        let limits = Limits {
            timeout: std::time::Duration::from_secs(20),
            grace: KILL_GRACE,
            output_limit: 8192,
        };
        let sh = |script: String| -> Vec<OsString> {
            vec!["/bin/sh".into(), "-c".into(), script.into()]
        };
        let run = |profile: &Profile, script: String| {
            execute(
                backend,
                profile,
                std::slice::from_ref(&scratch),
                &sh(script),
                limits,
            )
            .unwrap()
        };
        let ok = run(
            &profile,
            format!(
                "cat {}/in.txt && echo w > {}/w.txt",
                checkout.display(),
                scratch.display()
            ),
        );
        assert_eq!(
            ok.exit_code,
            Some(0),
            "{:?}",
            String::from_utf8_lossy(&ok.stderr)
        );
        assert!(scratch.join("w.txt").is_file());
        let read = run(&profile, format!("cat {}/secret.txt", outside.display()));
        assert_ne!(
            read.exit_code,
            Some(0),
            "a read outside the rules is denied"
        );
        let write = run(&profile, format!("echo x > {}/x.txt", outside.display()));
        assert_ne!(
            write.exit_code,
            Some(0),
            "a write outside the writable roots is denied"
        );
        assert!(!outside.join("x.txt").exists());
        let protected = run(
            &profile,
            format!("echo x > {}/.claude/settings.json", scratch.display()),
        );
        assert_ne!(
            protected.exit_code,
            Some(0),
            "a protected name stays unwritable inside a writable root"
        );
        assert!(!scratch.join(".claude/settings.json").exists());
        profile.network = Network::Isolated;
        let net = run(&profile, "/usr/bin/nc -z -G 3 1.1.1.1 443".to_owned());
        assert_ne!(net.exit_code, Some(0), "an isolated child has no network");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// An isolated profile runs in a network namespace of its own, or not at
    /// all (§32.x feat/1b-network-gates). Where this host cannot isolate the
    /// child reports the isolation errno instead of running.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_isolated_profile_gets_its_own_network_namespace_or_does_not_run() {
        let backend = backend::probe();
        if !backend.is_available() {
            return;
        }
        let scratch = std::env::temp_dir().join(format!("af-sandbox-net-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let mut profile = reviewer_profile(
            &ReviewerPaths {
                checkout: "/".into(),
                scratch: scratch.clone(),
                provider_state: scratch.clone(),
                toolchain_dirs: Vec::new(),
                input_files: Vec::new(),
            },
            &system_view(),
        );
        let limits = Limits {
            timeout: std::time::Duration::from_secs(10),
            grace: KILL_GRACE,
            output_limit: 4096,
        };
        let argv = [
            "/bin/sh".into(),
            "-c".into(),
            "readlink /proc/self/ns/net".into(),
        ];
        let host = std::fs::read_link("/proc/self/ns/net").unwrap();
        let inherited = execute(backend, &profile, &[], &argv, limits).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&inherited.stdout).trim(),
            host.to_string_lossy()
        );
        profile.network = Network::Isolated;
        let isolated = execute(backend, &profile, &[], &argv, limits).unwrap();
        let _ = std::fs::remove_dir_all(&scratch);
        match network::probe() {
            Ok(()) => {
                assert_eq!(isolated.spawn_errno, None, "{isolated:?}");
                let seen = String::from_utf8_lossy(&isolated.stdout).trim().to_owned();
                assert!(seen.starts_with("net:["), "{seen}");
                assert_ne!(seen, host.to_string_lossy());
            }
            Err(_) => {
                assert_eq!(isolated.spawn_errno, Some(network::ISOLATION_FAILED_ERRNO));
                assert!(isolated.stdout.is_empty());
            }
        }
    }

    #[test]
    fn agy_managed_profile_rejects_config_settings_and_unlisted_home_writes() {
        let base = std::env::temp_dir().join(format!("af-agy-prof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let caller_home = base.join("caller-home");
        let gemini = caller_home.join(protect::AGY_ROOT_DIR);
        let state_base = gemini.join(protect::AGY_STATE_SUBDIR);
        let brain = state_base.join("brain");
        let config = gemini.join(protect::AGY_CONFIG_SUBDIR);
        let checkout = base.join("ws");
        let scratch = base.join("scratch");
        let provider_home = base.join("prov");
        for d in [&brain, &config, &checkout, &scratch, &provider_home] {
            std::fs::create_dir_all(d).unwrap();
        }
        let paths = ManagedWorkerPaths {
            checkout: checkout.clone(),
            provider_home: provider_home.clone(),
            scratch: scratch.clone(),
            toolchain_dirs: Vec::new(),
            input_files: Vec::new(),
            protection: ManagedProtection {
                controller_common: base.join("common"),
                controller_runtime: base.join("runtime"),
                controller_kit: base.join("kit"),
                leader: base.join("leader"),
                integration: base.join("integration"),
                allocation_journal: base.join("journal"),
                peer_provider_homes: vec![base.join("peer")],
            },
        };
        let default_deny = agy_managed_worker_profile(
            &paths,
            &AgyHomeException {
                caller_home: caller_home.clone(),
                writable_state_dirs: Vec::new(),
            },
            &system_view(),
        )
        .unwrap();
        assert!(!default_deny.inherit_env);
        assert!(
            default_deny
                .env
                .iter()
                .all(|(k, _)| k != "DBUS_SESSION_BUS_ADDRESS")
        );
        assert!(
            default_deny
                .env
                .iter()
                .any(|(k, v)| k == "HOME" && v == &caller_home.display().to_string())
        );
        assert!(!default_deny.rules.iter().any(|r| r.path == caller_home));
        assert!(
            default_deny
                .rules
                .iter()
                .any(|r| r.path == gemini && r.access == profile::Access::Read)
        );
        assert!(
            !default_deny
                .writable_roots()
                .iter()
                .any(|p| p.starts_with(&gemini))
        );
        assert!(default_deny.optional_deny_writes.contains(&config));
        assert!(
            default_deny
                .optional_deny_writes
                .contains(&state_base.join(protect::AGY_SETTINGS_FILE))
        );
        for bad in [
            caller_home.clone(),
            gemini.clone(),
            state_base.clone(),
            config.clone(),
            config.join("hooks.json"),
            state_base.join(protect::AGY_SETTINGS_FILE),
            state_base.join("brain/../settings.json"),
            caller_home.join(".ssh"),
        ] {
            let res = agy_managed_worker_profile(
                &paths,
                &AgyHomeException {
                    caller_home: caller_home.clone(),
                    writable_state_dirs: vec![bad.clone()],
                },
                &system_view(),
            );
            assert!(res.is_err(), "{bad:?}");
        }
        let with_brain = agy_managed_worker_profile(
            &paths,
            &AgyHomeException {
                caller_home: caller_home.clone(),
                writable_state_dirs: vec![brain.clone()],
            },
            &system_view(),
        )
        .unwrap();
        let canonical_brain = std::fs::canonicalize(&brain).unwrap();
        assert!(with_brain.writable_roots().contains(&canonical_brain));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn seatbelt_enforces_agy_home_exception_rules() {
        let backend = backend::probe();
        assert_eq!(backend, Backend::Seatbelt);
        let base = std::env::temp_dir().join(format!("af-agy-sbpl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let caller_home = base.join("caller-home");
        let gemini = caller_home.join(protect::AGY_ROOT_DIR);
        let state_base = gemini.join(protect::AGY_STATE_SUBDIR);
        let brain = state_base.join("brain");
        let config = gemini.join(protect::AGY_CONFIG_SUBDIR);
        let ssh = caller_home.join(".ssh");
        let claude = caller_home.join(".claude");
        let checkout = base.join("ws");
        let scratch = base.join("scratch");
        let provider_home = base.join("prov");
        let leader = base.join("leader");
        let common = base.join("common");
        let runtime = base.join("runtime");
        let kit = base.join("kit");
        let integration = base.join("integration");
        let journal = base.join("journal");
        let peer = base.join("peer");
        for d in [
            &brain,
            &config,
            &ssh,
            &claude,
            &checkout,
            &scratch,
            &provider_home,
            &leader,
            &common,
            &runtime,
            &kit,
            &integration,
            &journal,
            &peer,
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(config.join("hooks.json"), "{}\n").unwrap();
        std::fs::write(state_base.join(protect::AGY_SETTINGS_FILE), "{}\n").unwrap();
        std::fs::write(ssh.join("id_test"), "SECRET-SSH\n").unwrap();
        std::fs::write(claude.join("settings.json"), "{}\n").unwrap();
        let paths = ManagedWorkerPaths {
            checkout: checkout.clone(),
            provider_home: provider_home.clone(),
            scratch: scratch.clone(),
            toolchain_dirs: Vec::new(),
            input_files: Vec::new(),
            protection: ManagedProtection {
                controller_common: common,
                controller_runtime: runtime,
                controller_kit: kit,
                leader: leader.clone(),
                integration,
                allocation_journal: journal,
                peer_provider_homes: vec![peer],
            },
        };
        let profile = agy_managed_worker_profile(
            &paths,
            &AgyHomeException {
                caller_home: caller_home.clone(),
                writable_state_dirs: vec![brain.clone()],
            },
            &system_view(),
        )
        .unwrap();
        let run_sh = |script: String| {
            let argv = [
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                script.into(),
            ];
            let mut spawned = spawn_confined_pgrp_piped(
                backend,
                &profile,
                &[leader.clone(), checkout.clone()],
                &argv,
                &[],
            )
            .unwrap();
            let status = spawned.wait().unwrap();
            status.code()
        };
        assert_eq!(
            run_sh(format!("cat '{}'", config.join("hooks.json").display())),
            Some(0)
        );
        assert_eq!(
            run_sh(format!(
                "printf ok > '{}'",
                brain.join("state.txt").display()
            )),
            Some(0)
        );
        assert_ne!(
            run_sh(format!(
                "printf bad > '{}'",
                config.join("hooks.json").display()
            )),
            Some(0)
        );
        assert_ne!(
            run_sh(format!(
                "printf bad > '{}'",
                state_base.join(protect::AGY_SETTINGS_FILE).display()
            )),
            Some(0)
        );
        assert_ne!(
            run_sh(format!("cat '{}'", ssh.join("id_test").display())),
            Some(0)
        );
        assert_ne!(
            run_sh(format!(
                "printf bad > '{}'",
                claude.join("settings.json").display()
            )),
            Some(0)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn seatbelt_managed_worker_scopes_private_pty_and_blocks_external_tty_and_protected_writes() {
        let backend = backend::probe();
        assert_eq!(backend, Backend::Seatbelt);
        let base = std::env::temp_dir().join(format!("af-agy-pty-sbpl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let caller_home = base.join("caller-home");
        let gemini = caller_home.join(protect::AGY_ROOT_DIR);
        let state_base = gemini.join(protect::AGY_STATE_SUBDIR);
        let brain = state_base.join("brain");
        let config = gemini.join(protect::AGY_CONFIG_SUBDIR);
        let checkout = base.join("ws");
        let scratch = base.join("scratch");
        let provider_home = base.join("prov");
        let leader = base.join("leader");
        let common = base.join("common");
        let runtime = base.join("runtime");
        let kit = base.join("kit");
        let integration = base.join("integration");
        let journal = base.join("journal");
        let peer = base.join("peer");
        for d in [
            &brain,
            &config,
            &checkout,
            &scratch,
            &provider_home,
            &leader,
            &common,
            &runtime,
            &kit,
            &integration,
            &journal,
            &peer,
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        let paths = ManagedWorkerPaths {
            checkout: checkout.clone(),
            provider_home: provider_home.clone(),
            scratch: scratch.clone(),
            toolchain_dirs: Vec::new(),
            input_files: Vec::new(),
            protection: ManagedProtection {
                controller_common: common,
                controller_runtime: runtime,
                controller_kit: kit,
                leader: leader.clone(),
                integration,
                allocation_journal: journal,
                peer_provider_homes: vec![peer],
            },
        };
        let profile = agy_managed_worker_profile(
            &paths,
            &AgyHomeException {
                caller_home: caller_home.clone(),
                writable_state_dirs: vec![brain.clone()],
            },
            &system_view(),
        )
        .unwrap();

        let ext_tty_file = base.join("external.tty");
        let mut ext_holder = Command::new("/usr/bin/script")
            .args([
                "-q",
                "/dev/null",
                "/bin/sh",
                "-c",
                &format!("tty > '{}' && /bin/sleep 15", ext_tty_file.display()),
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut ext_tty = String::new();
        for _ in 0..80 {
            if let Ok(text) = std::fs::read_to_string(&ext_tty_file) {
                let trimmed = text.trim();
                if trimmed.starts_with("/dev/ttys") {
                    ext_tty = trimmed.to_owned();
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            ext_tty.starts_with("/dev/ttys"),
            "failed to allocate external host PTY for negative control"
        );

        let run_argv = |prof: &Profile, argv: &[OsString]| {
            let mut spawned = spawn_confined_pgrp_piped(
                backend,
                prof,
                &[leader.clone(), checkout.clone()],
                argv,
                &[],
            )
            .unwrap();
            let status = spawned.wait().unwrap();
            status.code()
        };

        let answer = checkout.join("answer.txt");
        let pty_ok = run_argv(
            &profile,
            &[
                OsString::from("/usr/bin/script"),
                OsString::from("-q"),
                OsString::from("/dev/null"),
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from(format!("printf ACP-2070-OK > '{}'", answer.display())),
            ],
        );
        assert_eq!(pty_ok, Some(0));
        assert_eq!(std::fs::read_to_string(&answer).unwrap(), "ACP-2070-OK");

        let other_tty_from_active_pty_open_rc = run_argv(
            &profile,
            &[
                OsString::from("/usr/bin/script"),
                OsString::from("-q"),
                OsString::from("/dev/null"),
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from(format!("exec 3<>'{ext_tty}'")),
            ],
        );
        assert_ne!(other_tty_from_active_pty_open_rc, Some(0));

        let other_tty_from_active_pty_write_rc = run_argv(
            &profile,
            &[
                OsString::from("/usr/bin/script"),
                OsString::from("-q"),
                OsString::from("/dev/null"),
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from(format!("printf x > '{ext_tty}'")),
            ],
        );
        assert_ne!(other_tty_from_active_pty_write_rc, Some(0));

        let protected_target = leader.join("evil.txt");
        let protected_pty_rc = run_argv(
            &profile,
            &[
                OsString::from("/usr/bin/script"),
                OsString::from("-q"),
                OsString::from("/dev/null"),
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from(format!("printf bad > '{}'", protected_target.display())),
            ],
        );
        assert_ne!(protected_pty_rc, Some(0));
        assert!(!protected_target.exists());

        let non_agy_managed = managed_worker_profile(&paths, &system_view()).unwrap();
        assert!(!non_agy_managed.allow_private_pty);
        let non_agy_pty_rc = run_argv(
            &non_agy_managed,
            &[
                OsString::from("/usr/bin/script"),
                OsString::from("-q"),
                OsString::from("/dev/null"),
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("true"),
            ],
        );
        assert_ne!(non_agy_pty_rc, Some(0));

        let verify_prof = verify_profile(
            &VerifyPaths {
                checkout: checkout.clone(),
                cache: provider_home.clone(),
                scratch: scratch.clone(),
                toolchain_dirs: Vec::new(),
            },
            &system_view(),
        );
        assert!(!verify_prof.allow_private_pty);
        let verify_pty_rc = run_argv(
            &verify_prof,
            &[
                OsString::from("/usr/bin/script"),
                OsString::from("-q"),
                OsString::from("/dev/null"),
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("true"),
            ],
        );
        assert_ne!(verify_pty_rc, Some(0));

        let _ = ext_holder.kill();
        let _ = ext_holder.wait();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn terminate_pgrp_quiescent_reaps_child_and_background_grandchild() {
        let marker = std::env::temp_dir().join(format!("af-pgrp-gc-{}", std::process::id()));
        let marker_tmp = marker.with_extension("tmp");
        let _ = std::fs::remove_file(&marker);
        let _ = std::fs::remove_file(&marker_tmp);
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            &format!(
                "/bin/sleep 30 & echo $! > '{}' && mv '{}' '{}' && wait",
                marker_tmp.display(),
                marker_tmp.display(),
                marker.display(),
            ),
        ]);
        let mut spawned = spawn_pgrp_piped(cmd).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let gc_pid: u32 = std::fs::read_to_string(&marker)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let gc_start = supervise::start_time_of(gc_pid).unwrap();
        let quiescent = terminate_pgrp_quiescent(
            &mut spawned,
            None,
            std::time::Instant::now() + std::time::Duration::from_secs(6),
        )
        .unwrap();
        assert!(quiescent);
        assert!(!still_running(gc_pid, gc_start));
        let _ = std::fs::remove_file(&marker);
    }
}
