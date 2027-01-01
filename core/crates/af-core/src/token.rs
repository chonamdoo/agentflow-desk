//! Attempt tokens (design §4.2 reserve-then-spawn, fencing):
//! `token = HMAC-SHA256(run_secret, (task, attempt, nonce))`. A submission
//! from an earlier attempt carries a token bound to that attempt's
//! `(attempt, nonce)` and is rejected once a new attempt is reserved.

use alloc::string::String;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::json;
use sha2::Sha256;

use crate::ledger::canonical;

type HmacSha256 = Hmac<Sha256>;

fn mac(run_secret: &[u8], task: &str, attempt: u64, nonce: &str) -> HmacSha256 {
    let mut mac = HmacSha256::new_from_slice(run_secret).expect("HMAC accepts any key length");
    mac.update(&canonical(&json!([task, attempt, nonce])));
    mac
}

/// The token of attempt `(task, attempt, nonce)`, lowercase hex.
pub fn attempt_token(run_secret: &[u8], task: &str, attempt: u64, nonce: &str) -> String {
    hex::encode(
        mac(run_secret, task, attempt, nonce)
            .finalize()
            .into_bytes(),
    )
}

/// Whether `presented` is the token of the current attempt (constant time).
pub fn token_matches(
    run_secret: &[u8],
    task: &str,
    attempt: u64,
    nonce: &str,
    presented: &str,
) -> bool {
    let Ok(bytes) = hex::decode(presented) else {
        return false;
    };
    mac(run_secret, task, attempt, nonce)
        .verify_slice(&bytes)
        .is_ok()
}

fn approval_mac(run_secret: &[u8], run: &str, report_digest: &str) -> HmacSha256 {
    let mut mac = HmacSha256::new_from_slice(run_secret).expect("HMAC accepts any key length");
    mac.update(&canonical(&json!(["leader_drift_ack", run, report_digest])));
    mac
}

/// The approval token of a leader status-axis report (design §5: bound to
/// `(run, report_digest)` — one token per report, whichever `continue`
/// computed it).
pub fn approval_token(run_secret: &[u8], run: &str, report_digest: &str) -> String {
    hex::encode(
        approval_mac(run_secret, run, report_digest)
            .finalize()
            .into_bytes(),
    )
}

/// Whether `presented` approves exactly that report (constant time).
pub fn approval_matches(
    run_secret: &[u8],
    run: &str,
    report_digest: &str,
    presented: &str,
) -> bool {
    let Ok(bytes) = hex::decode(presented) else {
        return false;
    };
    approval_mac(run_secret, run, report_digest)
        .verify_slice(&bytes)
        .is_ok()
}

fn revision_mac(run_secret: &[u8], run: &str, count: u64, delta_digest: &str) -> HmacSha256 {
    let mut mac = HmacSha256::new_from_slice(run_secret).expect("HMAC accepts any key length");
    mac.update(&canonical(&json!([
        "revision_cap_ack",
        run,
        count,
        delta_digest
    ])));
    mac
}

/// The approval token of a `revision_cap` (design §10.2: bound to `(run,
/// revision count, latest delta digest)` — a later cap needs a new token).
pub fn revision_cap_token(run_secret: &[u8], run: &str, count: u64, delta_digest: &str) -> String {
    hex::encode(
        revision_mac(run_secret, run, count, delta_digest)
            .finalize()
            .into_bytes(),
    )
}

/// Whether `presented` approves exactly that cap (constant time).
pub fn revision_cap_matches(
    run_secret: &[u8],
    run: &str,
    count: u64,
    delta_digest: &str,
    presented: &str,
) -> bool {
    let Ok(bytes) = hex::decode(presented) else {
        return false;
    };
    revision_mac(run_secret, run, count, delta_digest)
        .verify_slice(&bytes)
        .is_ok()
}

fn display_mac(run_secret: &[u8], run: &str, node: &str, display_digest: &str) -> HmacSha256 {
    let mut mac = HmacSha256::new_from_slice(run_secret).expect("HMAC accepts any key length");
    mac.update(&canonical(&json!([
        "approval_display",
        run,
        node,
        display_digest
    ])));
    mac
}

/// The token of an `approval` node's display (proposal figure-out-graph
/// §3.4, composition-graph §3.4): bound to the run, the node and the digest
/// of the artifact shown — a token issued for other bytes approves nothing.
/// The invocation is not in the token; the approval record names it and
/// only counts inside that invocation's window.
pub fn display_token(run_secret: &[u8], run: &str, node: &str, display_digest: &str) -> String {
    hex::encode(
        display_mac(run_secret, run, node, display_digest)
            .finalize()
            .into_bytes(),
    )
}

/// Whether `presented` is the token of exactly that display (constant time).
pub fn display_matches(
    run_secret: &[u8],
    run: &str,
    node: &str,
    display_digest: &str,
    presented: &str,
) -> bool {
    let Ok(bytes) = hex::decode(presented) else {
        return false;
    };
    display_mac(run_secret, run, node, display_digest)
        .verify_slice(&bytes)
        .is_ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_display_token_names_one_report_of_one_node_of_one_run() {
        let secret = b"run-secret";
        let token = display_token(secret, "r1", "decide", "d1");
        assert!(display_matches(secret, "r1", "decide", "d1", &token));
        assert!(!display_matches(secret, "r1", "decide", "d2", &token));
        assert!(!display_matches(secret, "r1", "other", "d1", &token));
        assert!(!display_matches(secret, "r2", "decide", "d1", &token));
        assert!(!display_matches(b"other", "r1", "decide", "d1", &token));
        assert!(!approval_matches(secret, "r1", "d1", &token));
    }

    #[test]
    fn an_approval_token_names_one_report_of_one_run() {
        let secret = b"run-secret";
        let token = approval_token(secret, "r1", "d1");
        assert!(approval_matches(secret, "r1", "d1", &token));
        assert!(!approval_matches(secret, "r1", "d2", &token));
        assert!(!approval_matches(secret, "r2", "d1", &token));
        assert!(!approval_matches(b"other", "r1", "d1", &token));
        assert_ne!(token, attempt_token(secret, "r1", 0, "d1"));
    }

    use super::*;

    #[test]
    fn a_revision_cap_token_names_one_count_of_one_run() {
        let secret = b"run-secret";
        let token = revision_cap_token(secret, "r1", 3, "d1");
        assert!(revision_cap_matches(secret, "r1", 3, "d1", &token));
        assert!(!revision_cap_matches(secret, "r1", 4, "d1", &token));
        assert!(!revision_cap_matches(secret, "r1", 3, "d2", &token));
        assert!(!revision_cap_matches(secret, "r2", 3, "d1", &token));
        assert!(!approval_matches(secret, "r1", "d1", &token));
    }

    #[test]
    fn stale_attempt_token_is_rejected() {
        let secret = b"run-secret";
        let old = attempt_token(secret, "t1", 1, "n1");
        assert!(token_matches(secret, "t1", 1, "n1", &old));
        // attempt 2 (retry) and a provider retry of attempt 1 (new nonce)
        assert!(!token_matches(secret, "t1", 2, "n2", &old));
        assert!(!token_matches(secret, "t1", 1, "n1b", &old));
        assert!(!token_matches(secret, "t2", 1, "n1", &old));
        assert!(!token_matches(b"other", "t1", 1, "n1", &old));
        assert!(!token_matches(secret, "t1", 1, "n1", "zz"));
    }
}
