use std::collections::{BTreeMap, BTreeSet};

use af_install::fsutil;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const FINGERPRINT_SCHEMA: &str = "incident-fp/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractId {
    Inv1LedgerIntegrity,
    Inv2ReplayDeterminism,
    Inv4WorkerCleanup,
    Inv9RecoveryExit,
    HookDelivery,
    ScopeIsolation,
    VerifyJudgeIntegrity,
    DeskProjectionParity,
    StateTransition,
    Unclassified,
}

impl ContractId {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "inv1_ledger_integrity" => Some(Self::Inv1LedgerIntegrity),
            "inv2_replay_determinism" => Some(Self::Inv2ReplayDeterminism),
            "inv4_worker_cleanup" => Some(Self::Inv4WorkerCleanup),
            "inv9_recovery_exit" => Some(Self::Inv9RecoveryExit),
            "hook_delivery" => Some(Self::HookDelivery),
            "scope_isolation" => Some(Self::ScopeIsolation),
            "verify_judge_integrity" => Some(Self::VerifyJudgeIntegrity),
            "desk_projection_parity" => Some(Self::DeskProjectionParity),
            "state_transition" => Some(Self::StateTransition),
            "unclassified" => Some(Self::Unclassified),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inv1LedgerIntegrity => "inv1_ledger_integrity",
            Self::Inv2ReplayDeterminism => "inv2_replay_determinism",
            Self::Inv4WorkerCleanup => "inv4_worker_cleanup",
            Self::Inv9RecoveryExit => "inv9_recovery_exit",
            Self::HookDelivery => "hook_delivery",
            Self::ScopeIsolation => "scope_isolation",
            Self::VerifyJudgeIntegrity => "verify_judge_integrity",
            Self::DeskProjectionParity => "desk_projection_parity",
            Self::StateTransition => "state_transition",
            Self::Unclassified => "unclassified",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationPointId {
    LedgerReadCheck,
    RecoveryExitCheck,
    HookPendingRenderCheck,
    HookSpoolCollectionCheck,
    ScopeBoundaryCheck,
    VerifyTargetCheck,
    ReplayDeterminismCheck,
    DeskSurfaceParityCheck,
    UserReportedUnclassified,
}

impl ObservationPointId {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "ledger_read_check" => Some(Self::LedgerReadCheck),
            "recovery_exit_check" => Some(Self::RecoveryExitCheck),
            "hook_pending_render_check" => Some(Self::HookPendingRenderCheck),
            "hook_spool_collection_check" => Some(Self::HookSpoolCollectionCheck),
            "scope_boundary_check" => Some(Self::ScopeBoundaryCheck),
            "verify_target_check" => Some(Self::VerifyTargetCheck),
            "replay_determinism_check" => Some(Self::ReplayDeterminismCheck),
            "desk_surface_parity_check" => Some(Self::DeskSurfaceParityCheck),
            "user_reported_unclassified" => Some(Self::UserReportedUnclassified),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LedgerReadCheck => "ledger_read_check",
            Self::RecoveryExitCheck => "recovery_exit_check",
            Self::HookPendingRenderCheck => "hook_pending_render_check",
            Self::HookSpoolCollectionCheck => "hook_spool_collection_check",
            Self::ScopeBoundaryCheck => "scope_boundary_check",
            Self::VerifyTargetCheck => "verify_target_check",
            Self::ReplayDeterminismCheck => "replay_determinism_check",
            Self::DeskSurfaceParityCheck => "desk_surface_parity_check",
            Self::UserReportedUnclassified => "user_reported_unclassified",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalizedReasonCode {
    StalledRecovery,
    ReplayDivergent,
    IntegrityDamaged,
    LedgerCorrupt,
    HookNotInvoked,
    HookError,
    SubmittedUncollected,
    CollectionRejected,
    ScopeBypass,
    VerifyTampered,
    DeskSurfaceMismatch,
    UserImpact,
    HostUnobserved,
    RecordLost,
    EnvUnavailable,
}

impl NormalizedReasonCode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "stalled_recovery" => Some(Self::StalledRecovery),
            "replay_divergent" => Some(Self::ReplayDivergent),
            "integrity_damaged" => Some(Self::IntegrityDamaged),
            "ledger_corrupt" => Some(Self::LedgerCorrupt),
            "hook_not_invoked" => Some(Self::HookNotInvoked),
            "hook_error" => Some(Self::HookError),
            "submitted_uncollected" => Some(Self::SubmittedUncollected),
            "collection_rejected" => Some(Self::CollectionRejected),
            "scope_bypass" => Some(Self::ScopeBypass),
            "verify_tampered" => Some(Self::VerifyTampered),
            "desk_surface_mismatch" => Some(Self::DeskSurfaceMismatch),
            "user_impact" => Some(Self::UserImpact),
            "host_unobserved" => Some(Self::HostUnobserved),
            "record_lost" => Some(Self::RecordLost),
            "env_unavailable" => Some(Self::EnvUnavailable),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::StalledRecovery => "stalled_recovery",
            Self::ReplayDivergent => "replay_divergent",
            Self::IntegrityDamaged => "integrity_damaged",
            Self::LedgerCorrupt => "ledger_corrupt",
            Self::HookNotInvoked => "hook_not_invoked",
            Self::HookError => "hook_error",
            Self::SubmittedUncollected => "submitted_uncollected",
            Self::CollectionRejected => "collection_rejected",
            Self::ScopeBypass => "scope_bypass",
            Self::VerifyTampered => "verify_tampered",
            Self::DeskSurfaceMismatch => "desk_surface_mismatch",
            Self::UserImpact => "user_impact",
            Self::HostUnobserved => "host_unobserved",
            Self::RecordLost => "record_lost",
            Self::EnvUnavailable => "env_unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSource {
    ContractReproduction,
    UserReport,
    ConfirmedUserImpact,
    HookObservation,
    DeskObservation,
    WorkerEvidence,
    UnobservedGap,
    EnvFailure,
}

impl EvidenceSource {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "contract_reproduction" => Some(Self::ContractReproduction),
            "user_report" => Some(Self::UserReport),
            "confirmed_user_impact" => Some(Self::ConfirmedUserImpact),
            "hook_observation" => Some(Self::HookObservation),
            "desk_observation" => Some(Self::DeskObservation),
            "worker_evidence" => Some(Self::WorkerEvidence),
            "unobserved_gap" => Some(Self::UnobservedGap),
            "env_failure" => Some(Self::EnvFailure),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerRepo {
    Core,
    Desk,
    Both,
}

impl OwnerRepo {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "core" => Some(Self::Core),
            "desk" => Some(Self::Desk),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Desk => "desk",
            Self::Both => "both",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
    Confirmed,
    Investigating,
    Unclassified,
}

impl DraftStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "confirmed" => Some(Self::Confirmed),
            "investigating" => Some(Self::Investigating),
            "unclassified" => Some(Self::Unclassified),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Investigating => "investigating",
            Self::Unclassified => "unclassified",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Shareable,
    Private,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentInput {
    pub occurrence_id: String,
    pub contract_id: ContractId,
    pub observation_point_id: ObservationPointId,
    pub reason_code: NormalizedReasonCode,
    pub source: EvidenceSource,
    pub first_observed_repo: OwnerRepo,
    pub cli_reproduced: bool,
    pub core_snapshot_valid: bool,
    pub desk_only_divergence: bool,
    pub both_repos_confirmed: bool,
    pub sensitive: bool,
    pub version: String,
    pub kit_version: Option<String>,
    pub binary_sha256: Option<String>,
    pub observed_at: String,
    pub run_alias: Option<String>,
    pub legacy_aliases: Vec<String>,
    pub raw_note_for_sensitivity_check: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionSighting {
    pub first_seen_ts: String,
    pub last_seen_ts: String,
    pub unique_occurrences: u64,
    pub kit_version: Option<String>,
    pub binary_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OccurrenceRecord {
    pub occurrence_id: String,
    pub source: EvidenceSource,
    pub observed_repo: OwnerRepo,
    pub version: String,
    pub kit_version: Option<String>,
    pub binary_sha256: Option<String>,
    pub observed_at: String,
    pub run_alias: Option<String>,
    pub approved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentDraft {
    pub schema: u32,
    pub draft_id: String,
    pub fingerprint: Option<String>,
    pub aliases: BTreeSet<String>,
    pub contract_id: ContractId,
    pub observation_point_id: ObservationPointId,
    pub reason_code: NormalizedReasonCode,
    pub owner_repo: OwnerRepo,
    pub status: DraftStatus,
    pub visibility: Visibility,
    pub unique_occurrence_count: u64,
    pub versions: BTreeMap<String, VersionSighting>,
    pub occurrences: Vec<OccurrenceRecord>,
    pub sources: BTreeSet<EvidenceSource>,
    pub linked_issue: Option<String>,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NonDefectRecord {
    pub schema: u32,
    pub occurrence_id: String,
    pub bucket: String,
    pub reason_code: NormalizedReasonCode,
    pub source: EvidenceSource,
    pub observed_repo: OwnerRepo,
    pub version: String,
    pub observed_at: String,
    pub run_alias: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IntakeDisposition {
    ProductDraft {
        owner_repo: OwnerRepo,
        status: DraftStatus,
    },
    Unobserved,
    EnvOnly,
    RejectedWorkerEvidence,
}

pub fn compute_fingerprint(
    contract_id: ContractId,
    observation_point_id: ObservationPointId,
    reason_code: NormalizedReasonCode,
) -> Option<String> {
    if contract_id == ContractId::Unclassified {
        return None;
    }
    let mut map = Map::new();
    map.insert(
        "contract_id".into(),
        Value::String(contract_id.as_str().into()),
    );
    map.insert(
        "observation_point_id".into(),
        Value::String(observation_point_id.as_str().into()),
    );
    map.insert(
        "reason_code".into(),
        Value::String(reason_code.as_str().into()),
    );
    map.insert("schema".into(), Value::String(FINGERPRINT_SCHEMA.into()));
    let canonical = serde_json::to_string(&Value::Object(map)).unwrap_or_default();
    Some(format!(
        "fp-v1:{}",
        fsutil::sha256_hex(canonical.as_bytes())
    ))
}

pub fn classify_intake(input: &IncidentInput) -> IntakeDisposition {
    if input.source == EvidenceSource::WorkerEvidence {
        return IntakeDisposition::RejectedWorkerEvidence;
    }
    if input.source == EvidenceSource::UnobservedGap
        || matches!(
            input.reason_code,
            NormalizedReasonCode::HostUnobserved | NormalizedReasonCode::RecordLost
        )
    {
        return IntakeDisposition::Unobserved;
    }
    if input.source == EvidenceSource::EnvFailure
        || input.reason_code == NormalizedReasonCode::EnvUnavailable
    {
        return IntakeDisposition::EnvOnly;
    }
    if input.contract_id == ContractId::Unclassified {
        return IntakeDisposition::ProductDraft {
            owner_repo: input.first_observed_repo,
            status: DraftStatus::Unclassified,
        };
    }
    if input.both_repos_confirmed {
        return IntakeDisposition::ProductDraft {
            owner_repo: OwnerRepo::Both,
            status: DraftStatus::Confirmed,
        };
    }
    if input.cli_reproduced {
        return IntakeDisposition::ProductDraft {
            owner_repo: OwnerRepo::Core,
            status: DraftStatus::Confirmed,
        };
    }
    if input.core_snapshot_valid && input.desk_only_divergence {
        return IntakeDisposition::ProductDraft {
            owner_repo: OwnerRepo::Desk,
            status: DraftStatus::Confirmed,
        };
    }
    IntakeDisposition::ProductDraft {
        owner_repo: input.first_observed_repo,
        status: DraftStatus::Investigating,
    }
}

pub fn contains_disallowed_leak(text: &str) -> bool {
    if af_core::secret::secret_shaped(text).is_some() {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    for needle in [
        "bearer ",
        "authorization:",
        "/users/",
        "/home/",
        "/private/",
        "/var/",
        "/tmp/",
        "c:\\",
        "user:",
        "assistant:",
        "system:",
    ] {
        if lower.contains(needle) {
            return true;
        }
    }
    for token in text.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '('));
        if trimmed.starts_with('/') && trimmed.len() > 2 && trimmed[1..].contains('/') {
            return true;
        }
        let t_lower = trimmed.to_ascii_lowercase();
        let after_eq = t_lower
            .rsplit_once('=')
            .map(|(_, rhs)| rhs)
            .unwrap_or(t_lower.as_str());
        for prefix in ["ghp_", "gho_", "github_pat_", "sk-"] {
            if after_eq.starts_with(prefix) && after_eq.len() > prefix.len() + 4 {
                return true;
            }
        }
        for ext in [
            ".csv", ".pdf", ".xlsx", ".docx", ".env", ".pem", ".key", ".sqlite", ".db", ".jsonl",
            ".ts", ".tsx", ".rs", ".py", ".go", ".java", ".kt",
        ] {
            if t_lower.ends_with(ext) && t_lower.len() > ext.len() {
                return true;
            }
        }
    }
    false
}

pub fn sanitize_version_token(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        .take(64)
        .collect();
    if clean.is_empty() || contains_disallowed_leak(&clean) {
        "unknown".into()
    } else {
        clean
    }
}

pub fn sanitize_sha256(raw: Option<&str>) -> Option<String> {
    let s = raw?;
    (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}

pub fn sanitize_run_alias(raw: Option<&str>) -> Option<String> {
    let s = raw?;
    (s.len() <= 64
        && !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !contains_disallowed_leak(s))
    .then(|| s.to_owned())
}

pub fn sanitize_timestamp(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ':' | '.' | 'T' | 'Z' | '+'))
        .take(40)
        .collect();
    if clean.is_empty() {
        "1970-01-01T00:00:00Z".into()
    } else {
        clean
    }
}

pub fn sanitize_issue_ref(raw: &str) -> Result<String, String> {
    let Some((repo, num)) = raw.split_once('#') else {
        return Err("manual issue ref must have form <owner>/<repo>#<number>".into());
    };
    let Some((owner, name)) = repo.split_once('/') else {
        return Err("manual issue ref must have form <owner>/<repo>#<number>".into());
    };
    let valid_part = |p: &str| {
        !p.is_empty()
            && p.len() <= 64
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if !valid_part(owner)
        || !valid_part(name)
        || num.is_empty()
        || !num.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("invalid manual issue ref".into());
    }
    Ok(format!("{owner}/{name}#{num}"))
}

pub fn sanitize_alias(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 80 || contains_disallowed_leak(trimmed) {
        return None;
    }
    let (prefix, rest) = trimmed.split_once(':')?;
    let ver = prefix.strip_prefix("fp-v")?;
    if ver.is_empty()
        || !ver.bytes().all(|b| b.is_ascii_digit())
        || rest.is_empty()
        || !rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(trimmed.to_owned())
}

pub fn is_sensitive_input(input: &IncidentInput) -> bool {
    if input.sensitive {
        return true;
    }
    if let Some(note) = &input.raw_note_for_sensitivity_check
        && contains_disallowed_leak(note)
    {
        return true;
    }
    if input
        .legacy_aliases
        .iter()
        .any(|a| contains_disallowed_leak(a) || sanitize_alias(a).is_none())
    {
        return true;
    }
    contains_disallowed_leak(&input.occurrence_id)
        || contains_disallowed_leak(&input.version)
        || input
            .kit_version
            .as_deref()
            .is_some_and(contains_disallowed_leak)
        || input
            .run_alias
            .as_deref()
            .is_some_and(contains_disallowed_leak)
}

pub fn render_allowlisted_body(draft: &IncidentDraft) -> String {
    let fp = draft.fingerprint.as_deref().unwrap_or("none");
    let aliases: Vec<&str> = draft.aliases.iter().map(String::as_str).collect();
    let sources: Vec<String> = draft
        .sources
        .iter()
        .map(|s| {
            serde_json::to_value(s)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| "unknown".into())
        })
        .collect();
    let versions: Vec<Value> = draft
        .versions
        .iter()
        .map(|(ver, s)| {
            json!({
                "version": ver,
                "first_seen_ts": s.first_seen_ts,
                "last_seen_ts": s.last_seen_ts,
                "unique_occurrences": s.unique_occurrences,
                "kit_version": s.kit_version,
                "binary_sha256": s.binary_sha256,
            })
        })
        .collect();
    let payload = json!({
        "schema": "incident-draft-body/1",
        "draft_id": draft.draft_id,
        "fingerprint": fp,
        "aliases": aliases,
        "contract_id": draft.contract_id.as_str(),
        "observation_point_id": draft.observation_point_id.as_str(),
        "reason_code": draft.reason_code.as_str(),
        "owner_repo": draft.owner_repo.as_str(),
        "status": draft.status.as_str(),
        "visibility": draft.visibility,
        "unique_occurrence_count": draft.unique_occurrence_count,
        "sources": sources,
        "versions": versions,
        "linked_issue": draft.linked_issue,
        "network_requests": 0,
    });
    serde_json::to_string_pretty(&payload).unwrap_or_default()
}

pub fn recompute_draft_stats(draft: &mut IncidentDraft) {
    let mut versions: BTreeMap<String, VersionSighting> = BTreeMap::new();
    let mut sources: BTreeSet<EvidenceSource> = BTreeSet::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut unique_records: Vec<OccurrenceRecord> = Vec::new();
    for occ in &draft.occurrences {
        if !seen_ids.insert(occ.occurrence_id.clone()) {
            continue;
        }
        unique_records.push(occ.clone());
        sources.insert(occ.source);
        let entry = versions
            .entry(occ.version.clone())
            .or_insert_with(|| VersionSighting {
                first_seen_ts: occ.observed_at.clone(),
                last_seen_ts: occ.observed_at.clone(),
                unique_occurrences: 0,
                kit_version: occ.kit_version.clone(),
                binary_sha256: occ.binary_sha256.clone(),
            });
        if occ.observed_at < entry.first_seen_ts {
            entry.first_seen_ts = occ.observed_at.clone();
        }
        if occ.observed_at > entry.last_seen_ts {
            entry.last_seen_ts = occ.observed_at.clone();
        }
        if entry.kit_version.is_none() {
            entry.kit_version = occ.kit_version.clone();
        }
        if entry.binary_sha256.is_none() {
            entry.binary_sha256 = occ.binary_sha256.clone();
        }
        entry.unique_occurrences += 1;
    }
    draft.occurrences = unique_records;
    draft.unique_occurrence_count = draft.occurrences.len() as u64;
    draft.versions = versions;
    draft.sources = sources;
    draft.body = render_allowlisted_body(draft);
}
