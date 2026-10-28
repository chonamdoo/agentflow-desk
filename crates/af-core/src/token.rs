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

#[cfg(test)]
mod tests {
    use super::*;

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
