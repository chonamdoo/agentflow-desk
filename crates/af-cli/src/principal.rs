//! The CLI principal (design §13 D-R15): who a recorder or lifecycle call
//! acts for. It is derived, never an argument: `--no-approval`, a `CI`
//! environment, or a call with neither a terminal nor a host session
//! environment is `ci`; a host session (`CLAUDECODE`) or a terminal is the
//! human at the chat. `actor.kind` is a self-report; the audit record is
//! `authorized_by` (§13).

use std::io::IsTerminal;

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Principal {
    Human,
    Ci,
}

fn set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// The host session environments a 1a host exports to its tool calls.
const HOST_ENV: [&str; 1] = ["CLAUDECODE"];

pub fn derive(no_approval: bool) -> Principal {
    if no_approval || set("CI") {
        return Principal::Ci;
    }
    if HOST_ENV.iter().any(|n| set(n)) || std::io::stdin().is_terminal() {
        Principal::Human
    } else {
        Principal::Ci
    }
}

impl Principal {
    pub fn kind(self) -> &'static str {
        match self {
            Principal::Human => "human",
            Principal::Ci => "ci",
        }
    }

    /// `authorized_by{kind, channel, session_id, turn_ref}` (§5).
    pub fn authorized_by(self) -> Value {
        let channel = match self {
            Principal::Human => "chat",
            Principal::Ci => "ci",
        };
        json!({"kind": self.kind(), "channel": channel, "session_id": null, "turn_ref": null})
    }

    /// The host the call came from, when a host session environment says so.
    pub fn host(self) -> Option<&'static str> {
        set("CLAUDECODE").then_some("claude")
    }
}

/// `recorded_by{kind: agent, session_id, host}` of a lifecycle recorder call.
pub fn recorded_by_agent() -> Value {
    json!({"kind": "agent", "session_id": null, "host": set("CLAUDECODE").then_some("claude")})
}
