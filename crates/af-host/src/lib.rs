//! Host adapters (design §3 Host adapter, §8.2; R12 r1 §3).
//!
//! The host enum is closed (`{claude, codex, omp, pi, generic}`); stage 1a
//! ships the `claude` and `generic` adapters. Every function here is pure
//! over bytes: the caller (`af-cli`, later the hook binaries) does the IO.
//! Nothing in this crate is a gate input — a host report is routing data
//! (§9, R12 K4·K5), and `next()` never reads host fields (INV-2 부기).
#![forbid(unsafe_code)]

pub mod caps;
pub mod collect;
pub mod decision;
pub mod event;
pub mod input;
pub mod prefix;
pub mod time;
pub mod usage;

use serde::Serialize;

/// The closed host enum (design §3). `ci` is a principal, not a host.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Host {
    Claude,
    Codex,
    Omp,
    Pi,
    Generic,
}

/// Every host name, in the enum's declared order.
pub const KNOWN_HOSTS: [Host; 5] = [
    Host::Claude,
    Host::Codex,
    Host::Omp,
    Host::Pi,
    Host::Generic,
];

/// Hosts with an adapter in stage 1a (R12 r1 K12). Codex and OMP adapters
/// arrive in 1b after payload capture; there is no guessed adapter.
pub const ADAPTERS_1A: [Host; 2] = [Host::Claude, Host::Generic];

/// The diagnostic value for an attribution mismatch (R12 §3.3 rule 4).
pub const UNKNOWN_HOST: &str = "unknown";

impl Host {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Omp => "omp",
            Self::Pi => "pi",
            Self::Generic => "generic",
        }
    }

    /// Exact, case-sensitive name lookup.
    pub fn parse(name: &str) -> Option<Self> {
        KNOWN_HOSTS.into_iter().find(|host| host.name() == name)
    }

    pub fn has_1a_adapter(self) -> bool {
        ADAPTERS_1A.contains(&self)
    }

    /// The environment variables the host exports to the tool calls of its
    /// session (design §13 v2.10.10): a non-empty one makes the CLI
    /// principal the human at the chat. Hosts without a 1a adapter declare
    /// none (no guessed markers).
    pub fn session_markers(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["CLAUDECODE"],
            Self::Generic => &["AF_HOST_SESSION"],
            Self::Codex | Self::Omp | Self::Pi => &[],
        }
    }
}

/// The 1a host whose session marker is set in `is_set`'s environment.
pub fn session_host(is_set: impl Fn(&str) -> bool) -> Option<Host> {
    ADAPTERS_1A
        .into_iter()
        .find(|host| host.session_markers().iter().any(|name| is_set(name)))
}

/// The validation table for the string host fields of core records
/// (`actor.host`, `worker.started.host*`, `run.created.host_compat.host`):
/// a known host or the diagnostic `unknown` (R12 r1 §3.1). `af-cli` applies
/// it when it writes a record; `next()` never reads the field.
pub fn is_valid_host_field(value: &str) -> bool {
    value == UNKNOWN_HOST || Host::parse(value).is_some()
}

/// `sha256` of raw bytes, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_names_round_trip_and_are_exact() {
        for host in KNOWN_HOSTS {
            assert_eq!(Host::parse(host.name()), Some(host));
            assert_eq!(
                serde_json::to_value(host).unwrap(),
                serde_json::Value::String(host.name().to_owned())
            );
        }
        for bad in ["", "Claude", "claude ", "ci", "unknown", "codex-cli"] {
            assert_eq!(Host::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_claude_and_generic_have_1a_adapters() {
        let with: Vec<Host> = KNOWN_HOSTS
            .into_iter()
            .filter(|h| h.has_1a_adapter())
            .collect();
        assert_eq!(with, vec![Host::Claude, Host::Generic]);
    }

    #[test]
    fn host_field_table_accepts_known_hosts_and_unknown_only() {
        for host in KNOWN_HOSTS {
            assert!(is_valid_host_field(host.name()));
        }
        assert!(is_valid_host_field("unknown"));
        for bad in ["", "ci", "Claude", "claude\n", "human"] {
            assert!(!is_valid_host_field(bad), "{bad:?}");
        }
    }
}
