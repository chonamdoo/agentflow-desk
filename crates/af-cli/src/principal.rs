//! The CLI principal (design §13 D-R15, v2.10.10 order): who a recorder or
//! lifecycle call acts for. It is derived, never an argument:
//!
//! 1. a run whose `run.created.principal` is `ci` (`--no-approval`) stays `ci`;
//! 2. a host session marker the host adapter declares (af-host
//!    `Host::session_markers`: claude `CLAUDECODE`, generic
//!    `AF_HOST_SESSION`) is the human at the chat — even inside `CI`;
//! 3. `CI` is `ci`;
//! 4. a terminal is the human;
//! 5. otherwise `ci`.
//!
//! `actor.kind` is a self-report; the audit record is `authorized_by` (§13).

use std::io::IsTerminal;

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
}

fn set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

fn session_host() -> Option<af_host::Host> {
    af_host::session_host(set)
}

/// Whether a host session marker is set (§35 6: `start --harness` refuses it).
pub fn session_marker() -> bool {
    session_host().is_some()
}

/// The principal of a call outside any run (`start`, scope-first §5.3(1) then steps 2–5).
pub fn derive() -> Principal {
    // CONTRACTS.md §5.3(1): a caller inside a worker/task leaf is never `human`,
    // even if host session markers are inherited in its environment.
    if crate::control::self_in_worker_or_task_leaf() {
        return Principal::Ci;
    }
    if session_host().is_some() {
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

/// The principal of a call on a run (step 1, then [`derive`]).
pub fn of_run(records: &[Record]) -> Principal {
    let pinned = records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => c.principal,
        _ => None,
    });
    match pinned {
        Some(PrincipalKind::Ci) => Principal::Ci,
        Some(PrincipalKind::Harness) => Principal::Harness,
        _ => derive(),
    }
}

impl Principal {
    pub fn kind(self) -> &'static str {
        match self {
            Principal::Human => "human",
            Principal::Harness => "harness",
            Principal::Ci => "ci",
        }
    }

    /// `authorized_by{kind, channel, session_id, turn_ref}` (§5).
    pub fn authorized_by(self) -> Value {
        let channel = match self {
            Principal::Human => "chat",
            Principal::Harness => "harness",
            Principal::Ci => "ci",
        };
        json!({"kind": self.kind(), "channel": channel, "session_id": null, "turn_ref": null})
    }

    /// The host the call came from, when a host session marker says so.
    pub fn host(self) -> Option<&'static str> {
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
    json!({"kind": "agent", "session_id": session_id, "host": session_host().map(af_host::Host::name)})
}
