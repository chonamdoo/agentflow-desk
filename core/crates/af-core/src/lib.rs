//! Pure controller core (design §4.3 INV-1, packaging r1 §6.2).
//!
//! `next()` reads only ledger bytes (the policy is the ledger's pins). This crate is `no_std` with
//! `alloc`: the filesystem, environment, clock, process, network and stream
//! APIs do not exist here, so IO cannot be added without removing the
//! `no_std` attribute, which the guard `test_af_core_has_no_io_access`
//! rejects. Dependencies are limited to pure crates without default
//! features.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod budget;
pub mod decision;
pub mod decisions;
pub mod detect;
pub mod graph;
pub mod ledger;
pub mod lint;
pub mod next;
pub mod paths;
pub mod policy;
#[cfg(test)]
mod probe_bundle_guards;
pub mod record;
pub mod recovery;
pub mod render;
pub mod replay;
pub mod secret;
pub mod sort;
pub mod specdelta;
pub mod stacks;
pub mod taxonomy;
pub mod token;

pub use decision::{Blocked, Decision, WaitOn};
pub use ledger::{GENESIS, Ledger, Read, ReadError, read, seal_next};
pub use next::{column, decide_read, needs_blocked_record, next};
pub use policy::Policy;
pub use replay::{Report, Verdict, decisions_digest, replay};
