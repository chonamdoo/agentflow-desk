use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_ID_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfRunReceipt {
    pub step_id: String,
    pub af_run_id: String,
    pub repo_id: String,
    pub head_commit_sha: String,
    pub run_done_event_sha256: String,
    pub tamper_verdict_sha256: String,
    pub scope_exec_output_sha256: String,
    pub composite_artifact_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiptFieldError(pub &'static str);

pub fn sha256_hex_utf8(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_identifier(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && trimmed == value && value.chars().count() <= MAX_ID_LEN
}

impl AfRunReceipt {
    pub fn build(
        step_id: &str,
        af_run_id: &str,
        repo_id: &str,
        head_commit_sha: &str,
        run_done_event_sha256: &str,
        tamper_verdict_sha256: &str,
        summary_verify_json: &str,
    ) -> Result<Self, ReceiptFieldError> {
        let scope_exec_output_sha256 = sha256_hex_utf8(summary_verify_json);
        let composite_artifact_sha256 = sha256_hex_utf8(
            &json!([
                af_run_id,
                head_commit_sha,
                run_done_event_sha256,
                scope_exec_output_sha256
            ])
            .to_string(),
        );
        let receipt = Self {
            step_id: step_id.to_string(),
            af_run_id: af_run_id.to_string(),
            repo_id: repo_id.to_string(),
            head_commit_sha: head_commit_sha.to_string(),
            run_done_event_sha256: run_done_event_sha256.to_string(),
            tamper_verdict_sha256: tamper_verdict_sha256.to_string(),
            scope_exec_output_sha256,
            composite_artifact_sha256,
        };
        receipt.validate()?;
        Ok(receipt)
    }

    fn validate(&self) -> Result<(), ReceiptFieldError> {
        for (name, value) in [
            ("stepId", &self.step_id),
            ("afRunId", &self.af_run_id),
            ("repoId", &self.repo_id),
        ] {
            if !valid_identifier(value) {
                return Err(ReceiptFieldError(name));
            }
        }
        if !is_lower_hex(&self.head_commit_sha, 40) {
            return Err(ReceiptFieldError("headCommitSha"));
        }
        for (name, value) in [
            ("runDoneEventSha256", &self.run_done_event_sha256),
            ("tamperVerdictSha256", &self.tamper_verdict_sha256),
            ("scopeExecOutputSha256", &self.scope_exec_output_sha256),
            ("compositeArtifactSha256", &self.composite_artifact_sha256),
        ] {
            if !is_lower_hex(value, 64) {
                return Err(ReceiptFieldError(name));
            }
        }
        Ok(())
    }

    pub fn artifact_sha256(&self) -> String {
        sha256_hex_utf8(
            &json!([
                self.step_id,
                self.af_run_id,
                self.repo_id,
                self.head_commit_sha,
                self.run_done_event_sha256,
                self.tamper_verdict_sha256,
                self.scope_exec_output_sha256,
                self.composite_artifact_sha256
            ])
            .to_string(),
        )
    }

    pub fn to_seal(&self) -> af_desk_db::AfRunSeal {
        af_desk_db::AfRunSeal {
            step_id: self.step_id.clone(),
            af_run_id: self.af_run_id.clone(),
            repo_id: self.repo_id.clone(),
            head_commit_sha: self.head_commit_sha.clone(),
            run_done_event_sha256: self.run_done_event_sha256.clone(),
            tamper_verdict_sha256: self.tamper_verdict_sha256.clone(),
            scope_exec_output_sha256: self.scope_exec_output_sha256.clone(),
            composite_artifact_sha256: self.composite_artifact_sha256.clone(),
            artifact_sha256: self.artifact_sha256(),
        }
    }

    pub fn to_json(&self, delegation_id: &str) -> Value {
        json!({
            "type": "af_run",
            "delegationId": delegation_id,
            "stepId": self.step_id,
            "afRunId": self.af_run_id,
            "repoId": self.repo_id,
            "headCommitSha": self.head_commit_sha,
            "runDoneEventSha256": self.run_done_event_sha256,
            "tamperVerdictSha256": self.tamper_verdict_sha256,
            "scopeExecOutputSha256": self.scope_exec_output_sha256,
            "compositeArtifactSha256": self.composite_artifact_sha256,
        })
    }
}
