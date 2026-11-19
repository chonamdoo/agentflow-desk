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
#[cfg(not(test))]
use std::collections::HashMap;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::sync::{Mutex, OnceLock};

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
    #[cfg(not(test))]
    {
        type ScopeCacheKey = (Option<PathBuf>, Option<String>);
        static CACHE: OnceLock<Mutex<HashMap<ScopeCacheKey, ScopeClass>>> = OnceLock::new();
        let key = (common.map(Path::to_path_buf), run.map(str::to_owned));
        let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = map.lock()
            && let Some(&cached) = guard.get(&key)
        {
            return cached;
        }
        let computed = classify_scope_uncached(common, run);
        if let Ok(mut guard) = map.lock() {
            guard.insert(key, computed);
        }
        computed
    }
    #[cfg(test)]
    {
        classify_scope_uncached(common, run)
    }
}

fn classify_scope_uncached(common: Option<&Path>, run: Option<&str>) -> ScopeClass {
    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut saw_error = false;
    let mut check_root =
        |root: af_sandbox::cgroup::Root, saw_err: &mut bool| -> Option<ScopeClass> {
            if !seen_paths.insert(root.path().to_path_buf()) {
                return None;
            }
            match af_sandbox::cgroup::self_scope_rel(&root) {
                Ok(Some(rel)) => {
                    let cls = classify_relative_cgroup(&rel);
                    (!matches!(cls, ScopeClass::Outside)).then_some(cls)
                }
                Ok(None) => None,
                Err(e) if e.kind() == io::ErrorKind::Unsupported => None,
                Err(_) => {
                    *saw_err = true;
                    None
                }
            }
        };

    // 1. Target run's pinned scope.json.
    if let (Some(common), Some(run)) = (common, run)
        && !crate::seams::disabled("run_scope_pin")
    {
        let run_dir = common.join("agent-flow").join("runs").join(run);
        match af_sandbox::cgroup::Root::from_run(&run_dir) {
            Ok(Some(r)) => {
                if let Some(cls) = check_root(r, &mut saw_error) {
                    return cls;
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

    // 2. Caller's template scope.json.
    let env = af_install::state_root::Env::from_process();
    if let Ok(state) = af_install::state_root::state_root(&env) {
        match af_sandbox::cgroup::Root::from_template(&state) {
            Ok(Some(r)) => {
                if let Some(cls) = check_root(r, &mut saw_error) {
                    return cls;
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

    // 3. Any pinned run scope.json in the repository (covers cross-root targeting
    //    and callers that didn't pass `common`/`run` or cleared state_root).
    let inferred_common = common.map(Path::to_path_buf).or_else(|| {
        std::env::current_dir()
            .ok()
            .and_then(|d| af_git::common_dir(&d).ok())
    });
    if let Some(repo_common) = inferred_common {
        let runs_dir = repo_common.join("agent-flow").join("runs");
        match std::fs::read_dir(&runs_dir) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                        continue;
                    }
                    match af_sandbox::cgroup::Root::from_run(&entry.path()) {
                        Ok(Some(r)) => {
                            if let Some(cls) = check_root(r, &mut saw_error) {
                                return cls;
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
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => saw_error = true,
        }
    }

    if saw_error {
        ScopeClass::Error
    } else {
        ScopeClass::Outside
    }
}

fn classify_relative_cgroup(rel: &str) -> ScopeClass {
    let trimmed = rel.trim_start_matches('/');
    let mut parts = trimmed.split('/');
    let Some(first) = parts.next() else {
        return ScopeClass::Outside;
    };
    if first.starts_with("run-") {
        if let Some(leaf) = parts.next() {
            if leaf.starts_with("worker-") || leaf.starts_with("task-") {
                return ScopeClass::WorkerLeaf;
            }
            if !leaf.is_empty() {
                return ScopeClass::ControlOrTaskLeaf;
            }
        }
        return ScopeClass::ControlOrTaskLeaf;
    }
    if first.starts_with("role-") {
        return ScopeClass::RoleScope;
    }
    if first.starts_with("start-") {
        return ScopeClass::StartScope;
    }
    ScopeClass::Outside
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
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
