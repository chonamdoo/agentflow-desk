//! Evidence producers' pure parts (design §9, §20.2 PR 10).
//!
//! Everything here is a function of its arguments: the controller (`af-cli`
//! `verify`) runs git, the sandbox and the gates, and hands the observed
//! bytes to these functions. Nothing reads the clock, the environment or
//! the filesystem.
//!
//! - [`changed`]: `evidence.tree.changed_paths` from `diff-tree -z` output
//!   (raw byte order, dedup, digest, prefix truncation, §9 escape form).
//! - [`gate`]: one gate's outcome from its supervised run, and the stack
//!   result from the gates (`green|fail|error|unavailable`).
//! - [`junit`]: the JUnit XML receipt a gate may write.
//! - [`relativize`]: checkout-relative gate output (#14·#131).
//! - [`env`]: the verify environment (allowlist ∩ non-secret, scratch HOME).
//! - [`spec`]: `evidence.spec` for `test` and `symbol` verifiers.
//! - [`test_first`]: the RED/GREEN binding of `evidence.test_first`.
//! - [`contract`]: the refactor contract of `evidence.contract`.
//! - [`lint`]: the kit-provided lint gates over the added lines of the run diff.
//! - [`glob`] and [`write_scope`]: `write_scope_violation{paths[]}`.
//! - [`judge`][]: `verification_target_changed{paths[]}`.

#![forbid(unsafe_code)]

pub mod changed;
pub mod contract;
pub mod env;
pub mod gate;
pub mod glob;
pub mod judge;
pub mod junit;
pub mod lint;
pub mod relativize;
pub mod spec;
pub mod test_first;
pub mod write_scope;
