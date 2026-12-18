use std::sync::Mutex;

use af_desk_db::personal_assist::validate_opaque_id;
use af_desk_db::personal_safety::PersonalViolation;
use af_desk_db::{DbError, DeskDb};
use serde::Deserialize;

const EMBEDDED_MANIFEST: &str = include_str!("personal_release/manifest.json");
const MANIFEST_SCHEMA: u32 = 1;
const CONTRACT_REVISION: u32 = 1;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    schema: u32,
    release: Option<Release>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Release {
    deployment_id: String,
    implementation: Implementation,
    apps: Apps,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Implementation {
    issue1748: String,
    issue1749: String,
    issue1750: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Apps {
    web: AppProof,
    mac: AppProof,
    android: AppProof,
    ios: AppProof,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AppProof {
    version: String,
    commit: String,
    contract_revision: u32,
    result: ProofResult,
    evidence_sha256: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum ProofResult {
    Passed,
    Failed,
}

fn is_digest(raw: &str, len: usize) -> bool {
    raw.len() == len
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && raw.bytes().any(|byte| byte != b'0')
}

impl AppProof {
    fn passed(&self) -> bool {
        self.result == ProofResult::Passed
            && self.contract_revision == CONTRACT_REVISION
            && (1..=64).contains(&self.version.len())
            && self.version.bytes().all(|byte| byte.is_ascii_graphic())
            && is_digest(&self.commit, 40)
            && is_digest(&self.evidence_sha256, 64)
    }
}

fn proven_deployment(raw: &str) -> Option<String> {
    let manifest: Manifest = serde_json::from_str(raw).ok()?;
    if manifest.schema != MANIFEST_SCHEMA {
        return None;
    }
    let Release {
        deployment_id,
        implementation,
        apps,
    } = manifest.release?;
    let valid_id = validate_opaque_id(&deployment_id, "invalid_deployment_id")
        .is_ok_and(|id| id == deployment_id);
    let commits = [
        &implementation.issue1748,
        &implementation.issue1749,
        &implementation.issue1750,
    ];
    let proofs = [&apps.web, &apps.mac, &apps.android, &apps.ios];
    (valid_id
        && commits.iter().all(|commit| is_digest(commit, 40))
        && proofs.iter().all(|proof| proof.passed()))
    .then_some(deployment_id)
}

#[derive(Default)]
struct Latch {
    closed: bool,
    cleanup_due: bool,
    unsaved: Vec<PersonalViolation>,
}

pub(crate) struct ReleaseGate {
    deployment: Option<String>,
    latch: Mutex<Latch>,
}

impl Default for ReleaseGate {
    fn default() -> Self {
        Self::from_manifest(EMBEDDED_MANIFEST)
    }
}

pub(crate) fn unavailable() -> DbError {
    DbError::Conflict {
        code: "capability_unavailable",
        message: "Personal assist unavailable".into(),
    }
}

impl ReleaseGate {
    pub(crate) fn from_manifest(raw: &str) -> Self {
        Self {
            deployment: proven_deployment(raw),
            latch: Mutex::default(),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.deployment.is_some() && self.latch.lock().is_ok_and(|latch| !latch.closed)
    }

    pub(crate) fn check(&self, db: &DeskDb) -> Result<(), DbError> {
        if self.is_open()
            && db
                .personal_safety_stops()
                .is_ok_and(|stops| stops.is_empty())
        {
            return Ok(());
        }
        Err(self.close(db, None))
    }

    pub(crate) fn close(&self, db: &DeskDb, violation: Option<PersonalViolation>) -> DbError {
        let Ok(mut latch) = self.latch.lock() else {
            return DbError::Poisoned;
        };
        if !latch.closed {
            latch.closed = true;
            latch.cleanup_due = true;
        }
        latch.unsaved.extend(violation);
        if let Some(deployment) = &self.deployment {
            latch
                .unsaved
                .retain(|kind| db.record_personal_safety_stop(deployment, *kind).is_err());
        }
        if latch.cleanup_due {
            latch.cleanup_due = db.disable_personal_assist_work().is_err();
        }
        unavailable()
    }
}

#[cfg(test)]
pub(crate) mod tests;
