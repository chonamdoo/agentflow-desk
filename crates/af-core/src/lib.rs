//! Pure controller core (design §4.3 INV-1, packaging r1 §6.2).
//!
//! `next()` reads only ledger bytes and policy. This crate performs no IO:
//! its clippy configuration (`crates/af-core/clippy.toml`) disallows the
//! filesystem, environment, clock, process, network and standard stream
//! entry points, and its dependency set is limited to pure crates.
#![forbid(unsafe_code)]
