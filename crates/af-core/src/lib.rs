//! Pure controller core (design §4.3 INV-1, packaging r1 §6.2).
//!
//! `next()` reads only ledger bytes and policy. This crate is `no_std` with
//! `alloc`: the filesystem, environment, clock, process, network and stream
//! APIs do not exist here, so IO cannot be added without removing the
//! `no_std` attribute, which the guard `test_af_core_has_no_io_access`
//! rejects. Dependencies are limited to pure crates without default
//! features.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
