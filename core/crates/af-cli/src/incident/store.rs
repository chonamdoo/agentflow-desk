use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_install::fsutil;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::model::{
    ContractId, DraftStatus, EvidenceSource, IncidentDraft, IncidentInput, IntakeDisposition,
    NonDefectRecord, NormalizedReasonCode, ObservationPointId, OccurrenceRecord, OwnerRepo,
    Visibility, classify_intake, compute_fingerprint, is_sensitive_input, recompute_draft_stats,
    render_allowlisted_body, sanitize_alias, sanitize_issue_ref, sanitize_run_alias,
    sanitize_sha256, sanitize_timestamp, sanitize_version_token,
};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DraftStoreFile {
    pub schema: u32,
    pub next_id: u64,
    pub drafts: Vec<IncidentDraft>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NonDefectStoreFile {
    pub schema: u32,
    pub records: Vec<NonDefectRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IntakeResult {
    pub outcome: String,
    pub draft_id: Option<String>,
    pub fingerprint: Option<String>,
    pub owner_repo: Option<OwnerRepo>,
    pub status: Option<DraftStatus>,
    pub visibility: Option<Visibility>,
    pub deduplicated_retransmission: bool,
    pub unique_occurrence_count: Option<u64>,
    pub network_requests: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestSummary {
    pub scanned_events: u64,
    pub drafted: u64,
    pub deduplicated: u64,
    pub unobserved: u64,
    pub env_only: u64,
    pub skipped_normal: u64,
    pub network_requests: u64,
}

pub struct IncidentStore {
    root: PathBuf,
}

impl IncidentStore {
    pub fn from_state_root(state_root: &Path) -> Self {
        Self {
            root: state_root.join("incidents"),
        }
    }

    pub fn from_process() -> Result<Self, (String, u8)> {
        let state =
            af_install::state_root::state_root(&af_install::state_root::Env::from_process())
                .map_err(|e| (format!("incident store state_root: {e}"), 1))?;
        Ok(Self::from_state_root(&state))
    }

    fn shareable_path(&self) -> PathBuf {
        self.root.join("drafts.json")
    }

    fn private_dir(&self) -> PathBuf {
        self.root.join("private")
    }

    fn private_path(&self) -> PathBuf {
        self.private_dir().join("drafts.json")
    }

    fn unobserved_path(&self) -> PathBuf {
        self.root.join("unobserved.json")
    }

    fn env_only_path(&self) -> PathBuf {
        self.root.join("env_only.json")
    }

    fn lock_path(&self) -> PathBuf {
        self.root.join(".lock")
    }

    fn ensure_dirs(&self) -> Result<(), (String, u8)> {
        ensure_dir_mode(&self.root, 0o700)?;
        ensure_dir_mode(&self.private_dir(), 0o700)?;
        Ok(())
    }

    fn with_lock<T>(&self, f: impl FnOnce() -> Result<T, (String, u8)>) -> Result<T, (String, u8)> {
        self.ensure_dirs()?;
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let lock = crate::control::TimedLock::acquire_until(
            &self.lock_path(),
            "incident-store",
            deadline,
            crate::control::HolderKillPolicy::AfterOwnerAge,
        )
        .map_err(|e| match e {
            crate::control::LockError::Busy(m) => (format!("busy: {m}"), 3),
            crate::control::LockError::Io(ioe) => (format!("incident lock: {ioe}"), 1),
        })?;
        let out = f();
        drop(lock);
        out
    }

    fn read_drafts(&self, visibility: Visibility) -> Result<DraftStoreFile, (String, u8)> {
        let path = match visibility {
            Visibility::Shareable => self.shareable_path(),
            Visibility::Private => self.private_path(),
        };
        read_json_or_default(&path, || DraftStoreFile {
            schema: 1,
            next_id: 1,
            drafts: Vec::new(),
        })
    }

    fn write_drafts(
        &self,
        visibility: Visibility,
        file: &DraftStoreFile,
    ) -> Result<(), (String, u8)> {
        let path = match visibility {
            Visibility::Shareable => self.shareable_path(),
            Visibility::Private => self.private_path(),
        };
        write_json_atomic(&path, file)
    }

    fn read_non_defect(&self, path: &Path) -> Result<NonDefectStoreFile, (String, u8)> {
        read_json_or_default(path, || NonDefectStoreFile {
            schema: 1,
            records: Vec::new(),
        })
    }

    pub fn submit(&self, input: &IncidentInput) -> Result<IntakeResult, (String, u8)> {
        self.with_lock(|| self.submit_locked(input))
    }

    fn submit_locked(&self, input: &IncidentInput) -> Result<IntakeResult, (String, u8)> {
        let occ_id = sanitize_occurrence_id(&input.occurrence_id);
        let version = sanitize_version_token(&input.version);
        let kit_version = input.kit_version.as_deref().map(sanitize_version_token);
        let binary_sha256 = sanitize_sha256(input.binary_sha256.as_deref());
        let observed_at = sanitize_timestamp(&input.observed_at);
        let run_alias = sanitize_run_alias(input.run_alias.as_deref());

        match classify_intake(input) {
            IntakeDisposition::RejectedWorkerEvidence => Err((
                "worker_evidence_only: worker-authored evidence alone cannot confirm a product defect".into(),
                2,
            )),
            IntakeDisposition::Unobserved => {
                let mut file = self.read_non_defect(&self.unobserved_path())?;
                let dup = file.records.iter().any(|r| r.occurrence_id == occ_id);
                if !dup {
                    file.records.push(NonDefectRecord {
                        schema: 1,
                        occurrence_id: occ_id,
                        bucket: "unobserved".into(),
                        reason_code: input.reason_code,
                        source: input.source,
                        observed_repo: input.first_observed_repo,
                        version,
                        observed_at,
                        run_alias,
                    });
                    write_json_atomic(&self.unobserved_path(), &file)?;
                }
                Ok(IntakeResult {
                    outcome: "unobserved_recorded".into(),
                    draft_id: None,
                    fingerprint: None,
                    owner_repo: None,
                    status: None,
                    visibility: None,
                    deduplicated_retransmission: dup,
                    unique_occurrence_count: None,
                    network_requests: 0,
                })
            }
            IntakeDisposition::EnvOnly => {
                let mut file = self.read_non_defect(&self.env_only_path())?;
                let dup = file.records.iter().any(|r| r.occurrence_id == occ_id);
                if !dup {
                    file.records.push(NonDefectRecord {
                        schema: 1,
                        occurrence_id: occ_id,
                        bucket: "env_only".into(),
                        reason_code: input.reason_code,
                        source: input.source,
                        observed_repo: input.first_observed_repo,
                        version,
                        observed_at,
                        run_alias,
                    });
                    write_json_atomic(&self.env_only_path(), &file)?;
                }
                Ok(IntakeResult {
                    outcome: "env_only_recorded".into(),
                    draft_id: None,
                    fingerprint: None,
                    owner_repo: None,
                    status: None,
                    visibility: None,
                    deduplicated_retransmission: dup,
                    unique_occurrence_count: None,
                    network_requests: 0,
                })
            }
            IntakeDisposition::ProductDraft { owner_repo, status } => {
                let visibility = if is_sensitive_input(input) {
                    Visibility::Private
                } else {
                    Visibility::Shareable
                };
                let fp = compute_fingerprint(
                    input.contract_id,
                    input.observation_point_id,
                    input.reason_code,
                );
                let mut store = self.read_drafts(visibility)?;
                let occ = OccurrenceRecord {
                    occurrence_id: occ_id.clone(),
                    source: input.source,
                    observed_repo: input.first_observed_repo,
                    version,
                    kit_version,
                    binary_sha256,
                    observed_at,
                    run_alias,
                    approved: false,
                };

                let clean_aliases: Vec<String> = input
                    .legacy_aliases
                    .iter()
                    .filter_map(|a| sanitize_alias(a))
                    .collect();

                let existing_idx = fp.as_ref().and_then(|target_fp| {
                    store.drafts.iter().position(|d| {
                        d.fingerprint.as_deref() == Some(target_fp.as_str())
                            || d.aliases.contains(target_fp)
                            || clean_aliases.iter().any(|a| {
                                d.fingerprint.as_deref() == Some(a.as_str())
                                    || d.aliases.contains(a)
                            })
                    })
                });

                if let Some(idx) = existing_idx {
                    let draft = &mut store.drafts[idx];
                    for alias in &clean_aliases {
                        if draft.fingerprint.as_deref() != Some(alias.as_str()) {
                            draft.aliases.insert(alias.clone());
                        }
                    }
                    if let Some(new_fp) = &fp
                        && draft.fingerprint.as_deref() != Some(new_fp.as_str())
                    {
                        if let Some(old) = draft.fingerprint.replace(new_fp.clone()) {
                            draft.aliases.insert(old);
                        }
                        draft.aliases.remove(new_fp);
                    }
                    let dup = draft
                        .occurrences
                        .iter()
                        .any(|existing| existing.occurrence_id == occ_id);
                    if !dup {
                        draft.occurrences.push(occ);
                    }
                    upgrade_ownership(draft, owner_repo, status, input);
                    recompute_draft_stats(draft);
                    let res = IntakeResult {
                        outcome: if dup {
                            "deduplicated".into()
                        } else {
                            "draft_updated".into()
                        },
                        draft_id: Some(draft.draft_id.clone()),
                        fingerprint: draft.fingerprint.clone(),
                        owner_repo: Some(draft.owner_repo),
                        status: Some(draft.status),
                        visibility: Some(draft.visibility),
                        deduplicated_retransmission: dup,
                        unique_occurrence_count: Some(draft.unique_occurrence_count),
                        network_requests: 0,
                    };
                    self.write_drafts(visibility, &store)?;
                    return Ok(res);
                }

                let prefix = match visibility {
                    Visibility::Shareable => "inc",
                    Visibility::Private => "priv",
                };
                let draft_id = format!("{prefix}-{:06}", store.next_id);
                store.next_id += 1;
                let mut aliases = BTreeSet::new();
                for alias in &clean_aliases {
                    if fp.as_deref() != Some(alias.as_str()) {
                        aliases.insert(alias.clone());
                    }
                }
                let mut draft = IncidentDraft {
                    schema: 1,
                    draft_id: draft_id.clone(),
                    fingerprint: fp.clone(),
                    aliases,
                    contract_id: input.contract_id,
                    observation_point_id: input.observation_point_id,
                    reason_code: input.reason_code,
                    owner_repo,
                    status,
                    visibility,
                    unique_occurrence_count: 0,
                    versions: BTreeMap::new(),
                    occurrences: vec![occ],
                    sources: BTreeSet::new(),
                    linked_issue: None,
                    body: String::new(),
                };
                recompute_draft_stats(&mut draft);
                let count = draft.unique_occurrence_count;
                store.drafts.push(draft);
                self.write_drafts(visibility, &store)?;
                Ok(IntakeResult {
                    outcome: "draft_created".into(),
                    draft_id: Some(draft_id),
                    fingerprint: fp,
                    owner_repo: Some(owner_repo),
                    status: Some(status),
                    visibility: Some(visibility),
                    deduplicated_retransmission: false,
                    unique_occurrence_count: Some(count),
                    network_requests: 0,
                })
            }
        }
    }

    pub fn list(&self, include_private: bool) -> Result<Value, (String, u8)> {
        let shareable = self.read_drafts(Visibility::Shareable)?;
        let private = if include_private {
            self.read_drafts(Visibility::Private)?.drafts
        } else {
            Vec::new()
        };
        let unobserved = self.read_non_defect(&self.unobserved_path())?;
        let env_only = self.read_non_defect(&self.env_only_path())?;
        Ok(json!({
            "schema": 1,
            "drafts": shareable.drafts,
            "private_drafts": private,
            "unobserved": unobserved.records,
            "env_only": env_only.records,
            "network_requests": 0,
        }))
    }

    #[cfg(test)]
    pub fn show(&self, draft_id: &str) -> Result<IncidentDraft, (String, u8)> {
        self.show_scoped(draft_id, true)
    }

    pub fn show_scoped(
        &self,
        draft_id: &str,
        allow_private: bool,
    ) -> Result<IncidentDraft, (String, u8)> {
        let shareable = self.read_drafts(Visibility::Shareable)?;
        if let Some(d) = shareable
            .drafts
            .into_iter()
            .find(|d| d.draft_id == draft_id)
        {
            return Ok(d);
        }
        if allow_private {
            let private = self.read_drafts(Visibility::Private)?;
            if let Some(d) = private.drafts.into_iter().find(|d| d.draft_id == draft_id) {
                return Ok(d);
            }
        }
        Err((format!("no such draft: {draft_id}"), 2))
    }

    pub fn reassign(
        &self,
        draft_id: &str,
        owner_repo: OwnerRepo,
        status: Option<DraftStatus>,
    ) -> Result<IncidentDraft, (String, u8)> {
        self.with_lock(|| {
            for vis in [Visibility::Shareable, Visibility::Private] {
                let mut store = self.read_drafts(vis)?;
                if let Some(d) = store.drafts.iter_mut().find(|d| d.draft_id == draft_id) {
                    d.owner_repo = owner_repo;
                    if let Some(st) = status {
                        d.status = st;
                    }
                    d.body = render_allowlisted_body(d);
                    let updated = d.clone();
                    self.write_drafts(vis, &store)?;
                    return Ok(updated);
                }
            }
            Err((format!("no such draft: {draft_id}"), 2))
        })
    }

    pub fn link(&self, draft_id: &str, issue_ref: &str) -> Result<IncidentDraft, (String, u8)> {
        let clean_ref = sanitize_issue_ref(issue_ref).map_err(|e| (e, 2))?;
        self.with_lock(|| {
            for vis in [Visibility::Shareable, Visibility::Private] {
                let mut store = self.read_drafts(vis)?;
                if let Some(d) = store.drafts.iter_mut().find(|d| d.draft_id == draft_id) {
                    d.linked_issue = Some(clean_ref.clone());
                    d.body = render_allowlisted_body(d);
                    let updated = d.clone();
                    self.write_drafts(vis, &store)?;
                    return Ok(updated);
                }
            }
            Err((format!("no such draft: {draft_id}"), 2))
        })
    }

    pub fn merge(&self, target_id: &str, source_id: &str) -> Result<IncidentDraft, (String, u8)> {
        if target_id == source_id {
            return Err(("cannot merge a draft into itself".into(), 2));
        }
        self.with_lock(|| {
            for vis in [Visibility::Shareable, Visibility::Private] {
                let mut store = self.read_drafts(vis)?;
                let target_idx = store.drafts.iter().position(|d| d.draft_id == target_id);
                let source_idx = store.drafts.iter().position(|d| d.draft_id == source_id);
                match (target_idx, source_idx) {
                    (Some(_), None) | (None, Some(_)) => {
                        return Err((
                            "visibility_mismatch: cannot merge across shareable and private stores"
                                .into(),
                            2,
                        ));
                    }
                    (None, None) => continue,
                    (Some(t_idx), Some(s_idx)) => {
                        let source = store.drafts.remove(s_idx);
                        let adj_t = if s_idx < t_idx { t_idx - 1 } else { t_idx };
                        let target = &mut store.drafts[adj_t];
                        if let Some(sfp) = source.fingerprint
                            && target.fingerprint.as_deref() != Some(sfp.as_str())
                        {
                            target.aliases.insert(sfp);
                        }
                        for a in source.aliases {
                            if target.fingerprint.as_deref() != Some(a.as_str()) {
                                target.aliases.insert(a);
                            }
                        }
                        if target.linked_issue.is_none() {
                            target.linked_issue = source.linked_issue;
                        }
                        target.occurrences.extend(source.occurrences);
                        recompute_draft_stats(target);
                        let merged = target.clone();
                        self.write_drafts(vis, &store)?;
                        return Ok(merged);
                    }
                }
            }
            Err((format!("no such draft: {target_id} or {source_id}"), 2))
        })
    }

    pub fn split(
        &self,
        draft_id: &str,
        occurrence_ids: &[String],
    ) -> Result<(IncidentDraft, IncidentDraft), (String, u8)> {
        if occurrence_ids.is_empty() {
            return Err(("split requires at least one --occurrence".into(), 2));
        }
        let wanted: BTreeSet<&str> = occurrence_ids.iter().map(String::as_str).collect();
        self.with_lock(|| {
            for vis in [Visibility::Shareable, Visibility::Private] {
                let mut store = self.read_drafts(vis)?;
                let Some(idx) = store.drafts.iter().position(|d| d.draft_id == draft_id) else {
                    continue;
                };
                let (moved, kept): (Vec<OccurrenceRecord>, Vec<OccurrenceRecord>) = store.drafts
                    [idx]
                    .occurrences
                    .iter()
                    .cloned()
                    .partition(|o| wanted.contains(o.occurrence_id.as_str()));
                if moved.is_empty() {
                    return Err((
                        "split: none of the requested occurrences exist in draft".into(),
                        2,
                    ));
                }
                if kept.is_empty() {
                    return Err(("split: cannot move all occurrences out of draft".into(), 2));
                }
                let prefix = match vis {
                    Visibility::Shareable => "inc",
                    Visibility::Private => "priv",
                };
                let new_id = format!("{prefix}-{:06}", store.next_id);
                store.next_id += 1;
                let base = store.drafts[idx].clone();
                let mut new_draft = IncidentDraft {
                    schema: 1,
                    draft_id: new_id,
                    fingerprint: None,
                    aliases: BTreeSet::new(),
                    contract_id: ContractId::Unclassified,
                    observation_point_id: ObservationPointId::UserReportedUnclassified,
                    reason_code: base.reason_code,
                    owner_repo: base.owner_repo,
                    status: DraftStatus::Unclassified,
                    visibility: vis,
                    unique_occurrence_count: 0,
                    versions: BTreeMap::new(),
                    occurrences: moved,
                    sources: BTreeSet::new(),
                    linked_issue: None,
                    body: String::new(),
                };
                recompute_draft_stats(&mut new_draft);
                store.drafts[idx].occurrences = kept;
                recompute_draft_stats(&mut store.drafts[idx]);
                let kept_draft = store.drafts[idx].clone();
                store.drafts.push(new_draft.clone());
                self.write_drafts(vis, &store)?;
                return Ok((kept_draft, new_draft));
            }
            Err((format!("no such draft: {draft_id}"), 2))
        })
    }

    pub fn ingest_diagnostics(&self, diag_root: &Path) -> Result<IngestSummary, (String, u8)> {
        self.with_lock(|| {
            let mut summary = IngestSummary {
                scanned_events: 0,
                drafted: 0,
                deduplicated: 0,
                unobserved: 0,
                env_only: 0,
                skipped_normal: 0,
                network_requests: 0,
            };
            let mut files: Vec<(String, PathBuf)> = Vec::new();
            let unassoc = diag_root.join("unassociated.jsonl");
            if unassoc.is_file() {
                files.push(("unassociated".into(), unassoc));
            }
            let runs_dir = diag_root.join("runs");
            if let Ok(entries) = fs::read_dir(&runs_dir) {
                let mut run_files: Vec<(String, PathBuf)> = entries
                    .filter_map(Result::ok)
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        let ev = e.path().join("events.jsonl");
                        ev.is_file().then(|| (format!("runs/{name}"), ev))
                    })
                    .collect();
                af_core::sort::by(&mut run_files, &mut |a, b| a.0.cmp(&b.0));
                files.extend(run_files);
            }
            for (stream_name, path) in files {
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                for line in text.lines() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let Ok(val) = serde_json::from_str::<Value>(line) else {
                        continue;
                    };
                    summary.scanned_events += 1;
                    let Some(input) = map_diag_event_to_input(&stream_name, &val) else {
                        summary.skipped_normal += 1;
                        continue;
                    };
                    match self.submit_locked(&input) {
                        Ok(res) => match res.outcome.as_str() {
                            "draft_created" | "draft_updated" => summary.drafted += 1,
                            "deduplicated" => summary.deduplicated += 1,
                            "unobserved_recorded" => summary.unobserved += 1,
                            "env_only_recorded" => summary.env_only += 1,
                            _ => summary.skipped_normal += 1,
                        },
                        Err(_) => summary.skipped_normal += 1,
                    }
                }
            }
            Ok(summary)
        })
    }
}

fn upgrade_ownership(
    draft: &mut IncidentDraft,
    incoming_owner: OwnerRepo,
    incoming_status: DraftStatus,
    input: &IncidentInput,
) {
    if input.both_repos_confirmed {
        draft.owner_repo = OwnerRepo::Both;
        draft.status = DraftStatus::Confirmed;
        return;
    }
    if input.cli_reproduced {
        draft.owner_repo = OwnerRepo::Core;
        draft.status = DraftStatus::Confirmed;
        return;
    }
    if draft.status == DraftStatus::Investigating && incoming_status == DraftStatus::Confirmed {
        draft.owner_repo = incoming_owner;
        draft.status = DraftStatus::Confirmed;
    }
}

fn map_diag_event_to_input(stream: &str, v: &Value) -> Option<IncidentInput> {
    let seq = v.get("event_seq").and_then(Value::as_u64)?;
    let cat = v.get("verdict_category").and_then(Value::as_str)?;
    let reason = v.get("reason_code").and_then(Value::as_str).unwrap_or("");
    let ts = v
        .get("ts")
        .and_then(Value::as_str)
        .unwrap_or("1970-01-01T00:00:00Z")
        .to_owned();
    let version = v
        .pointer("/runtime/binary_version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let binary_sha256 = v
        .pointer("/runtime/binary_sha256")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let run_alias = v
        .get("run_alias")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let occurrence_id = format!("diag:{stream}:{seq}");

    if matches!(cat, "host_unobserved" | "record_lost") {
        let rc = if cat == "host_unobserved" {
            NormalizedReasonCode::HostUnobserved
        } else {
            NormalizedReasonCode::RecordLost
        };
        return Some(IncidentInput {
            occurrence_id,
            contract_id: ContractId::HookDelivery,
            observation_point_id: ObservationPointId::HookPendingRenderCheck,
            reason_code: rc,
            source: EvidenceSource::UnobservedGap,
            first_observed_repo: OwnerRepo::Core,
            cli_reproduced: false,
            core_snapshot_valid: false,
            desk_only_divergence: false,
            both_repos_confirmed: false,
            sensitive: false,
            version,
            kit_version: None,
            binary_sha256,
            observed_at: ts,
            run_alias,
            legacy_aliases: Vec::new(),
            raw_note_for_sensitivity_check: None,
        });
    }

    if let Some(sd) = v.get("state_diagnosis").and_then(Value::as_object) {
        let root_cause = sd
            .get("confirmed_root_cause")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if root_cause == "env_unavailable" {
            return Some(IncidentInput {
                occurrence_id,
                contract_id: ContractId::StateTransition,
                observation_point_id: ObservationPointId::RecoveryExitCheck,
                reason_code: NormalizedReasonCode::EnvUnavailable,
                source: EvidenceSource::EnvFailure,
                first_observed_repo: OwnerRepo::Core,
                cli_reproduced: false,
                core_snapshot_valid: false,
                desk_only_divergence: false,
                both_repos_confirmed: false,
                sensitive: false,
                version,
                kit_version: None,
                binary_sha256,
                observed_at: ts,
                run_alias,
                legacy_aliases: Vec::new(),
                raw_note_for_sensitivity_check: None,
            });
        }
        let recovery_cls = sd
            .get("recovery_classification")
            .and_then(Value::as_str)
            .unwrap_or("not_applicable");
        if recovery_cls == "stalled_recovery" {
            return Some(IncidentInput {
                occurrence_id,
                contract_id: ContractId::Inv9RecoveryExit,
                observation_point_id: ObservationPointId::RecoveryExitCheck,
                reason_code: NormalizedReasonCode::StalledRecovery,
                source: EvidenceSource::ContractReproduction,
                first_observed_repo: OwnerRepo::Core,
                cli_reproduced: true,
                core_snapshot_valid: false,
                desk_only_divergence: false,
                both_repos_confirmed: false,
                sensitive: false,
                version,
                kit_version: None,
                binary_sha256,
                observed_at: ts,
                run_alias,
                legacy_aliases: Vec::new(),
                raw_note_for_sensitivity_check: None,
            });
        }
        let diag_cls = sd
            .get("diagnostic_classification")
            .and_then(Value::as_str)
            .unwrap_or("");
        if diag_cls == "replay_divergent" {
            return Some(IncidentInput {
                occurrence_id,
                contract_id: ContractId::Inv2ReplayDeterminism,
                observation_point_id: ObservationPointId::ReplayDeterminismCheck,
                reason_code: NormalizedReasonCode::ReplayDivergent,
                source: EvidenceSource::ContractReproduction,
                first_observed_repo: OwnerRepo::Core,
                cli_reproduced: true,
                core_snapshot_valid: false,
                desk_only_divergence: false,
                both_repos_confirmed: false,
                sensitive: false,
                version,
                kit_version: None,
                binary_sha256,
                observed_at: ts,
                run_alias,
                legacy_aliases: Vec::new(),
                raw_note_for_sensitivity_check: None,
            });
        }
        if diag_cls == "integrity_damaged" {
            return Some(IncidentInput {
                occurrence_id,
                contract_id: ContractId::Inv1LedgerIntegrity,
                observation_point_id: ObservationPointId::LedgerReadCheck,
                reason_code: NormalizedReasonCode::IntegrityDamaged,
                source: EvidenceSource::ContractReproduction,
                first_observed_repo: OwnerRepo::Core,
                cli_reproduced: true,
                core_snapshot_valid: false,
                desk_only_divergence: false,
                both_repos_confirmed: false,
                sensitive: false,
                version,
                kit_version: None,
                binary_sha256,
                observed_at: ts,
                run_alias,
                legacy_aliases: Vec::new(),
                raw_note_for_sensitivity_check: None,
            });
        }
    }

    match cat {
        "confirmed_hook_not_invoked" => Some(IncidentInput {
            occurrence_id,
            contract_id: ContractId::HookDelivery,
            observation_point_id: ObservationPointId::HookPendingRenderCheck,
            reason_code: NormalizedReasonCode::HookNotInvoked,
            source: EvidenceSource::HookObservation,
            first_observed_repo: OwnerRepo::Core,
            cli_reproduced: false,
            core_snapshot_valid: false,
            desk_only_divergence: false,
            both_repos_confirmed: false,
            sensitive: false,
            version,
            kit_version: None,
            binary_sha256,
            observed_at: ts,
            run_alias,
            legacy_aliases: Vec::new(),
            raw_note_for_sensitivity_check: None,
        }),
        "collection_rejected" => Some(IncidentInput {
            occurrence_id,
            contract_id: ContractId::HookDelivery,
            observation_point_id: ObservationPointId::HookSpoolCollectionCheck,
            reason_code: NormalizedReasonCode::CollectionRejected,
            source: EvidenceSource::HookObservation,
            first_observed_repo: OwnerRepo::Core,
            cli_reproduced: false,
            core_snapshot_valid: false,
            desk_only_divergence: false,
            both_repos_confirmed: false,
            sensitive: false,
            version,
            kit_version: None,
            binary_sha256,
            observed_at: ts,
            run_alias,
            legacy_aliases: Vec::new(),
            raw_note_for_sensitivity_check: None,
        }),
        "hook_error" if !matches!(reason, "hook_spawn_failed" | "world_load_failed") => {
            Some(IncidentInput {
                occurrence_id,
                contract_id: ContractId::HookDelivery,
                observation_point_id: ObservationPointId::HookPendingRenderCheck,
                reason_code: NormalizedReasonCode::HookError,
                source: EvidenceSource::HookObservation,
                first_observed_repo: OwnerRepo::Core,
                cli_reproduced: false,
                core_snapshot_valid: false,
                desk_only_divergence: false,
                both_repos_confirmed: false,
                sensitive: false,
                version,
                kit_version: None,
                binary_sha256,
                observed_at: ts,
                run_alias,
                legacy_aliases: Vec::new(),
                raw_note_for_sensitivity_check: None,
            })
        }
        _ => None,
    }
}

fn sanitize_occurrence_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || super::model::contains_disallowed_leak(trimmed)
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'/' | b'.'))
    {
        format!("occ-{}", &fsutil::sha256_hex(raw.as_bytes())[..16])
    } else {
        trimmed.to_owned()
    }
}

pub(crate) fn ensure_dir_mode(dir: &Path, mode: u32) -> Result<(), (String, u8)> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err((format!("unsafe incident directory: {}", dir.display()), 1));
        }
        if meta.mode() & 0o077 != 0 {
            return Err((
                format!(
                    "unsafe incident directory permissions ({:o}): {}",
                    meta.mode() & 0o777,
                    dir.display()
                ),
                1,
            ));
        }
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).map_err(|e| (format!("create parent: {e}"), 1))?;
    }
    DirBuilder::new()
        .mode(mode)
        .create(dir)
        .map_err(|e| (format!("create {}: {e}", dir.display()), 1))
}

pub(crate) fn read_json_or_default<T: for<'de> Deserialize<'de>>(
    path: &Path,
    default: impl FnOnce() -> T,
) -> Result<T, (String, u8)> {
    let mut file = match fsutil::open_nofollow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(default()),
        Err(e) => {
            return Err((
                format!(
                    "unsafe or unreadable incident store file {}: {e}",
                    path.display()
                ),
                1,
            ));
        }
    };
    let meta = file
        .metadata()
        .map_err(|e| (format!("fstat {}: {e}", path.display()), 1))?;
    if !meta.is_file() {
        return Err((format!("unsafe incident store file: {}", path.display()), 1));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| (format!("read {}: {e}", path.display()), 1))?;
    serde_json::from_slice(&bytes).map_err(|e| (format!("parse {}: {e}", path.display()), 1))
}

pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), (String, u8)> {
    let parent = path
        .parent()
        .ok_or_else(|| ("incident store path missing parent".into(), 1))?;
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| (format!("serialize incident store: {e}"), 1))?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{}.{}.{seq}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("store"),
        std::process::id()
    ));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| (format!("open {}: {e}", tmp.display()), 1))?;
    f.write_all(&bytes)
        .and_then(|()| f.write_all(b"\n"))
        .and_then(|()| f.sync_all())
        .map_err(|e| (format!("write {}: {e}", tmp.display()), 1))?;
    drop(f);
    fs::rename(&tmp, path).map_err(|e| (format!("rename {}: {e}", path.display()), 1))?;
    let dir =
        fs::File::open(parent).map_err(|e| (format!("open dir {}: {e}", parent.display()), 1))?;
    dir.sync_all()
        .map_err(|e| (format!("sync dir {}: {e}", parent.display()), 1))?;
    Ok(())
}
