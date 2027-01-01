//! The CLI principal (design §13 D-R15, v2.10.10 order, extended by
//! CONTRACTS.md §5.3): who a recorder or lifecycle call acts for. It is
//! derived, never an argument:
//!
//! 0. **Scope-first (§5.3(1)):** if `/proc/self/cgroup` is inside ANY af scope
//!    (`run-*/…`, `role-*`, `start-*`) under the target run's pinned `scope.json`,
//!    the caller's template `scope.json`, or any pinned run `scope.json` in the
//!    repository, the caller is [`Principal::Worker`] — NEVER [`Principal::Human`],
//!    regardless of `AF_HUMAN_SURFACE`, `CLAUDECODE`, or `tty`;
//! 1. a run whose `run.created.principal` is `ci` (`--no-approval`) stays `ci`;
//! 2. `AF_HUMAN_SURFACE=1` (§5.3(2)) or a host session marker the host adapter
//!    declares (af-host `Host::session_markers`: claude `CLAUDECODE`, generic
//!    `AF_HOST_SESSION`) is the human — even inside `CI` (note `Principal::host`
//!    returns `None` when `AF_HUMAN_SURFACE=1` is set);
//! 3. `CI` is `ci`;
//! 4. a terminal is the human;
//! 5. otherwise `ci`.
//!
//! `actor.kind` is a self-report; the audit record is `authorized_by` (§13).

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::time::Instant;

use af_core::ledger::Record;
use af_core::record::{Payload, PrincipalKind};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Principal {
    Human,
    /// The scenario harness (`run.created.principal == harness`, R11
    /// D-R15): recorded as `harness`, distinct from a human approval.
    Harness,
    Ci,
    /// A process running inside an execution scope (`run-*/...`, `role-*`,
    /// `start-*`, CONTRACTS.md §5.3(1)). Never a human principal; cannot obtain
    /// or redeem human approval tokens.
    Worker,
}

/// Classification of the calling process's own cgroup relative to an af scope
/// root (CONTRACTS.md §5.3(1)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeClass {
    /// Inside `run-<run>/worker-*` or `run-<run>/task-*`.
    WorkerLeaf,
    /// Inside `run-<run>/control-*`, `verify-*`, `provision-*`, `review-*`, etc.
    ControlOrTaskLeaf,
    /// Inside `role-*` (M2).
    RoleScope,
    /// Inside `start-*` (§4.6).
    StartScope,
    /// Outside any af scope.
    Outside,
    /// Scope classification failed (unreadable `/proc/self/cgroup` or corrupt/unreadable
    /// `scope.json`). Treated as fail-closed (never `Outside`, never `Human`).
    Error,
}

/// Verified owning scope identity of the calling process (`#83` B4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallerScope {
    Outside,
    Run(String),
    Start(String),
    UnownedOrError,
}

#[cfg(target_os = "macos")]
struct ControlIdentity {
    common: PathBuf,
    run: String,
    process: crate::scope::ProcessStamp,
}

#[cfg(target_os = "macos")]
thread_local! {
    static JOINED_CONTROL: std::cell::RefCell<Option<ControlIdentity>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(target_os = "macos")]
pub(crate) struct JoinedControl(std::marker::PhantomData<std::rc::Rc<()>>);

#[cfg(target_os = "macos")]
pub(crate) fn refuse_joined_control_abort() -> Result<(), (String, u8)> {
    if JOINED_CONTROL.with_borrow(Option::is_some) {
        return Err((
            "conflict_state: joined control leaf cannot abort; nothing was written".to_owned(),
            2,
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
impl JoinedControl {
    pub(crate) fn enter(
        common: &Path,
        run: &str,
        process: crate::scope::ProcessStamp,
    ) -> io::Result<Self> {
        let identity = ControlIdentity {
            common: common.canonicalize()?,
            run: run.to_owned(),
            process,
        };
        if !identity.verified(Some(common), Some(run)) {
            return Err(io::Error::other("unverified Grade D control receipt"));
        }
        JOINED_CONTROL.with_borrow_mut(|joined| {
            if joined.is_some() {
                return Err(io::Error::other("Grade D control is already joined"));
            }
            *joined = Some(identity);
            Ok(Self(std::marker::PhantomData))
        })
    }
}

#[cfg(target_os = "macos")]
impl Drop for JoinedControl {
    fn drop(&mut self) {
        JOINED_CONTROL.with_borrow_mut(|joined| *joined = None);
    }
}

#[cfg(target_os = "macos")]
impl ControlIdentity {
    fn verified(&self, common: Option<&Path>, run: Option<&str>) -> bool {
        if self.process.pid != std::process::id()
            || self.process.start_time == 0
            || run.is_some_and(|run| run != self.run)
            || common
                .is_some_and(|common| common.canonicalize().ok().as_ref() != Some(&self.common))
        {
            return false;
        }
        let leaf = format!("control-{}", self.process.pid);
        let boot = crate::scope::current_boot_id();
        boot != "unknown"
            && af_sandbox::supervise::start_time_of(self.process.pid)
                == Some(self.process.start_time)
            && crate::scope::read_receipt_checked(&self.common, &self.run, &leaf).is_ok_and(
                |receipt| {
                    receipt.is_some_and(|receipt| {
                        receipt.role == "control"
                            && receipt.state == "admitted"
                            && receipt.boot_id == boot
                            && receipt.supervisor == self.process
                            && receipt.child == Some(self.process)
                    })
                },
            )
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn inspect_grade_d_caller(
    common: Option<&Path>,
    run: Option<&str>,
) -> Option<(ScopeClass, CallerScope, Option<String>)> {
    JOINED_CONTROL
        .with_borrow(|joined| {
            joined.as_ref().map(|joined| {
                if joined.verified(common, run) {
                    (
                        ScopeClass::ControlOrTaskLeaf,
                        CallerScope::Run(joined.run.clone()),
                        None,
                    )
                } else {
                    grade_d_scope_error("unverified Grade D control leaf")
                }
            })
        })
        .or_else(|| {
            let leaf = std::env::var_os("AF_SCOPE_LEAF")?;
            Some(inspect_grade_d_leaf(
                &leaf,
                std::env::var_os("AF_RUN").as_deref(),
            ))
        })
}

#[cfg(target_os = "macos")]
fn grade_d_scope_error(detail: &str) -> (ScopeClass, CallerScope, Option<String>) {
    (
        ScopeClass::Error,
        CallerScope::UnownedOrError,
        Some(detail.to_owned()),
    )
}

#[cfg(target_os = "macos")]
fn inspect_grade_d_leaf(
    leaf: &std::ffi::OsStr,
    run: Option<&std::ffi::OsStr>,
) -> (ScopeClass, CallerScope, Option<String>) {
    let Some(leaf) = leaf
        .to_str()
        .filter(|leaf| !leaf.is_empty() && !leaf.contains('/'))
    else {
        return grade_d_scope_error("invalid AF_SCOPE_LEAF");
    };
    if leaf.starts_with("role-pm-") || leaf.starts_with("role-orchestrator-") {
        return (ScopeClass::RoleScope, CallerScope::UnownedOrError, None);
    }
    let owner = match run {
        Some(run) => match run.to_str().filter(|run| crate::runsel::is_uuidv7(run)) {
            Some(run) => CallerScope::Run(run.to_owned()),
            None => return grade_d_scope_error("invalid AF_RUN in scope"),
        },
        None => CallerScope::UnownedOrError,
    };
    let class = match leaf.split_once('-') {
        Some(("worker" | "task", name)) if !name.is_empty() => ScopeClass::WorkerLeaf,
        Some(("verify" | "provision" | "review", name)) if !name.is_empty() => {
            ScopeClass::ControlOrTaskLeaf
        }
        _ => return grade_d_scope_error("unrecognized Grade D leaf"),
    };
    (class, owner, None)
}

fn set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

fn human_surface() -> bool {
    std::env::var_os("AF_HUMAN_SURFACE").is_some_and(|v| v == "1")
}

fn session_host() -> Option<af_host::Host> {
    af_host::session_host(set)
}

/// Classify `/proc/self/cgroup` against all relevant af scope roots:
/// 1. `<run_dir>/scope.json` for `(common, run)` (when known);
/// 2. `<state_root>/scope.json` template;
/// 3. every pinned `<common>/agent-flow/runs/*/scope.json` in the repo
///    (inferring `common` from cwd if omitted), so a worker pinned to root A
///    targeting a run pinned to root B (or clearing `AGENT_FLOW_STATE_ROOT`)
///    cannot escape in-scope classification (CONTRACTS.md §5.3(1)).
pub fn classify_scope(common: Option<&Path>, run: Option<&str>) -> ScopeClass {
    inspect_scope_detailed(common, run, false, None).0
}

/// Classify the caller's execution scope and include any failure diagnostic detail (`#65` DC-1a).
pub(crate) fn classify_scope_detail(
    common: Option<&Path>,
    run: Option<&str>,
) -> (ScopeClass, Option<String>) {
    let (cls, _, detail) = inspect_scope_detailed(common, run, false, None);
    (cls, detail)
}

pub(crate) fn classify_scope_with_owner(
    common: Option<&Path>,
    run: Option<&str>,
) -> (ScopeClass, CallerScope, Option<String>) {
    inspect_scope_detailed(common, run, false, None)
}

/// Classify caller execution scope for `af scope init` recovery: ignores corrupt template
/// `<state>/scope.json` when `/proc/self/cgroup` is readable and genuinely outside AF scopes,
/// allowing outside-scope `af scope init --root <dir>` to overwrite/recover a damaged template.
pub(crate) fn classify_scope_for_init() -> (ScopeClass, Option<String>) {
    let (cls, _, detail) = inspect_scope_detailed(None, None, true, None);
    (cls, detail)
}

#[cfg(test)]
pub(crate) fn classify_scope_for_init_at(
    state: &Path,
    cgroup_text: &str,
) -> (ScopeClass, Option<String>) {
    let (cls, _, detail) = inspect_scope_with_cgroup(
        None,
        None,
        Some(state),
        false,
        true,
        cgroup_text,
        false,
        false,
        None,
    );
    (cls, detail)
}

/// Return both scope class and verified owning run/start identity from kernel cgroups (`#83` B4).
pub fn caller_scope(common: Option<&Path>, run: Option<&str>) -> CallerScope {
    inspect_scope_detailed(common, run, false, None).1
}

pub(crate) fn caller_scope_for_replaced_run(common: Option<&Path>) -> CallerScope {
    if set("AF_SCOPE_LEAF") || set("AF_RUN") || set("AF_ROLE") || set("AF_SCOPE_ORIGIN") {
        return CallerScope::UnownedOrError;
    }
    match inspect_scope_detailed(common, None, false, None) {
        (ScopeClass::Outside, CallerScope::Outside, None) => CallerScope::Outside,
        _ => CallerScope::UnownedOrError,
    }
}

/// True iff the current process resides in a `control-*` leaf belonging to `run`.
pub fn caller_in_control_leaf(common: &Path, run: &str) -> bool {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let Ok(Some(root)) = af_sandbox::cgroup::Root::from_run(&run_dir) else {
        return false;
    };
    matches!(
        af_sandbox::cgroup::self_leaf(&root),
        Ok(Some((leaf_run, leaf_name))) if leaf_run == run && leaf_name.starts_with("control-")
    )
}

pub fn caller_role_from_cgroup() -> std::io::Result<Option<(String, String, Option<String>)>> {
    af_sandbox::cgroup::self_role_cgroup()
}

#[cfg(any(target_os = "linux", test))]
fn cgroup_text_has_af_scope_shape(text: &str) -> bool {
    crate::control::parse_cgroup_v2_path(text)
        .is_some_and(crate::control::cgroup_path_has_scope_segment)
}

#[cfg(any(target_os = "linux", test))]
fn unresolved_scope_from_cgroup_text(
    cgroup_text: &str,
    pin_verb_guard_disabled: bool,
) -> (ScopeClass, CallerScope) {
    if !pin_verb_guard_disabled && cgroup_text_has_af_scope_shape(cgroup_text) {
        (ScopeClass::Error, CallerScope::UnownedOrError)
    } else {
        (ScopeClass::Outside, CallerScope::Outside)
    }
}

/// Classify scope against kernel `/proc/self/cgroup` and `scope.json` roots.
///
/// Uniformly fails closed (`ScopeClass::Error`, `CallerScope::UnownedOrError`) when the
/// unified `0::` cgroup path matches a real AF scope (`run-<uuid>`, `role-(pm|orchestrator)-<id>`,
/// `start-<id>`) whose root cannot be resolved — both for runless verbs (`CONTRACTS.md §5.3`
/// L415) and run-targeted verbs (`abort`, `continue`, `status`), so unresolvable scopes never
/// downgrade to `Outside`/`Human` or grant ownership from path shape alone.
fn has_non_cgroup_scope_json(common: Option<&Path>, run: Option<&str>) -> bool {
    if !crate::seams::disabled("run_scope_pin") {
        let env_run = std::env::var("AF_RUN").ok();
        let inferred_common = common.map(Path::to_path_buf).or_else(|| {
            std::env::current_dir()
                .ok()
                .and_then(|d| af_git::common_dir(&d).ok())
        });
        if let Some(ref repo_common) = inferred_common {
            for rid in [run, env_run.as_deref()]
                .into_iter()
                .flatten()
                .filter(|rid| crate::runsel::is_uuidv7(rid))
            {
                let rd = repo_common.join("agent-flow").join("runs").join(rid);
                if let Ok(Some(cfg)) = af_sandbox::cgroup::read_scope_json(&rd)
                    && cfg.grade != af_sandbox::cgroup::GRADE_A
                {
                    return true;
                }
            }
        }
    }
    let env = af_install::state_root::Env::from_process();
    if let Ok(state) = af_install::state_root::state_root(&env)
        && let Ok(Some(cfg)) = af_sandbox::cgroup::read_scope_json(&state)
        && cfg.grade != af_sandbox::cgroup::GRADE_A
    {
        return true;
    }
    false
}

fn classify_leaf_env(val: &str) -> (ScopeClass, CallerScope) {
    let trimmed = val.trim();
    let caller_run = std::env::var("AF_RUN")
        .ok()
        .filter(|s| crate::runsel::is_uuidv7(s));
    let run_owner = caller_run
        .map(CallerScope::Run)
        .unwrap_or(CallerScope::UnownedOrError);
    if trimmed.starts_with("worker-") || trimmed == "worker" || trimmed.starts_with("task-") {
        (ScopeClass::WorkerLeaf, run_owner)
    } else if trimmed.starts_with("control-")
        || trimmed.starts_with("verify-")
        || trimmed.starts_with("provision-")
        || trimmed.starts_with("review-")
    {
        (ScopeClass::ControlOrTaskLeaf, run_owner)
    } else if trimmed.starts_with("role-") {
        (ScopeClass::RoleScope, CallerScope::UnownedOrError)
    } else if trimmed.starts_with("start-") {
        (ScopeClass::StartScope, CallerScope::UnownedOrError)
    } else {
        (ScopeClass::ControlOrTaskLeaf, run_owner)
    }
}

fn inspect_scope_detailed(
    common: Option<&Path>,
    run: Option<&str>,
    ignore_corrupt_template: bool,
    deadline: Option<Instant>,
) -> (ScopeClass, CallerScope, Option<String>) {
    #[cfg(target_os = "macos")]
    if let Some(inspected) = inspect_grade_d_caller(common, run) {
        return inspected;
    }

    // Always verify `/proc/self/cgroup` is readable on Linux so 0 opened roots
    // cannot mask a kernel/procfs read failure (#129 M9). Never cache across calls
    // because K4/K7 migrate processes into `control-*`/`start-*` scopes mid-process (#130 #4).
    #[cfg(target_os = "linux")]
    let cgroup_text = match std::fs::read_to_string("/proc/self/cgroup") {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return (
                ScopeClass::Error,
                CallerScope::UnownedOrError,
                Some(format!(
                    "/proc/self/cgroup unreadable ({e}); scope cannot be verified"
                )),
            );
        }
    };
    #[cfg(not(target_os = "linux"))]
    let cgroup_text = String::new();

    let cgroup_res = inspect_scope_with_cgroup(
        common,
        run,
        None,
        true,
        ignore_corrupt_template,
        &cgroup_text,
        crate::seams::disabled("run_scope_pin"),
        crate::seams::disabled("pin_verb_guard"),
        deadline,
    );
    if matches!(cgroup_res.0, ScopeClass::Outside)
        && let Ok(leaf_val) = std::env::var("AF_SCOPE_LEAF")
        && !leaf_val.trim().is_empty()
    {
        if has_non_cgroup_scope_json(common, run) {
            let (cls, owner) = classify_leaf_env(&leaf_val);
            return (cls, owner, None);
        }
        return (
            ScopeClass::Error,
            CallerScope::UnownedOrError,
            Some("in-scope AF_SCOPE_LEAF has no resolvable scope.json".to_owned()),
        );
    }
    cgroup_res
}

#[allow(clippy::too_many_arguments)]
fn inspect_scope_with_cgroup(
    common: Option<&Path>,
    run: Option<&str>,
    state_override: Option<&Path>,
    allow_cwd_common: bool,
    ignore_corrupt_template: bool,
    cgroup_text: &str,
    run_scope_pin_disabled: bool,
    pin_verb_guard_disabled: bool,
    deadline: Option<Instant>,
) -> (ScopeClass, CallerScope, Option<String>) {
    let mut seen_paths: Vec<PathBuf> = Vec::new();
    let mut error_detail: Option<String> = None;
    let mut check_root = |root: af_sandbox::cgroup::Root,
                          err_out: &mut Option<String>,
                          context: &Path|
     -> Option<(ScopeClass, CallerScope)> {
        let p = root.path().to_path_buf();
        if seen_paths.contains(&p) {
            return None;
        }
        seen_paths.push(p);
        match af_sandbox::cgroup::self_scope_rel(&root) {
            Ok(Some(rel)) => {
                let inspected = classify_relative_cgroup_with_owner(&rel);
                (!matches!(inspected.0, ScopeClass::Outside)).then_some(inspected)
            }
            Ok(None) => None,
            Err(e) if e.kind() == io::ErrorKind::Unsupported => None,
            Err(e) => {
                if err_out.is_none() {
                    *err_out = Some(format!(
                        "scope root {} referenced by {} unreadable ({e})",
                        root.path().display(),
                        context.display()
                    ));
                }
                None
            }
        }
    };

    // 1. Target run's pinned scope.json (fail closed if target run's scope.json is corrupt!).
    let mut checked_target_run_dir: Option<PathBuf> = None;
    if let (Some(common), Some(run)) = (common, run)
        && !run_scope_pin_disabled
    {
        let run_dir = common.join("agent-flow").join("runs").join(run);
        checked_target_run_dir = Some(run_dir.clone());
        let scope_file = run_dir.join("scope.json");
        match af_sandbox::cgroup::Root::from_run(&run_dir) {
            Ok(Some(r)) => {
                if let Some((cls, owner)) = check_root(r, &mut error_detail, &scope_file) {
                    return (cls, owner, None);
                }
            }
            Ok(None) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::Unsupported
                ) => {}
            Err(e) => {
                error_detail = Some(format!(
                    "{} is invalid/unreadable ({e}); run `af reconcile --all` or `af doctor` to inspect/recover",
                    scope_file.display()
                ));
            }
        }
    }

    // 2. Caller's template scope.json (fail closed if caller template is corrupt/unreadable!).
    let template_state = state_override.map(Path::to_path_buf).or_else(|| {
        let env = af_install::state_root::Env::from_process();
        af_install::state_root::state_root(&env).ok()
    });
    if let Some(state) = template_state {
        let scope_file = state.join("scope.json");
        match af_sandbox::cgroup::Root::from_template(&state) {
            Ok(Some(r)) => {
                if let Some((cls, owner)) = check_root(r, &mut error_detail, &scope_file) {
                    return (cls, owner, None);
                }
            }
            Ok(None) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::Unsupported
                ) => {}
            Err(e) => {
                if !ignore_corrupt_template && error_detail.is_none() {
                    error_detail = Some(format!(
                        "{} is invalid/unreadable ({e}); rerun `af scope init --root <cgroup_dir>` to recover",
                        scope_file.display()
                    ));
                }
            }
        }
    }

    // 3. Other pinned run scope.json entries in the repository (covers cross-root targeting
    //    and callers that omitted `common`/`run` or cleared state_root).
    //    CRITICAL (INV-8, INV-9, #130 B1): a corrupt/unreadable UNRELATED historical run's
    //    scope.json MUST NOT set `error_detail` or wedge the entire repository into `Worker`!
    #[cfg(target_os = "linux")]
    let should_scan_runs = !run_scope_pin_disabled
        && crate::control::parse_cgroup_v2_path(cgroup_text).is_some_and(|p| {
            p.split('/')
                .any(|s| s.starts_with("run-") || s.starts_with("role-") || s.starts_with("start-"))
        });
    #[cfg(not(target_os = "linux"))]
    let should_scan_runs = {
        let _ = cgroup_text;
        false
    };

    if should_scan_runs {
        let inferred_common = common.map(Path::to_path_buf).or_else(|| {
            allow_cwd_common
                .then(|| {
                    std::env::current_dir()
                        .ok()
                        .and_then(|d| af_git::common_dir(&d).ok())
                })
                .flatten()
        });
        if let Some(repo_common) = inferred_common {
            let runs_dir = repo_common.join("agent-flow").join("runs");
            if let Ok(entries) = std::fs::read_dir(&runs_dir) {
                for entry in entries.flatten() {
                    if deadline.is_some_and(|dl| Instant::now() >= dl) {
                        return (
                            ScopeClass::Error,
                            CallerScope::UnownedOrError,
                            Some("scope check timed out".to_owned()),
                        );
                    }
                    if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                        continue;
                    }
                    let path = entry.path();
                    if checked_target_run_dir.as_ref() == Some(&path) {
                        continue;
                    }
                    let scope_file = path.join("scope.json");
                    if let Ok(Some(r)) = af_sandbox::cgroup::Root::from_run(&path)
                        && let Some((cls, owner)) = check_root(r, &mut error_detail, &scope_file)
                    {
                        return (cls, owner, None);
                    }
                }
            }
        }
    }

    if let Some(detail) = error_detail {
        (ScopeClass::Error, CallerScope::UnownedOrError, Some(detail))
    } else {
        #[cfg(any(target_os = "linux", test))]
        let unresolved = unresolved_scope_from_cgroup_text(cgroup_text, pin_verb_guard_disabled);
        #[cfg(not(any(target_os = "linux", test)))]
        let unresolved = {
            let _ = pin_verb_guard_disabled;
            (ScopeClass::Outside, CallerScope::Outside)
        };
        if matches!(unresolved.0, ScopeClass::Error) {
            (
                unresolved.0,
                unresolved.1,
                Some("in-scope cgroup path has no resolvable scope.json root".to_owned()),
            )
        } else {
            (unresolved.0, unresolved.1, None)
        }
    }
}

fn classify_relative_cgroup_with_owner(rel: &str) -> (ScopeClass, CallerScope) {
    let trimmed = rel.trim_start_matches('/');
    let mut parts = trimmed.split('/');
    let Some(first) = parts.next() else {
        return (ScopeClass::Outside, CallerScope::Outside);
    };
    if let Some(caller_run) = first.strip_prefix("run-") {
        let cls = match parts.next() {
            Some(leaf) if leaf.starts_with("worker-") || leaf.starts_with("task-") => {
                ScopeClass::WorkerLeaf
            }
            _ => ScopeClass::ControlOrTaskLeaf,
        };
        let owner = if caller_run.is_empty() {
            CallerScope::UnownedOrError
        } else {
            CallerScope::Run(caller_run.to_owned())
        };
        return (cls, owner);
    }
    if first.starts_with("role-") {
        return (ScopeClass::RoleScope, CallerScope::UnownedOrError);
    }
    if let Some(start_id) = first.strip_prefix("start-") {
        let owner = if start_id.is_empty() {
            CallerScope::UnownedOrError
        } else {
            CallerScope::Start(start_id.to_owned())
        };
        return (ScopeClass::StartScope, owner);
    }
    (ScopeClass::Outside, CallerScope::Outside)
}

#[cfg(test)]
fn classify_relative_cgroup(rel: &str) -> ScopeClass {
    classify_relative_cgroup_with_owner(rel).0
}

/// Whether the calling process is inside ANY af scope (`run-*/...`, `role-*`,
/// `start-*`, CONTRACTS.md §5.3(1)).
pub fn is_in_scope(common: Option<&Path>, run: Option<&str>) -> bool {
    !matches!(classify_scope(common, run), ScopeClass::Outside)
}

pub(crate) fn is_in_scope_until(
    common: &Path,
    run: Option<&str>,
    deadline: Instant,
) -> Option<bool> {
    let (class, _, _) = inspect_scope_detailed(Some(common), run, false, Some(deadline));
    (Instant::now() < deadline).then_some(!matches!(class, ScopeClass::Outside))
}

/// Whether a host session marker is set (§35 6: `start --harness` refuses it).
pub fn session_marker() -> bool {
    session_host().is_some()
}

/// The principal of a call outside any run (`start`, steps 0, 2–5).
pub fn derive() -> Principal {
    derive_scoped(None, None)
}

fn derive_outside_scope() -> Principal {
    if human_surface() || session_host().is_some() {
        return Principal::Human;
    }
    if set("CI") {
        return Principal::Ci;
    }
    if std::io::stdin().is_terminal() {
        Principal::Human
    } else {
        Principal::Ci
    }
}

/// Scope-aware principal derivation (CONTRACTS.md §5.3).
pub fn derive_scoped(common: Option<&Path>, run: Option<&str>) -> Principal {
    if !matches!(classify_scope(common, run), ScopeClass::Outside) {
        return Principal::Worker;
    }
    derive_outside_scope()
}

/// The principal of a call on a run (step 0 scope-first, step 1 run pin, then [`derive`]).
pub fn of_run(records: &[Record]) -> Principal {
    of_run_scoped(None, None, records)
}

/// Enforce `apply` layer principal check (CONTRACTS.md §5.3, M0 DC-1a):
/// requires [`Principal::Human`], reverting to rejecting only [`Principal::Ci`]
/// when `seams::disabled("apply_human_only")`.
pub(crate) fn check_apply_principal(layer: &str) -> Result<Principal, (String, u8)> {
    let principal = derive();
    let scope_class = classify_scope(None, None);
    let human_only = !crate::seams::disabled("apply_human_only");
    check_apply_principal_with(layer, principal, scope_class, human_only)
}

fn check_apply_principal_with(
    layer: &str,
    principal: Principal,
    scope_class: ScopeClass,
    human_only: bool,
) -> Result<Principal, (String, u8)> {
    let refused = if human_only {
        principal != Principal::Human
    } else {
        principal == Principal::Ci
    };
    if !refused {
        return Ok(principal);
    }
    let msg = if principal == Principal::Ci {
        format!(
            "{layer}: refused for a CI principal (CI is set, or neither a terminal nor a host session) — applying {layer} declarations is a person's step; nothing was written"
        )
    } else if matches!(scope_class, ScopeClass::RoleScope) {
        format!(
            "forbidden_role: {layer}: applying {layer} declarations is a person's step outside role scopes; nothing was written"
        )
    } else {
        format!(
            "forbidden_in_leaf: {layer}: refused for non-human principal ({}) — applying {layer} declarations is a person's step; nothing was written",
            principal.kind()
        )
    };
    Err((msg, 2))
}

pub(crate) fn check_user_skill_principal(layer: &str) -> Result<Principal, (String, u8)> {
    check_user_skill_principal_with(layer, derive(), || classify_scope(None, None))
}

fn check_user_skill_principal_with(
    layer: &str,
    principal: Principal,
    scope_class: impl FnOnce() -> ScopeClass,
) -> Result<Principal, (String, u8)> {
    if principal != Principal::Worker {
        return Ok(principal);
    }
    let message = if matches!(scope_class(), ScopeClass::RoleScope) {
        format!("forbidden_role: {layer}: refused inside a role scope; nothing was written")
    } else {
        format!(
            "forbidden_in_leaf: {layer}: refused for a worker scope (a person or a CI call installs user skills); nothing was written"
        )
    };
    Err((message, 2))
}

/// Scope-aware principal of a call on a specific run (CONTRACTS.md §5.3(1)).
pub fn of_run_scoped(common: Option<&Path>, run: Option<&str>, records: &[Record]) -> Principal {
    of_run_scoped_or(common, run, records, derive_outside_scope)
}

pub(crate) fn of_run_projected(common: &Path, run: &str, records: &[Record]) -> Principal {
    of_run_scoped_or(Some(common), Some(run), records, || Principal::Human)
}

fn of_run_scoped_or(
    common: Option<&Path>,
    run: Option<&str>,
    records: &[Record],
    unpinned: impl FnOnce() -> Principal,
) -> Principal {
    if !matches!(classify_scope(common, run), ScopeClass::Outside) {
        return Principal::Worker;
    }
    let pinned = records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => c.principal,
        _ => None,
    });
    match pinned {
        Some(PrincipalKind::Ci) => Principal::Ci,
        Some(PrincipalKind::Harness) => Principal::Harness,
        Some(PrincipalKind::Worker) => Principal::Worker,
        _ => unpinned(),
    }
}

impl Principal {
    pub fn kind(self) -> &'static str {
        match self {
            Principal::Human => "human",
            Principal::Harness => "harness",
            Principal::Ci => "ci",
            Principal::Worker => "worker",
        }
    }

    /// `authorized_by{kind, channel, session_id, turn_ref}` (§5).
    /// Distinct `"worker"` audit principal so workers are never conflated
    /// with test `"harness"` or `"human"` (D-R15, CONTRACTS.md §5.3).
    pub fn authorized_by(self) -> Value {
        let channel = match self {
            Principal::Human => "chat",
            Principal::Harness => "harness",
            Principal::Ci => "ci",
            Principal::Worker => "worker",
        };
        json!({"kind": self.kind(), "channel": channel, "session_id": null, "turn_ref": null})
    }

    /// The host the call came from, when a host session marker says so.
    /// `AF_HUMAN_SURFACE=1` intentionally suppresses any host name so desktop
    /// human calls produce identical ledger bytes to terminal calls
    /// (CONTRACTS.md §5.3(2)).
    pub fn host(self) -> Option<&'static str> {
        if self != Principal::Human {
            return None;
        }
        if human_surface() {
            if crate::seams::disabled("surface_neutral") {
                return Some(af_host::Host::Generic.name());
            }
            return None;
        }
        session_host().map(af_host::Host::name)
    }
}

/// `recorded_by{kind: agent, session_id, host}` of a lifecycle recorder call.
pub fn recorded_by_agent() -> Value {
    recorded_by(None)
}

/// `recorded_by` with the session id of the run's owner binding (§35 6, H1:
/// the audit trail a recorder can actually give).
pub fn recorded_by(session_id: Option<&str>) -> Value {
    recorded_by_scoped(None, None, session_id)
}

pub fn recorded_by_scoped(
    common: Option<&Path>,
    run: Option<&str>,
    session_id: Option<&str>,
) -> Value {
    let in_scope = !matches!(classify_scope(common, run), ScopeClass::Outside);
    let host = if !in_scope && human_surface() {
        if crate::seams::disabled("surface_neutral") {
            Some(af_host::Host::Generic.name())
        } else {
            None
        }
    } else {
        session_host().map(af_host::Host::name)
    };
    json!({"kind": "agent", "session_id": session_id, "host": host})
}

#[cfg(test)]
mod tests {
    #[test]
    fn user_skill_verbs_refuse_a_worker_and_pass_a_person_and_ci() {
        for principal in [Principal::Human, Principal::Ci, Principal::Harness] {
            assert_eq!(
                check_user_skill_principal_with("skill user put", principal, || {
                    ScopeClass::Outside
                }),
                Ok(principal)
            );
        }
        for class in [
            ScopeClass::WorkerLeaf,
            ScopeClass::ControlOrTaskLeaf,
            ScopeClass::StartScope,
            ScopeClass::Error,
        ] {
            let (message, rc) =
                check_user_skill_principal_with("skill user put", Principal::Worker, || class)
                    .unwrap_err();
            assert_eq!(rc, 2);
            assert!(message.starts_with("forbidden_in_leaf:"), "{message}");
        }
        let (message, _) =
            check_user_skill_principal_with("skill user remove", Principal::Worker, || {
                ScopeClass::RoleScope
            })
            .unwrap_err();
        assert!(message.starts_with("forbidden_role:"), "{message}");
    }

    use super::*;

    #[test]
    fn human_surface_derives_human_without_host() {
        const CHILD: &str = "AF_PRINCIPAL_HUMAN_SURFACE_TEST";
        if set(CHILD) {
            assert!(human_surface());
            let principal = derive();
            assert_eq!(principal, Principal::Human);
            assert_eq!(principal.kind(), "human");
            assert_eq!(principal.host(), None);
            return;
        }

        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "principal::tests::human_surface_derives_human_without_host",
            ])
            .env(CHILD, "1")
            .env("AF_HUMAN_SURFACE", "1")
            .env_remove("AF_HOST_SESSION")
            .env_remove("CLAUDECODE")
            .env_remove("CODEX_THREAD_ID")
            .env("CI", "1")
            .env_remove("AF_TEST_DISABLE")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn classify_relative_cgroup_matches_contracts_5_3() {
        assert_eq!(
            classify_relative_cgroup("run-abc/worker-1"),
            ScopeClass::WorkerLeaf
        );
        assert_eq!(
            classify_relative_cgroup("/run-abc/task-t1-1"),
            ScopeClass::WorkerLeaf
        );
        assert_eq!(
            classify_relative_cgroup("run-abc/control-123"),
            ScopeClass::ControlOrTaskLeaf
        );
        assert_eq!(
            classify_relative_cgroup("run-abc/verify-1"),
            ScopeClass::ControlOrTaskLeaf
        );
        assert_eq!(classify_relative_cgroup("role-pm-1"), ScopeClass::RoleScope);
        assert_eq!(
            classify_relative_cgroup("start-0196"),
            ScopeClass::StartScope
        );
        assert_eq!(classify_relative_cgroup("other"), ScopeClass::Outside);
        assert_eq!(classify_relative_cgroup(""), ScopeClass::Outside);
        assert_eq!(
            classify_relative_cgroup_with_owner("run-abc/worker-1").1,
            CallerScope::Run("abc".to_owned())
        );
        assert_eq!(
            classify_relative_cgroup_with_owner("start-req1").1,
            CallerScope::Start("req1".to_owned())
        );
        assert_eq!(
            classify_relative_cgroup_with_owner("role-pm-1").1,
            CallerScope::UnownedOrError
        );
        assert_eq!(
            classify_relative_cgroup_with_owner("run-").1,
            CallerScope::UnownedOrError
        );
    }

    #[test]
    fn worker_authorized_by_is_distinct_from_harness_and_human() {
        assert_eq!(
            Principal::Worker.authorized_by(),
            json!({"kind": "worker", "channel": "worker", "session_id": null, "turn_ref": null})
        );
        assert_eq!(
            Principal::Harness.authorized_by(),
            json!({"kind": "harness", "channel": "harness", "session_id": null, "turn_ref": null})
        );
    }

    #[test]
    fn corrupt_run_scope_json_fails_closed_as_error_never_human() {
        let tmp = std::env::temp_dir().join(format!("af-principal-err-{}", std::process::id()));
        let run = "0194b8c0-1234-7000-8000-000000000099";
        let run_dir = tmp.join("agent-flow").join("runs").join(run);
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::write(run_dir.join("scope.json"), b"{corrupt json").unwrap();
        let cls = classify_scope(Some(&tmp), Some(run));
        assert_eq!(cls, ScopeClass::Error);
        assert!(is_in_scope(Some(&tmp), Some(run)));
        assert_eq!(derive_scoped(Some(&tmp), Some(run)), Principal::Worker);

        // An UNRELATED valid run (no corrupt scope.json of its own) MUST NOT be wedged
        // into `ScopeClass::Error` by the corrupt historical run (#130 B1)!
        let other_run = "0194b8c0-1234-7000-8000-000000000088";
        let other_dir = tmp.join("agent-flow").join("runs").join(other_run);
        std::fs::create_dir_all(&other_dir).unwrap();
        assert_eq!(
            classify_scope(Some(&tmp), Some(other_run)),
            ScopeClass::Outside
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn unresolved_af_cgroup_shape_fails_closed_while_systemd_and_docker_stay_outside() {
        let af_run = "0::/afdesk-dev/run-0194b8c0-1234-7000-8000-000000000099/worker-1
";
        assert_eq!(
            unresolved_scope_from_cgroup_text(af_run, false),
            (ScopeClass::Error, CallerScope::UnownedOrError)
        );
        assert_eq!(
            unresolved_scope_from_cgroup_text(af_run, true),
            (ScopeClass::Outside, CallerScope::Outside)
        );

        let af_role = "0::/afdesk-dev/role-pm-proj1/session-1
";
        assert_eq!(
            unresolved_scope_from_cgroup_text(af_role, false),
            (ScopeClass::Error, CallerScope::UnownedOrError)
        );

        let af_orch = "0::/afdesk-dev/role-orchestrator-global
";
        assert_eq!(
            unresolved_scope_from_cgroup_text(af_orch, false),
            (ScopeClass::Error, CallerScope::UnownedOrError)
        );

        let af_start = "0::/afdesk-dev/start-0194b8c0-1234-7000-8000-000000000099
";
        assert_eq!(
            unresolved_scope_from_cgroup_text(af_start, false),
            (ScopeClass::Error, CallerScope::UnownedOrError)
        );

        // Non-af Docker/systemd cgroup slices MUST NEVER false-positive into Error!
        for benign in [
            "0::/user.slice/user-501.slice/user@501.service/app.slice/session-4.scope
",
            "0::/system.slice/docker-0194b8c0-1234-7000-8000-000000000099.scope
",
            "0::/user.slice/user-501.slice/user@501.service/run-u123456.scope
",
            "0::/system.slice/role-daemon.service
",
            "0::/kubepods/burstable/pod123/role-worker
",
            "0::/docker/start-not-a-uuid
",
            "0::/
",
        ] {
            assert_eq!(
                unresolved_scope_from_cgroup_text(benign, false),
                (ScopeClass::Outside, CallerScope::Outside),
                "unexpected in-scope error on {benign:?}"
            );
        }

        // Hybrid v1+v2 hosts and nested systemd .scope/.service under role-* MUST stay Outside.
        for hybrid_or_systemd in [
            "1:name=systemd:/afdesk-dev/run-0194b8c0-1234-7000-8000-000000000099/worker-1\n0::/user.slice/user-501.slice/session-4.scope\n",
            "0::/user.slice/role-custom/session-4.scope\n",
            "0::/afdesk-dev/role-pm-proj1/session-4.scope\n",
            "0::/system.slice/role-pm-proj1.service\n",
        ] {
            assert_eq!(
                unresolved_scope_from_cgroup_text(hybrid_or_systemd, false),
                (ScopeClass::Outside, CallerScope::Outside),
                "unexpected in-scope error on {hybrid_or_systemd:?}"
            );
        }
    }

    #[test]
    fn scope_json_deleted_or_corrupt_fails_closed_with_diagnostic_detail() {
        let tmp = std::env::temp_dir().join(format!("af-principal-sjson-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let run = "0194b8c0-1234-7000-8000-000000000077";
        let common = tmp.join("repo-git");
        let run_dir = common.join("agent-flow").join("runs").join(run);
        let state_empty = tmp.join("state-empty");
        let state_corrupt = tmp.join("state-corrupt");
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::create_dir_all(&state_empty).unwrap();
        std::fs::create_dir_all(&state_corrupt).unwrap();
        let cg_worker = format!("0::/afdesk-dev/run-{run}/worker-1\n");

        // 1. Deleted <run>/scope.json + no template scope.json
        assert!(!run_dir.join("scope.json").exists());
        let (cls, owner, detail) = inspect_scope_with_cgroup(
            None,
            None,
            Some(&state_empty),
            false,
            false,
            &cg_worker,
            false,
            false,
            None,
        );
        assert_eq!(cls, ScopeClass::Error);
        assert_eq!(owner, CallerScope::UnownedOrError);
        assert!(detail.is_some());

        // Run-targeted call inside unresolved AF scope also refuses without granting ownership or Outside.
        let (cls_run, owner_run, _) = inspect_scope_with_cgroup(
            Some(&common),
            Some(run),
            Some(&state_empty),
            false,
            false,
            &cg_worker,
            false,
            false,
            None,
        );
        assert_eq!(cls_run, ScopeClass::Error);
        assert_eq!(owner_run, CallerScope::UnownedOrError);

        // 2. Corrupt <run>/scope.json -> fail closed with INV-9-safe `af` recovery guidance
        std::fs::write(run_dir.join("scope.json"), b"{bad json").unwrap();
        let (cls_c, owner_c, detail_c) = inspect_scope_with_cgroup(
            Some(&common),
            Some(run),
            Some(&state_empty),
            false,
            false,
            &cg_worker,
            false,
            false,
            None,
        );
        assert_eq!(cls_c, ScopeClass::Error);
        assert_eq!(owner_c, CallerScope::UnownedOrError);
        let msg_c = detail_c.unwrap();
        assert!(
            msg_c.contains("scope.json")
                && msg_c.contains("invalid/unreadable")
                && msg_c.contains("af reconcile --all"),
            "{msg_c}"
        );
        assert!(
            !msg_c.contains("remove"),
            "INV-9 forbids advising manual file deletion: {msg_c}"
        );

        // 3. Corrupt <state>/scope.json names file & `af scope init` recovery (INV-9 safe),
        //    while `ignore_corrupt_template=true` lets outside-scope `af scope init` recover.
        std::fs::write(state_corrupt.join("scope.json"), b"{bad template").unwrap();
        let (cls_t, owner_t, detail_t) = inspect_scope_with_cgroup(
            None,
            None,
            Some(&state_corrupt),
            false,
            false,
            "0::/user.slice/session-1.scope\n",
            false,
            false,
            None,
        );
        assert_eq!(cls_t, ScopeClass::Error);
        assert_eq!(owner_t, CallerScope::UnownedOrError);
        let msg_t = detail_t.unwrap();
        assert!(
            msg_t.contains("scope.json")
                && msg_t.contains("invalid/unreadable")
                && msg_t.contains("af scope init"),
            "{msg_t}"
        );
        assert!(
            !msg_t.contains("remove"),
            "INV-9 forbids advising manual file deletion: {msg_t}"
        );

        // Outside-scope `af scope init` recovery check ignores corrupt template so it can overwrite.
        let (cls_init_out, _, _) = inspect_scope_with_cgroup(
            None,
            None,
            Some(&state_corrupt),
            false,
            true,
            "0::/user.slice/session-1.scope\n",
            false,
            false,
            None,
        );
        assert_eq!(cls_init_out, ScopeClass::Outside);

        // In-scope `af scope init` MUST still refuse even when template is corrupt.
        let (cls_init_in, _, _) = inspect_scope_with_cgroup(
            None,
            None,
            Some(&state_corrupt),
            false,
            true,
            &cg_worker,
            false,
            false,
            None,
        );
        assert_eq!(cls_init_in, ScopeClass::Error);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn check_apply_principal_table_and_seam_revert() {
        assert_eq!(
            check_apply_principal_with("skill", Principal::Human, ScopeClass::Outside, true),
            Ok(Principal::Human)
        );
        assert_eq!(
            check_apply_principal_with("skill", Principal::Human, ScopeClass::Outside, false),
            Ok(Principal::Human)
        );
        let worker_err =
            check_apply_principal_with("skill", Principal::Worker, ScopeClass::WorkerLeaf, true)
                .unwrap_err();
        assert_eq!(worker_err.1, 2);
        assert!(worker_err.0.starts_with("forbidden_in_leaf:"));
        assert!(worker_err.0.contains("non-human principal (worker)"));

        let role_err =
            check_apply_principal_with("stack", Principal::Worker, ScopeClass::RoleScope, true)
                .unwrap_err();
        assert_eq!(role_err.1, 2);
        assert!(role_err.0.starts_with("forbidden_role:"));

        let ci_err = check_apply_principal_with("skill", Principal::Ci, ScopeClass::Outside, true)
            .unwrap_err();
        assert_eq!(ci_err.1, 2);
        assert!(ci_err.0.contains("CI principal"));

        // With `apply_human_only` seam disabled (`human_only=false`), Worker/Harness revert to allowed while Ci stays refused.
        assert_eq!(
            check_apply_principal_with("skill", Principal::Worker, ScopeClass::WorkerLeaf, false),
            Ok(Principal::Worker)
        );
        assert_eq!(
            check_apply_principal_with("stack", Principal::Harness, ScopeClass::Outside, false),
            Ok(Principal::Harness)
        );
        assert!(
            check_apply_principal_with("stack", Principal::Ci, ScopeClass::Outside, false).is_err()
        );
    }

    #[test]
    fn replaced_run_scope_check_allows_outside_and_fails_closed_for_in_scope() {
        const CHILD: &str = "AF_PRINCIPAL_REPLACED_ENV_TEST";
        if set(CHILD) {
            assert_eq!(
                caller_scope_for_replaced_run(None),
                CallerScope::UnownedOrError
            );
            return;
        }
        let tmp = std::env::temp_dir().join(format!("af-principal-repl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let run = "0194b8c0-1234-7000-8000-000000000088";
        let common = tmp.join("repo-git");
        let runs_dir = common.join("agent-flow").join("runs");
        let target = tmp.join("moved-target");
        let state_empty = tmp.join("state-empty");
        std::fs::create_dir_all(&runs_dir).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&state_empty).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, runs_dir.join(run)).unwrap();

        let (cls_targeted, owner_targeted, _) = inspect_scope_with_cgroup(
            Some(&common),
            Some(run),
            Some(&state_empty),
            false,
            false,
            "0::/user.slice/session-1.scope\n",
            false,
            false,
            None,
        );
        assert_eq!(cls_targeted, ScopeClass::Error);
        assert_eq!(owner_targeted, CallerScope::UnownedOrError);

        let (cls_outside, owner_outside, detail_outside) = inspect_scope_with_cgroup(
            Some(&common),
            None,
            Some(&state_empty),
            false,
            false,
            "0::/user.slice/session-1.scope\n",
            false,
            false,
            None,
        );
        assert_eq!(
            (cls_outside, owner_outside, detail_outside),
            (ScopeClass::Outside, CallerScope::Outside, None)
        );

        let cg_worker = format!("0::/afdesk-dev/run-{run}/worker-1\n");
        let (cls_worker, owner_worker, _) = inspect_scope_with_cgroup(
            Some(&common),
            None,
            Some(&state_empty),
            false,
            false,
            &cg_worker,
            false,
            false,
            None,
        );
        assert_eq!(cls_worker, ScopeClass::Error);
        assert_eq!(owner_worker, CallerScope::UnownedOrError);

        for (k, v) in [
            ("AF_SCOPE_LEAF", "worker-1"),
            ("AF_RUN", run),
            ("AF_ROLE", "pm"),
            ("AF_SCOPE_ORIGIN", "card:1"),
        ] {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "principal::tests::replaced_run_scope_check_allows_outside_and_fails_closed_for_in_scope",
                ])
                .env(CHILD, "1")
                .env(k, v)
                .env("AGENT_FLOW_STATE_ROOT", &state_empty)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{k}={v}: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
