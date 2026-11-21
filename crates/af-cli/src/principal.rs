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

use std::collections::BTreeSet;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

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
    inspect_scope(common, run).0
}

/// Return both scope class and verified owning run/start identity from kernel cgroups (`#83` B4).
pub fn caller_scope(common: Option<&Path>, run: Option<&str>) -> CallerScope {
    inspect_scope(common, run).1
}

#[cfg(any(target_os = "linux", test))]
fn cgroup_text_has_af_scope_shape(text: &str) -> bool {
    text.lines().any(|line| {
        line.split_once(':')
            .and_then(|(_, rest)| rest.split_once(':'))
            .map(|(_, path)| path.trim())
            .is_some_and(crate::control::cgroup_path_has_scope_segment)
    })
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

fn inspect_scope(common: Option<&Path>, run: Option<&str>) -> (ScopeClass, CallerScope) {
    // Always verify `/proc/self/cgroup` is readable on Linux so 0 opened roots
    // cannot mask a kernel/procfs read failure (#129 M9). Never cache across calls
    // because K4/K7 migrate processes into `control-*`/`start-*` scopes mid-process (#130 #4).
    #[cfg(target_os = "linux")]
    let Ok(cgroup_text) = std::fs::read_to_string("/proc/self/cgroup") else {
        return (ScopeClass::Error, CallerScope::UnownedOrError);
    };

    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut saw_error = false;
    let mut check_root =
        |root: af_sandbox::cgroup::Root, saw_err: &mut bool| -> Option<(ScopeClass, CallerScope)> {
            if !seen_paths.insert(root.path().to_path_buf()) {
                return None;
            }
            match af_sandbox::cgroup::self_scope_rel(&root) {
                Ok(Some(rel)) => {
                    let inspected = classify_relative_cgroup_with_owner(&rel);
                    (!matches!(inspected.0, ScopeClass::Outside)).then_some(inspected)
                }
                Ok(None) => None,
                Err(e) if e.kind() == io::ErrorKind::Unsupported => None,
                Err(_) => {
                    *saw_err = true;
                    None
                }
            }
        };

    // 1. Target run's pinned scope.json (fail closed if target run's scope.json is corrupt!).
    if let (Some(common), Some(run)) = (common, run)
        && !crate::seams::disabled("run_scope_pin")
    {
        let run_dir = common.join("agent-flow").join("runs").join(run);
        match af_sandbox::cgroup::Root::from_run(&run_dir) {
            Ok(Some(r)) => {
                if let Some(res) = check_root(r, &mut saw_error) {
                    return res;
                }
            }
            Ok(None) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::Unsupported
                ) => {}
            Err(_) => saw_error = true,
        }
    }

    // 2. Caller's template scope.json (fail closed if caller template is corrupt/unreadable!).
    let env = af_install::state_root::Env::from_process();
    if let Ok(state) = af_install::state_root::state_root(&env) {
        match af_sandbox::cgroup::Root::from_template(&state) {
            Ok(Some(r)) => {
                if let Some(res) = check_root(r, &mut saw_error) {
                    return res;
                }
            }
            Ok(None) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::Unsupported
                ) => {}
            Err(_) => saw_error = true,
        }
    }

    // 3. Other pinned run scope.json entries in the repository (covers cross-root targeting
    //    and callers that omitted `common`/`run` or cleared state_root).
    //    CRITICAL (INV-8, INV-9, #130 B1): a corrupt/unreadable UNRELATED historical run's
    //    scope.json MUST NOT set `saw_error` or wedge the entire repository into `Worker`!
    let inferred_common = common.map(Path::to_path_buf).or_else(|| {
        std::env::current_dir()
            .ok()
            .and_then(|d| af_git::common_dir(&d).ok())
    });
    if let Some(repo_common) = inferred_common {
        let runs_dir = repo_common.join("agent-flow").join("runs");
        if let Ok(entries) = std::fs::read_dir(&runs_dir) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                if let Ok(Some(r)) = af_sandbox::cgroup::Root::from_run(&entry.path())
                    && let Some(res) = check_root(r, &mut saw_error)
                {
                    return res;
                }
            }
        }
    }

    if saw_error {
        (ScopeClass::Error, CallerScope::UnownedOrError)
    } else {
        #[cfg(target_os = "linux")]
        {
            unresolved_scope_from_cgroup_text(
                &cgroup_text,
                crate::seams::disabled("pin_verb_guard"),
            )
        }
        #[cfg(not(target_os = "linux"))]
        (ScopeClass::Outside, CallerScope::Outside)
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

/// Whether a host session marker is set (§35 6: `start --harness` refuses it).
pub fn session_marker() -> bool {
    session_host().is_some()
}

/// The principal of a call outside any run (`start`, steps 0, 2–5).
pub fn derive() -> Principal {
    derive_scoped(None, None)
}

/// Scope-aware principal derivation (CONTRACTS.md §5.3).
pub fn derive_scoped(common: Option<&Path>, run: Option<&str>) -> Principal {
    if !matches!(classify_scope(common, run), ScopeClass::Outside) {
        return Principal::Worker;
    }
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

/// The principal of a call on a run (step 0 scope-first, step 1 run pin, then [`derive`]).
pub fn of_run(records: &[Record]) -> Principal {
    of_run_scoped(None, None, records)
}

/// Enforce `apply` layer principal check (CONTRACTS.md §5.3, M0 DC-1a):
/// requires [`Principal::Human`], reverting to rejecting only [`Principal::Ci`]
/// when `seams::disabled("apply_human_only")`.
pub(crate) fn check_apply_principal(layer: &str) -> Result<Principal, (String, u8)> {
    let principal = derive();
    let human_only = !crate::seams::disabled("apply_human_only");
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
    } else if matches!(classify_scope(None, None), ScopeClass::RoleScope) {
        format!(
            "{layer}: forbidden_role: applying {layer} declarations is a person's step outside role scopes; nothing was written"
        )
    } else {
        format!(
            "{layer}: forbidden_in_leaf: refused for non-human principal ({}) — applying {layer} declarations is a person's step; nothing was written",
            principal.kind()
        )
    };
    Err((msg, 2))
}

/// Scope-aware principal of a call on a specific run (CONTRACTS.md §5.3(1)).
pub fn of_run_scoped(common: Option<&Path>, run: Option<&str>, records: &[Record]) -> Principal {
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
        _ => derive_scoped(common, run),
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
        if self != Principal::Human || human_surface() {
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
    let host = if human_surface() {
        None
    } else {
        session_host().map(af_host::Host::name)
    };
    json!({"kind": "agent", "session_id": session_id, "host": host})
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
