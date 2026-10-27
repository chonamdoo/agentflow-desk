//! Landlock allow-list profiles, ABI probe and process supervision (design §9,
//! §20.2 PR 8).
//!
//! - [`profile`]: the verify and reviewer profiles as pure data.
//! - [`backend`]: the Landlock capability probe (ABI >= 2), ruleset
//!   construction and the `pre_exec` confinement (`PR_SET_NO_NEW_PRIVS` +
//!   `landlock_restrict_self`).
//! - [`supervise`]: process group, `(pid, start_time)`, timeout SIGTERM ->
//!   5 s -> SIGKILL, reap, output limit independent of the exit status.
//!
//! There is no unconfined fallback: without a backend nothing is launched.

pub mod backend;
pub mod profile;
pub mod supervise;

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

pub use backend::{Backend, PrepareError, REQUIRED_ABI, launchable, probe};
pub use profile::{
    Profile, ProfileKind, ReviewerPaths, SystemView, VerifyPaths, reviewer_profile, verify_profile,
};
pub use supervise::{KILL_GRACE, Limits, Outcome, same_process};

/// Why a sandboxed execution did not start.
#[derive(Debug)]
pub enum ExecError {
    /// No Landlock backend (or ABI below the minimum).
    Unavailable(Backend),
    Prepare(PrepareError),
    Io(std::io::Error),
}

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecError::Unavailable(backend) => match backend.abi() {
                Some(abi) => write!(
                    f,
                    "sandbox backend unavailable: landlock abi {abi} < {REQUIRED_ABI}"
                ),
                None => write!(f, "sandbox backend unavailable: landlock not supported"),
            },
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

/// Run `argv` confined by `profile` under supervision.
pub fn execute(
    backend: Backend,
    profile: &Profile,
    argv: &[OsString],
    limits: Limits,
) -> Result<Outcome, ExecError> {
    if !backend.is_available() {
        return Err(ExecError::Unavailable(backend));
    }
    let Some((program, args)) = argv.split_first() else {
        return Err(ExecError::Io(std::io::Error::other("empty argv")));
    };
    let mut prepared = backend::prepare(profile).map_err(ExecError::Prepare)?;
    let mut command = Command::new(program);
    command.args(args).current_dir(&profile.cwd);
    supervise::run(command, limits, move || prepared.confine_in_child()).map_err(ExecError::Io)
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
        (libc::ETXTBSY, "ETXTBSY"),
        (libc::ENOMEM, "ENOMEM"),
        (backend::RESTRICT_FAILED_ERRNO, "sandbox_restrict_failed"),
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
    let profiles: Vec<String> = launchable(backend, ProfileKind::ALL.to_vec())
        .iter()
        .map(|kind| format!("\"{}\"", kind.name()))
        .collect();
    let name = if backend.is_available() {
        "\"landlock\""
    } else {
        "null"
    };
    format!(
        "{{\"abi\": {}, \"backend\": {name}, \"launchable_profiles\": [{}], \"required_abi\": {REQUIRED_ABI}}}",
        json_opt(backend.abi()),
        profiles.join(", "),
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
            "\"pid\": {}, \"profile\": \"{}\", \"signal\": {}, \"spawn_error\": {}, ",
            "\"start_time\": {}, \"stderr\": {}, \"stdout\": {}, \"timed_out\": {}, \"unreaped\": {}}}"
        ),
        json_opt(backend.abi()),
        json_opt(outcome.exit_code),
        outcome.output_truncated,
        json_opt(outcome.pgid),
        json_opt(outcome.pid),
        kind.name(),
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
    fn probe_without_backend_lists_no_launchable_profile() {
        assert_eq!(
            probe_json(Backend::Unavailable { abi: None }),
            "{\"abi\": null, \"backend\": null, \"launchable_profiles\": [], \"required_abi\": 2}"
        );
        assert_eq!(
            probe_json(Backend::Unavailable { abi: Some(1) }),
            "{\"abi\": 1, \"backend\": null, \"launchable_profiles\": [], \"required_abi\": 2}"
        );
        assert_eq!(
            probe_json(Backend::Landlock { abi: 7 }),
            "{\"abi\": 7, \"backend\": \"landlock\", \"launchable_profiles\": [\"reviewer\", \"verify\"], \"required_abi\": 2}"
        );
    }

    #[test]
    fn execute_refuses_to_run_without_a_backend() {
        let profile = reviewer_profile(&ReviewerPaths {
            checkout: "/".into(),
            scratch: "/nonexistent-fixture-scratch".into(),
            provider_state: "/nonexistent-fixture-state".into(),
        });
        let limits = Limits {
            timeout: std::time::Duration::from_secs(1),
            grace: KILL_GRACE,
            output_limit: 16,
        };
        let result = execute(
            Backend::Unavailable { abi: None },
            &profile,
            &["/bin/true".into()],
            limits,
        );
        assert!(matches!(result, Err(ExecError::Unavailable(_))));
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
    }
}
