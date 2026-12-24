use std::collections::HashSet;
use std::marker::PhantomData;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_desk_db::personal_assist::validate_opaque_id;
use af_desk_db::personal_safety::{
    PersonalViolation, ReleaseEvidence, ResolvedRecoveryEvidence, ResolvedStopEvidence,
    SafetyAccessVerdict, observed_violation,
};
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
    deployment_revision: i64,
    implementation: Object<Implementation>,
    apps: Object<Apps>,
    #[serde(default)]
    resolved_stops: Vec<Object<ResolvedStop>>,
    #[serde(default)]
    resolved_recoveries: Vec<Object<ResolvedRecovery>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResolvedStop {
    deployment_id: String,
    kind: String,
    evidence_sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResolvedRecovery {
    deployment_id: String,
    evidence_sha256: String,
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

fn is_exact_opaque_id(raw: &str) -> bool {
    validate_opaque_id(raw, "invalid_deployment_id").is_ok_and(|id| id == raw)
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

fn proven_release(raw: &str) -> Option<ReleaseEvidence> {
    let Object(manifest): Object<Manifest> = serde_json::from_str(raw).ok()?;
    if manifest.schema != MANIFEST_SCHEMA {
        return None;
    }
    let Object(Release {
        deployment_id,
        deployment_revision,
        implementation: Object(implementation),
        apps: Object(apps),
        resolved_stops,
        resolved_recoveries,
    }) = manifest.release?;
    if !is_exact_opaque_id(&deployment_id) || deployment_revision < 1 {
        return None;
    }
    let commits = [
        &implementation.issue1748,
        &implementation.issue1749,
        &implementation.issue1750,
    ];
    let proofs = [&apps.web, &apps.mac, &apps.android, &apps.ios];
    if !commits.iter().all(|commit| is_digest(commit, 40))
        || !proofs.iter().all(|proof| proof.0.passed())
    {
        return None;
    }
    let mut seen_stops = HashSet::with_capacity(resolved_stops.len());
    let mut parsed_stops = Vec::with_capacity(resolved_stops.len());
    for Object(entry) in resolved_stops {
        if !is_exact_opaque_id(&entry.deployment_id)
            || entry.deployment_id == deployment_id
            || !is_digest(&entry.evidence_sha256, 64)
        {
            return None;
        }
        let kind = PersonalViolation::parse(&entry.kind)?;
        if !seen_stops.insert((entry.deployment_id.clone(), kind)) {
            return None;
        }
        parsed_stops.push(ResolvedStopEvidence {
            deployment_id: entry.deployment_id,
            kind,
            evidence_sha256: entry.evidence_sha256,
        });
    }
    let mut seen_recoveries = HashSet::with_capacity(resolved_recoveries.len());
    let mut parsed_recoveries = Vec::with_capacity(resolved_recoveries.len());
    for Object(entry) in resolved_recoveries {
        if !is_exact_opaque_id(&entry.deployment_id)
            || entry.deployment_id == deployment_id
            || !is_digest(&entry.evidence_sha256, 64)
            || !seen_recoveries.insert(entry.deployment_id.clone())
        {
            return None;
        }
        parsed_recoveries.push(ResolvedRecoveryEvidence {
            deployment_id: entry.deployment_id,
            evidence_sha256: entry.evidence_sha256,
        });
    }
    Some(ReleaseEvidence {
        deployment_id,
        deployment_revision,
        resolved_stops: parsed_stops,
        resolved_recoveries: parsed_recoveries,
    })
}

#[derive(Default)]
struct Latch {
    armed: bool,
    closed: bool,
    shutdown_started: bool,
    cleanup_due: bool,
    unsaved_disable: bool,
    unsaved: Vec<PersonalViolation>,
    reported: Vec<PersonalViolation>,
}

impl Latch {
    fn observe(&mut self, error: &DbError) -> bool {
        let fresh = observed_violation(error).filter(|kind| !self.reported.contains(kind));
        self.reported.extend(fresh);
        self.unsaved.extend(fresh);
        fresh.is_some()
    }

    fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            self.cleanup_due = true;
            self.unsaved_disable = true;
        }
    }
}

pub(crate) struct ReleaseGate {
    evidence: Option<ReleaseEvidence>,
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

pub(crate) struct ShutdownPlan {
    pub(crate) clean_disarm: bool,
    pub(crate) mark_clean_enabled: bool,
    pub(crate) armed: bool,
    pub(crate) persist_disabled: bool,
}

impl ReleaseGate {
    pub(crate) fn from_manifest(raw: &str) -> Self {
        Self {
            evidence: proven_release(raw),
            session: uuid::Uuid::new_v4().to_string(),
            latch: Mutex::default(),
        }
    }

    pub(crate) fn evidence(&self) -> Option<&ReleaseEvidence> {
        self.evidence.as_ref()
    }

    pub(crate) fn session(&self) -> &str {
        &self.session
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
        self.evidence.is_some() && self.open_latch().is_ok()
    }

    pub(crate) fn verify_live(&self, db: &DeskDb) -> Result<SafetyAccessVerdict, DbError> {
        let evidence = self.evidence.as_ref().ok_or_else(unavailable)?;
        let armed = self.open_latch()?.armed;
        let verdict = if armed {
            db.require_armed_personal_safety_with_revision(
                &evidence.deployment_id,
                evidence.deployment_revision,
                &self.session,
            )?;
            SafetyAccessVerdict::Allowed
        } else {
            db.probe_personal_safety_boot(&evidence.deployment_id, evidence.deployment_revision)?
        };
        if verdict == SafetyAccessVerdict::Allowed {
            drop(self.open_latch()?);
        }
        Ok(verdict)
    }

    #[cfg(test)]
    pub(crate) fn check(&self, db: &DeskDb) -> Result<(), DbError> {
        match self.check_live(db)? {
            SafetyAccessVerdict::Allowed => Ok(()),
            SafetyAccessVerdict::Blocked(_) => Err(unavailable()),
        }
    }

    pub(crate) fn check_live(&self, db: &DeskDb) -> Result<SafetyAccessVerdict, DbError> {
        let Some(evidence) = self.evidence.as_ref() else {
            self.trip(None);
            return Err(unavailable());
        };
        let armed = match self.open_latch() {
            Ok(latch) => latch.armed,
            Err(err) => {
                self.trip(None);
                return Err(err);
            }
        };
        if armed {
            if db
                .require_armed_personal_safety_with_revision(
                    &evidence.deployment_id,
                    evidence.deployment_revision,
                    &self.session,
                )
                .is_err()
            {
                self.trip(None);
                return Err(unavailable());
            }
            drop(self.open_latch()?);
            return Ok(SafetyAccessVerdict::Allowed);
        }
        match db.arm_personal_safety_with_revision(
            &evidence.deployment_id,
            evidence.deployment_revision,
            &self.session,
        ) {
            Ok(SafetyAccessVerdict::Allowed) => match self.open_latch() {
                Ok(mut latch) => {
                    latch.armed = true;
                    Ok(SafetyAccessVerdict::Allowed)
                }
                Err(err) => {
                    self.trip(None);
                    Err(err)
                }
            },
            Ok(verdict @ SafetyAccessVerdict::Blocked(_)) => Ok(verdict),
            Err(_) => {
                self.trip(None);
                Err(unavailable())
            }
        }
    }

    pub(crate) fn mark_armed_on_boot(&self) {
        self.latch().armed = true;
    }

    pub(crate) fn mark_unsaved_disable(&self) {
        self.latch().unsaved_disable = true;
    }

    pub(crate) fn clear_unsaved_disable(&self) {
        self.latch().unsaved_disable = false;
    }

    pub(crate) fn has_unsaved_disable(&self) -> bool {
        self.latch().unsaved_disable
    }

    pub(crate) fn mark_cleanup_due(&self) {
        self.latch().cleanup_due = true;
    }

    pub(crate) fn clear_cleanup_due(&self) {
        self.latch().cleanup_due = false;
    }

    pub(crate) fn has_cleanup_due(&self) -> bool {
        self.latch().cleanup_due
    }

    pub(crate) fn trip(&self, violation: Option<PersonalViolation>) {
        let mut latch = self.latch();
        latch.close();
        latch.unsaved_disable = true;
        latch.reported.extend(violation);
        latch.unsaved.extend(violation);
    }

    pub(crate) fn settle(&self, db: &DeskDb) {
        self.save_stops(db);
        let needs_disable = self.latch().unsaved_disable;
        if needs_disable && db.disable_personal_feature_state_only().is_ok() {
            self.latch().unsaved_disable = false;
        }
        let cleanup = std::mem::take(&mut self.latch().cleanup_due);
        if !cleanup {
            return;
        }
        let deployment = self
            .evidence
            .as_ref()
            .map(|e| e.deployment_id.as_str())
            .unwrap_or_default();
        if let Err(error) = db.cleanup_personal_safety_work(deployment, &self.session) {
            let observed = {
                let mut latch = self.latch();
                latch.cleanup_due = true;
                latch.observe(&error)
            };
            if observed {
                self.save_stops(db);
            }
        }
    }

    fn save_stops(&self, db: &DeskDb) {
        let unsaved = std::mem::take(&mut self.latch().unsaved);
        let failed: Vec<_> = unsaved
            .into_iter()
            .filter(|kind| {
                self.evidence.as_ref().is_none_or(|evidence| {
                    db.record_personal_safety_stop(&evidence.deployment_id, *kind)
                        .is_err()
                })
            })
            .collect();
        self.latch().unsaved.extend(failed);
    }

    pub(crate) fn begin_shutdown_with_state(&self, was_enabled: bool) -> ShutdownPlan {
        let (mut latch, intact) = match self.latch.lock() {
            Ok(latch) => (latch, true),
            Err(poisoned) => (poisoned.into_inner(), false),
        };
        let first_shutdown = !latch.shutdown_started;
        let no_violations = latch.reported.is_empty() && latch.unsaved.is_empty();
        let had_safety_close = latch.closed || latch.unsaved_disable;
        let armed = latch.armed;
        let clean_disarm = intact && first_shutdown && armed && no_violations;
        let mark_clean_enabled = intact
            && first_shutdown
            && was_enabled
            && !had_safety_close
            && no_violations
            && !latch.cleanup_due;
        let persist_disabled = had_safety_close || !no_violations;
        latch.shutdown_started = true;
        latch.closed = true;
        ShutdownPlan {
            clean_disarm,
            mark_clean_enabled,
            armed,
            persist_disabled,
        }
    }

    #[cfg(test)]
    pub(crate) fn begin_shutdown(&self) -> bool {
        self.begin_shutdown_with_state(false).clean_disarm
    }

    pub(crate) fn finish_shutdown_with_settings(
        &self,
        db: &DeskDb,
        data_dir: Option<&Path>,
        plan: ShutdownPlan,
    ) {
        let Some(evidence) = self.evidence.as_ref() else {
            return;
        };
        if plan.persist_disabled {
            let disabled_ok = match db.set_personal_feature_disabled(data_dir) {
                Ok(()) => {
                    self.latch().unsaved_disable = false;
                    true
                }
                Err(_) => false,
            };
            if plan.clean_disarm && disabled_ok {
                let disarmed = db.disarm_personal_safety_with_revision(
                    &evidence.deployment_id,
                    evidence.deployment_revision,
                    &self.session,
                );
                let mut latch = self.latch();
                match disarmed {
                    Ok(()) => latch.cleanup_due = false,
                    Err(error) => {
                        latch.cleanup_due = true;
                        latch.observe(&error);
                    }
                }
            }
            self.settle(db);
            return;
        }
        if plan.mark_clean_enabled {
            let marked = db.mark_personal_clean_shutdown(
                &evidence.deployment_id,
                evidence.deployment_revision,
                &self.session,
                plan.armed,
            );
            match marked {
                Ok(()) => {
                    self.latch().cleanup_due = false;
                }
                Err(error) => {
                    {
                        let mut latch = self.latch();
                        latch.cleanup_due = true;
                        latch.observe(&error);
                    }
                    self.settle(db);
                }
            }
            return;
        }
        if plan.clean_disarm {
            let disarmed = db.disarm_personal_safety_with_revision(
                &evidence.deployment_id,
                evidence.deployment_revision,
                &self.session,
            );
            let mut latch = self.latch();
            match disarmed {
                Ok(()) => latch.cleanup_due = false,
                Err(error) => {
                    latch.cleanup_due = true;
                    latch.observe(&error);
                }
            }
        }
        self.settle(db);
    }

    #[cfg(test)]
    pub(crate) fn finish_shutdown(&self, db: &DeskDb, clean: bool) {
        self.finish_shutdown_with_settings(
            db,
            None,
            ShutdownPlan {
                clean_disarm: clean,
                mark_clean_enabled: false,
                armed: clean,
                persist_disabled: false,
            },
        );
    }
}

#[cfg(test)]
pub(crate) mod tests;
