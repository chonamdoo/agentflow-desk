//! Declaration files (design §6 G-P15, §7.1, §16; R14 V28, R15 V29).
//!
//! Every file a person or the controller declares — profile YAML and its
//! `.local.yaml` overrides, `team.yaml`, `skills.local.yaml`,
//! `stacks.local.yaml` and the runtime-root staging JSON — goes through one
//! strict loader ([`yaml`]): duplicate keys, non-string keys, merges, anchors,
//! aliases, tags and multi-document streams stop with the file, line and key
//! (#300). The schemas above it are closed at every mapping level: an unknown
//! key or a value outside a closed set is an error naming its path and line,
//! never a default (#325, G-P15). Damaged or unsupported files are never read
//! as empty.
//!
//! The pure parts (loader, schemas, merges, digests) take bytes; the only IO
//! here is the staging store ([`staging`]) under `<common>/agent-flow/`.
#![forbid(unsafe_code)]

pub mod conformance;
pub mod edit;
pub mod error;
pub mod policy;
pub mod profile;
pub mod review_rules;
pub mod schema;
pub mod skills;
pub mod stacks;
pub mod staging;
pub mod team;
pub mod yaml;

pub use error::DeclError;
pub use yaml::{Entry, Node, Value};

/// Lowercase sha256 hex of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    af_core::ledger::sha256_hex(bytes)
}

/// sha256 of the canonical JSON bytes of `value` (design §5 canonical form).
pub fn canonical_digest(value: &serde_json::Value) -> String {
    sha256_hex(&af_core::ledger::canonical(value))
}
