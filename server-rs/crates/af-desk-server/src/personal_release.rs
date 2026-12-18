use std::marker::PhantomData;
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_desk_db::personal_assist::validate_opaque_id;
use af_desk_db::personal_safety::PersonalViolation;
use af_desk_db::{DbError, DeskDb};
use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

const EMBEDDED_MANIFEST: &str = include_str!("personal_release/manifest.json");
const MANIFEST_SCHEMA: u32 = 1;
const CONTRACT_REVISION: u32 = 1;

struct Object<T>(T);

struct ObjectOnly<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectOnly<T> {
    type Value = Object<T>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map)).map(Object)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ObjectOnly(PhantomData))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    schema: u32,
    release: Option<Object<Release>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Release {
    deployment_id: String,
    implementation: Object<Implementation>,
    apps: Object<Apps>,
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
    web: Object<AppProof>,
    mac: Object<AppProof>,
    android: Object<AppProof>,
    ios: Object<AppProof>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AppProof {
    version: String,
    commit: String,
    contract_revision: u32,
    result: String,
    evidence_sha256: String,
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
        self.result == "passed"
            && self.contract_revision == CONTRACT_REVISION
            && (1..=64).contains(&self.version.len())
            && self.version.bytes().all(|byte| byte.is_ascii_graphic())
            && is_digest(&self.commit, 40)
            && is_digest(&self.evidence_sha256, 64)
    }
}

fn proven_deployment(raw: &str) -> Option<String> {
    let Object(manifest): Object<Manifest> = serde_json::from_str(raw).ok()?;
    if manifest.schema != MANIFEST_SCHEMA {
        return None;
    }
    let Object(Release {
        deployment_id,
        implementation: Object(implementation),
        apps: Object(apps),
    }) = manifest.release?;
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
        && proofs.iter().all(|proof| proof.0.passed()))
    .then_some(deployment_id)
}

#[derive(Default)]
struct Latch {
    armed: bool,
    closed: bool,
    cleanup_due: bool,
    unsaved: Vec<PersonalViolation>,
}

impl Latch {
    fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            self.cleanup_due = true;
        }
    }
}

pub(crate) struct ReleaseGate {
    deployment: Option<String>,
    session: String,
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
            session: uuid::Uuid::new_v4().to_string(),
            latch: Mutex::default(),
        }
    }

    fn latch(&self) -> MutexGuard<'_, Latch> {
        self.latch.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open_latch(&self) -> Result<MutexGuard<'_, Latch>, DbError> {
        self.latch
            .lock()
            .ok()
            .filter(|latch| !latch.closed)
            .ok_or_else(unavailable)
    }

    pub(crate) fn is_open(&self) -> bool {
        self.deployment.is_some() && self.open_latch().is_ok()
    }

    pub(crate) fn check(&self, db: &DeskDb) -> Result<(), DbError> {
        let verdict = self.verify(db);
        if verdict.is_err() {
            self.trip(None);
        }
        verdict
    }

    fn verify(&self, db: &DeskDb) -> Result<(), DbError> {
        let deployment = self.deployment.as_deref().ok_or_else(unavailable)?;
        let armed = self.open_latch()?.armed;
        let marker = if armed {
            db.require_armed_personal_safety(deployment, &self.session)
        } else {
            db.arm_personal_safety(deployment, &self.session)
        };
        marker.map_err(|_| unavailable())?;
        self.open_latch()?.armed = true;
        Ok(())
    }

    pub(crate) fn trip(&self, violation: Option<PersonalViolation>) {
        let mut latch = self.latch();
        latch.close();
        latch.unsaved.extend(violation);
    }

    pub(crate) fn settle(&self, db: &DeskDb) {
        let (unsaved, cleanup) = {
            let mut latch = self.latch();
            (
                std::mem::take(&mut latch.unsaved),
                std::mem::take(&mut latch.cleanup_due),
            )
        };
        let failed: Vec<_> = unsaved
            .into_iter()
            .filter(|kind| {
                self.deployment.as_deref().is_none_or(|deployment| {
                    db.record_personal_safety_stop(deployment, *kind).is_err()
                })
            })
            .collect();
        let cleanup_failed = cleanup && db.disable_personal_assist_work().is_err();
        let mut latch = self.latch();
        latch.unsaved.extend(failed);
        latch.cleanup_due |= cleanup_failed;
    }

    pub(crate) fn begin_shutdown(&self) -> bool {
        let clean = self.open_latch().is_ok_and(|latch| latch.armed);
        self.trip(None);
        clean
    }

    pub(crate) fn finish_shutdown(&self, db: &DeskDb, clean: bool) {
        let Some(deployment) = self.deployment.as_deref() else {
            return;
        };
        if clean && db.disarm_personal_safety(deployment, &self.session).is_ok() {
            self.latch().cleanup_due = false;
        } else {
            self.settle(db);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
