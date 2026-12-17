use crate::routes_batch3::mobile_crypto::verify_p256_der_signature;
use af_review_gate::readiness::{Target, private_directory};
use serde::Deserialize;
use std::{io::Read, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    repo: String,
    branch: String,
    key: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    repo: String,
    pr: u64,
    branch: String,
    base: String,
    issued: i64,
    round: u8,
    receipt: String,
}

pub(super) struct Observation {
    pub repo: String,
    pub pr: u64,
    pub base: Option<(String, String)>,
    pub now: i64,
}

fn read(path: &Path) -> Result<Vec<u8>, &'static str> {
    let meta = path.symlink_metadata().map_err(|_| "missing_proof")?;
    if !meta.is_file() || meta.len() > 16384 {
        return Err("invalid_proof_file");
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(16385).read_to_end(&mut bytes))
        .map_err(|_| "unreadable_proof")?;
    if bytes.len() > 16384 {
        return Err("oversized_proof");
    }
    Ok(bytes)
}

impl Observation {
    pub fn check(&self, dir: &Path, repo: &Path, target: &Target) -> Result<(), &'static str> {
        let dir = private_directory(dir, repo)?;
        let policy = serde_json::from_slice(&read(&dir.join("policy.json"))?)
            .map_err(|_| "invalid_policy")?;
        let path = target.path(&dir);
        let raw = read(&path)?;
        let envelope = serde_json::from_slice(&raw).map_err(|_| "invalid_envelope")?;
        self.validate(&policy, target, &envelope)?;
        if read(&path)? != raw {
            return Err("proof_changed");
        }
        Ok(())
    }

    fn validate(
        &self,
        policy: &Policy,
        target: &Target,
        envelope: &Envelope,
    ) -> Result<(), &'static str> {
        verify_p256_der_signature(
            &policy.key,
            envelope.payload.as_bytes(),
            &envelope.signature,
        )
        .map_err(|_| "invalid_signature")?;
        let proof: Proof =
            serde_json::from_str(&envelope.payload).map_err(|_| "invalid_payload")?;
        let (branch, base) = self.base.as_ref().ok_or("missing_pr_base")?;
        if self.repo.is_empty()
            || self.repo != policy.repo
            || proof.repo != self.repo
            || proof.pr != self.pr
            || branch != &policy.branch
            || proof.branch != *branch
            || base.len() != 40
            || !base.bytes().all(|b| b.is_ascii_hexdigit())
            || proof.base != *base
        {
            return Err("wrong_pr_base");
        }
        if !(0..=86400).contains(&self.now.saturating_sub(proof.issued))
            || !(1..=af_review_gate::rounds::MAX_REVIEW_ROUNDS).contains(&proof.round)
            || !target.accepts(proof.receipt.as_bytes())
        {
            return Err("expired_or_invalid_proof");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_receipt_requires_matching_run_base_pr_and_time() {
        let policy=Policy{repo:"org/repo".into(),branch:"main".into(),key:"MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAETiR6BC/aAHzPTQ+uftUUimkOplrphE7XLYy47sadQpxT/Kl5HtZVdhtYiqI59Vpi6j20YJxaxepKluvSs35pfg==".into()};
        let mut envelope=Envelope{payload:r##"{"repo":"org/repo","pr":32,"branch":"main","base":"ffffffffffffffffffffffffffffffffffffffff","issued":1234,"round":1,"receipt":"{\"schema\":\"af-local-readiness/1\",\"target\":{\"project\":\"p\",\"run\":\"r\",\"head\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"},\"regressions\":1,\"reviews\":{\"head\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"manifest\":\"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\",\"submissions\":[\"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc\",\"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd\"]},\"report\":\"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee\",\"checksum\":\"f5eac05865bcc76ae6bff2e61e0b9232a1cbb79027245150e0977400f3a34c44\"}"}"##.into(),signature:"MEYCIQCJJqiG/Vg4/3djl+vnpQqtNyGq5i3LI8enNWkgg+pEtwIhAPWLTCj3NmnT4CAfkpyzhsMaPpDyib4WIZLYdr7fN2jh".into()};
        let head = "a".repeat(40);
        let target = Target::new("p", "r", &head).unwrap();
        let mut obs = Observation {
            repo: policy.repo.clone(),
            pr: 32,
            base: Some(("main".into(), "f".repeat(40))),
            now: 1235,
        };
        obs.validate(&policy, &target, &envelope).unwrap();
        assert!(
            obs.validate(
                &policy,
                &Target::new("p", "other", &head).unwrap(),
                &envelope
            )
            .is_err()
        );
        obs.now = 90000;
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        obs.now = 1235;
        obs.pr = 33;
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        obs.pr = 32;
        obs.base = Some(("main".into(), "b".repeat(40)));
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        obs.base = None;
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        envelope.payload.push(' ');
        assert_eq!(
            obs.validate(&policy, &target, &envelope),
            Err("invalid_signature")
        );
    }
}
