#![forbid(unsafe_code)]

pub mod attribute;
pub mod breaker;
pub mod calibrate;
pub mod conform;
pub mod disposition;
pub mod eligibility;
pub mod eval;
pub mod git_io;
pub mod judge;
pub mod manifest;
pub mod metrics;
pub mod outcomes;
pub mod policy;
pub mod position;
pub mod readiness;
pub mod rounds;
pub mod shadow;
pub mod submission;
pub mod tier;

use sha2::{Digest, Sha256};

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}
