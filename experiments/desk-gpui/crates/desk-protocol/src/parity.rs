use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::types::{Capabilities, CapabilityId, is_capability_available};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::form_urlencoded::byte_serialize;

pub const DEFAULT_PROJECT_MATERIALS_LIMIT: u32 = 20;
pub const MAX_PROJECT_MATERIALS_LIMIT: u32 = 50;

pub fn is_valid_checklist_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

pub fn is_valid_personal_action_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 96
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn is_valid_provider_result_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

pub fn is_valid_safe_route_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
        && raw != "."
        && raw != ".."
}

pub fn is_result_checklists_available(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::BotsResultChecklists)
}

pub fn is_project_materials_available(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::ProjectsMaterials)
}

pub fn is_material_ref_guard_available(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::SessionsMaterialRefGuard)
}

pub fn is_personal_action_available(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::PersonalAssistAction)
}

fn encode_path_segment(raw: &str) -> String {
    byte_serialize(raw.as_bytes()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardStateKind {
    Empty,
    Preview,
    Confirmed,
    Deleted,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DashboardMetricView {
    pub metric_id: String,
    pub label: String,
    pub value: Option<f64>,
    pub value_state: String,
    pub is_zero: bool,
    pub unit: String,
    pub freshness: String,
    pub stale: bool,
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DashboardMilestoneView {
    pub milestone_id: String,
    pub title: String,
    pub status: String,
    pub verified_evidence_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DashboardDecisionView {
    pub item_id: String,
    pub title: String,
    pub reason: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BotDashboardView {
    pub bot_id: String,
    pub state: DashboardStateKind,
    pub confirmed_version: i64,
    pub goal: String,
    pub preview_sha256: Option<String>,
    pub can_restore: bool,
    pub deleted_at: Option<i64>,
    pub freshness: String,
    pub stale: bool,
    pub pending_approvals_count: i64,
    pub starter_questions: Vec<(String, String, String)>,
    pub milestones: Vec<DashboardMilestoneView>,
    pub metrics: Vec<DashboardMetricView>,
    pub decision_items: Vec<DashboardDecisionView>,
    pub coding_complete: bool,
    pub raw: Value,
}

pub fn parse_bot_dashboard_value(
    value: Value,
    expected_bot_id: &str,
) -> Result<BotDashboardView, DeskError> {
    let invalid = |msg: &str| DeskError::Protocol(format!("invalid_dashboard:{msg}"));
    let bot_id = value["botId"]
        .as_str()
        .ok_or_else(|| invalid("missing_bot_id"))?;
    if bot_id != expected_bot_id {
        return Err(invalid("bot_id_mismatch"));
    }
    if value.get("codingComplete").and_then(Value::as_bool) != Some(false) {
        return Err(invalid("coding_complete_must_be_false"));
    }
    let state_str = value["state"]
        .as_str()
        .ok_or_else(|| invalid("missing_state"))?;
    let state = match state_str {
        "empty" => DashboardStateKind::Empty,
        "preview" => DashboardStateKind::Preview,
        "confirmed" => DashboardStateKind::Confirmed,
        "deleted" => DashboardStateKind::Deleted,
        _ => return Err(invalid("unknown_state")),
    };
    let confirmed_version = value["confirmedVersion"]
        .as_i64()
        .ok_or_else(|| invalid("missing_confirmed_version"))?;
    let starter_questions = value["starterQuestions"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|q| {
                    if q.get("autoSend").and_then(Value::as_bool) != Some(false) {
                        return None;
                    }
                    Some((
                        q["questionId"].as_str()?.to_string(),
                        q["label"].as_str()?.to_string(),
                        q["prompt"].as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();

    if state == DashboardStateKind::Deleted {
        let deleted_at = value["deletedAt"]
            .as_i64()
            .ok_or_else(|| invalid("missing_deleted_at"))?;
        let can_restore = value["canRestore"].as_bool() == Some(true);
        if !can_restore {
            return Err(invalid("deleted_must_be_restorable"));
        }
        return Ok(BotDashboardView {
            bot_id: bot_id.to_string(),
            state,
            confirmed_version,
            goal: String::new(),
            preview_sha256: None,
            can_restore,
            deleted_at: Some(deleted_at),
            freshness: "unknown".to_string(),
            stale: false,
            pending_approvals_count: 0,
            starter_questions,
            milestones: Vec::new(),
            metrics: Vec::new(),
            decision_items: Vec::new(),
            coding_complete: false,
            raw: value,
        });
    }

    let goal = value["goal"].as_str().unwrap_or_default().to_string();
    let preview_sha256 = value
        .get("preview")
        .and_then(|p| p.get("previewSha256"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let freshness = value["freshness"].as_str().unwrap_or("unknown").to_string();
    let stale = value["stale"].as_bool().unwrap_or(false);
    let pending_approvals_count = value["pendingApprovalsCount"].as_i64().unwrap_or(0);
    let can_restore = value["canRestore"].as_bool().unwrap_or(false);
    let milestones = value["milestones"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let verified_evidence_count = m["evidenceLinks"]
                        .as_array()
                        .map(|links| {
                            links
                                .iter()
                                .filter(|l| l["verified"].as_bool() == Some(true))
                                .count()
                        })
                        .unwrap_or(0);
                    Some(DashboardMilestoneView {
                        milestone_id: m["milestoneId"].as_str()?.to_string(),
                        title: m["title"].as_str()?.to_string(),
                        status: m["status"].as_str().unwrap_or("planned").to_string(),
                        verified_evidence_count,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let metrics = value["metrics"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let val = m.get("value").and_then(Value::as_f64);
                    let value_state = m["valueState"]
                        .as_str()
                        .unwrap_or(if val.is_some() { "known" } else { "unknown" })
                        .to_string();
                    let is_zero = m["isZero"]
                        .as_bool()
                        .unwrap_or(matches!(val, Some(v) if v == 0.0));
                    Some(DashboardMetricView {
                        metric_id: m["metricId"].as_str()?.to_string(),
                        label: m["label"].as_str().unwrap_or_default().to_string(),
                        value: val,
                        value_state,
                        is_zero,
                        unit: m["unit"].as_str().unwrap_or_default().to_string(),
                        freshness: m["freshness"].as_str().unwrap_or("unknown").to_string(),
                        stale: m["stale"].as_bool().unwrap_or(false),
                        diagnostic: m["diagnostic"].as_str().map(ToString::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let decision_items = value["decisionItems"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|d| {
                    Some(DashboardDecisionView {
                        item_id: d["itemId"].as_str()?.to_string(),
                        title: d["title"].as_str().unwrap_or_default().to_string(),
                        reason: d["reason"].as_str().unwrap_or_default().to_string(),
                        status: d["status"].as_str().unwrap_or("open").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(BotDashboardView {
        bot_id: bot_id.to_string(),
        state,
        confirmed_version,
        goal,
        preview_sha256,
        can_restore,
        deleted_at: None,
        freshness,
        stale,
        pending_approvals_count,
        starter_questions,
        milestones,
        metrics,
        decision_items,
        coding_complete: false,
        raw: value,
    })
}

pub fn is_dashboard_revoked_error(err: &DeskError) -> bool {
    matches!(err, DeskError::HttpStatus { status: 410, .. })
        && err.api_error_code().as_deref() == Some("dashboard_revoked")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotMemoryNoteView {
    pub bot_id: String,
    pub note_id: String,
    pub rev: i64,
    pub title: String,
    pub body: String,
    pub body_sha256: String,
    pub provenance: String,
    pub status: String,
    pub pinned: bool,
    pub priority: i64,
    pub scope_ref: Option<String>,
    pub source_ref: Option<String>,
    pub expires_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotMemoryListView {
    pub bot_id: String,
    pub notes: Vec<BotMemoryNoteView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotMemoryReceiptView {
    pub note: BotMemoryNoteView,
    pub memory_generation: i64,
}

fn parse_memory_note(raw: &Value, expected_bot_id: &str) -> Result<BotMemoryNoteView, DeskError> {
    let invalid = |msg: &str| DeskError::Protocol(format!("invalid_memory_note:{msg}"));
    let bot_id = raw["botId"]
        .as_str()
        .ok_or_else(|| invalid("missing_bot_id"))?;
    if bot_id != expected_bot_id {
        return Err(invalid("bot_id_mismatch"));
    }
    Ok(BotMemoryNoteView {
        bot_id: bot_id.to_string(),
        note_id: raw["noteId"]
            .as_str()
            .ok_or_else(|| invalid("missing_note_id"))?
            .to_string(),
        rev: raw["rev"].as_i64().ok_or_else(|| invalid("missing_rev"))?,
        title: raw["title"].as_str().unwrap_or_default().to_string(),
        body: raw["body"].as_str().unwrap_or_default().to_string(),
        body_sha256: raw["bodySha256"].as_str().unwrap_or_default().to_string(),
        provenance: raw["provenance"].as_str().unwrap_or_default().to_string(),
        status: raw["status"].as_str().unwrap_or_default().to_string(),
        pinned: raw["pinned"].as_bool().unwrap_or(false),
        priority: raw["priority"].as_i64().unwrap_or(0),
        scope_ref: raw["scopeRef"].as_str().map(ToString::to_string),
        source_ref: raw["sourceRef"].as_str().map(ToString::to_string),
        expires_at: raw["expiresAt"].as_i64(),
        updated_at: raw["updatedAt"].as_i64().unwrap_or(0),
    })
}

pub fn parse_bot_memory_list_value(
    value: &Value,
    expected_bot_id: &str,
) -> Result<BotMemoryListView, DeskError> {
    let invalid = |msg: &str| DeskError::Protocol(format!("invalid_memory_list:{msg}"));
    let bot_id = value["botId"]
        .as_str()
        .ok_or_else(|| invalid("missing_bot_id"))?;
    if bot_id != expected_bot_id {
        return Err(invalid("bot_id_mismatch"));
    }
    let arr = value["notes"]
        .as_array()
        .or_else(|| value["items"].as_array())
        .ok_or_else(|| invalid("missing_notes"))?;
    let mut notes = Vec::with_capacity(arr.len());
    for item in arr {
        notes.push(parse_memory_note(item, expected_bot_id)?);
    }
    Ok(BotMemoryListView {
        bot_id: bot_id.to_string(),
        notes,
    })
}

pub fn parse_bot_memory_receipt_value(
    value: &Value,
    expected_bot_id: &str,
) -> Result<BotMemoryReceiptView, DeskError> {
    let note = parse_memory_note(&value["note"], expected_bot_id)?;
    let memory_generation = value["memoryGeneration"]
        .as_i64()
        .ok_or_else(|| DeskError::Protocol("invalid_memory_receipt:missing_generation".into()))?;
    Ok(BotMemoryReceiptView {
        note,
        memory_generation,
    })
}

pub fn is_memory_conflict_error(err: &DeskError) -> bool {
    matches!(err, DeskError::HttpStatus { status: 409, .. })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotResultChecklistItemView {
    pub item_id: String,
    pub checked: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotResultChecklistView {
    pub bot_id: String,
    pub block_id: String,
    pub conversation_id: Option<String>,
    pub items: Vec<BotResultChecklistItemView>,
    pub is_run_done_truth: bool,
    pub creates_approval: bool,
}

pub fn parse_bot_result_checklist_value(
    value: &Value,
    expected_bot_id: &str,
    expected_block_id: &str,
) -> Result<BotResultChecklistView, DeskError> {
    let invalid = |msg: &str| DeskError::Protocol(format!("invalid_checklist:{msg}"));
    let bot_id = value["botId"]
        .as_str()
        .ok_or_else(|| invalid("missing_bot_id"))?;
    let block_id = value["blockId"]
        .as_str()
        .ok_or_else(|| invalid("missing_block_id"))?;
    if bot_id != expected_bot_id || block_id != expected_block_id {
        return Err(invalid("target_mismatch"));
    }
    if value.get("isRunDoneTruth").and_then(Value::as_bool) != Some(false) {
        return Err(invalid("must_not_claim_run_done"));
    }
    if value.get("createsApproval").and_then(Value::as_bool) != Some(false) {
        return Err(invalid("must_not_create_approval"));
    }
    let items = value["items"]
        .as_array()
        .ok_or_else(|| invalid("missing_items"))?
        .iter()
        .map(|it| {
            Ok(BotResultChecklistItemView {
                item_id: it["itemId"]
                    .as_str()
                    .ok_or_else(|| invalid("missing_item_id"))?
                    .to_string(),
                checked: it["checked"]
                    .as_bool()
                    .ok_or_else(|| invalid("missing_checked"))?,
                updated_at: it["updatedAt"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect::<Result<Vec<_>, DeskError>>()?;
    Ok(BotResultChecklistView {
        bot_id: bot_id.to_string(),
        block_id: block_id.to_string(),
        conversation_id: value["conversationId"].as_str().map(ToString::to_string),
        items,
        is_run_done_truth: false,
        creates_approval: false,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMaterialItemView {
    pub material_id: String,
    pub project_id: String,
    pub rel_path: String,
    pub title: String,
    pub kind: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub excerpt: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMaterialsListView {
    pub project_id: String,
    pub items: Vec<ProjectMaterialItemView>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMaterialDetailView {
    pub item: ProjectMaterialItemView,
    pub preview_available: bool,
    pub content: Option<String>,
}

fn parse_material_item(
    raw: &Value,
    expected_project_id: &str,
) -> Result<ProjectMaterialItemView, DeskError> {
    let invalid = |msg: &str| DeskError::Protocol(format!("invalid_material:{msg}"));
    let project_id = raw["projectId"]
        .as_str()
        .ok_or_else(|| invalid("missing_project_id"))?;
    if project_id != expected_project_id {
        return Err(invalid("project_id_mismatch"));
    }
    let material_id = raw["materialId"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| invalid("missing_material_id"))?;
    let kind = raw["kind"].as_str().unwrap_or("other").to_string();
    Ok(ProjectMaterialItemView {
        material_id: material_id.to_string(),
        project_id: project_id.to_string(),
        rel_path: raw["relPath"].as_str().unwrap_or_default().to_string(),
        title: raw["title"].as_str().unwrap_or_default().to_string(),
        kind,
        size_bytes: raw["sizeBytes"].as_u64().unwrap_or(0),
        sha256: raw["sha256"].as_str().unwrap_or_default().to_string(),
        excerpt: raw["excerpt"].as_str().unwrap_or_default().to_string(),
        truncated: raw["truncated"].as_bool().unwrap_or(false),
    })
}

pub fn parse_project_materials_list_value(
    value: &Value,
    expected_project_id: &str,
) -> Result<ProjectMaterialsListView, DeskError> {
    let project_id = value["projectId"]
        .as_str()
        .ok_or_else(|| DeskError::Protocol("invalid_materials:missing_project_id".into()))?;
    if project_id != expected_project_id {
        return Err(DeskError::Protocol(
            "invalid_materials:project_id_mismatch".into(),
        ));
    }
    let arr = value["items"]
        .as_array()
        .ok_or_else(|| DeskError::Protocol("invalid_materials:missing_items".into()))?;
    let mut items = Vec::with_capacity(arr.len());
    for raw in arr {
        items.push(parse_material_item(raw, expected_project_id)?);
    }
    Ok(ProjectMaterialsListView {
        project_id: project_id.to_string(),
        items,
        truncated: value["truncated"].as_bool().unwrap_or(false),
    })
}

pub fn parse_project_material_detail_value(
    value: &Value,
    expected_project_id: &str,
    expected_material_id: &str,
) -> Result<ProjectMaterialDetailView, DeskError> {
    let item = parse_material_item(value, expected_project_id)?;
    if item.material_id != expected_material_id {
        return Err(DeskError::Protocol(
            "invalid_material:material_id_mismatch".into(),
        ));
    }
    Ok(ProjectMaterialDetailView {
        item,
        preview_available: value["previewAvailable"].as_bool().unwrap_or(false),
        content: value["content"].as_str().map(ToString::to_string),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessSourceKind {
    Ledger,
    Session,
    Bot,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessObservedAt {
    Iso(String),
    Epoch(i64),
    None,
}

impl HarnessObservedAt {
    pub fn display_label(&self) -> String {
        match self {
            Self::Iso(s) => s.clone(),
            Self::Epoch(ms) => ms.to_string(),
            Self::None => "미확인".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessRunView {
    pub run_id: String,
    pub project_id: String,
    pub provider: String,
    pub state: String,
    pub connected: bool,
    pub read_only: bool,
    pub last_observed_at: HarnessObservedAt,
    pub source_kind: HarnessSourceKind,
    pub card_key: Option<String>,
    pub origin: Option<String>,
    pub desired: Option<String>,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub bot_id: Option<String>,
    pub domain: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessProgressListView {
    pub schema: u32,
    pub generated_at: String,
    pub managed_run_count: usize,
    pub runs: Vec<HarnessRunView>,
}

pub fn parse_harness_run_value(raw: &Value) -> Result<HarnessRunView, DeskError> {
    let invalid = |msg: &str| DeskError::Protocol(format!("invalid_harness_run:{msg}"));
    let run_id = raw["runId"]
        .as_str()
        .ok_or_else(|| invalid("missing_run_id"))?;
    let last_observed_at = match raw.get("lastObservedAt") {
        Some(Value::String(s)) if !s.trim().is_empty() => HarnessObservedAt::Iso(s.clone()),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(HarnessObservedAt::Epoch)
            .unwrap_or(HarnessObservedAt::None),
        _ => HarnessObservedAt::None,
    };
    let card_key = raw["cardKey"].as_str().map(ToString::to_string);
    let origin = raw["origin"].as_str().map(ToString::to_string);
    let desired = raw["desired"].as_str().map(ToString::to_string);
    let session_id = raw["sessionId"].as_str().map(ToString::to_string);
    let model = raw["model"].as_str().map(ToString::to_string);
    let bot_id = raw["botId"].as_str().map(ToString::to_string);
    let domain = raw["domain"].as_str().map(ToString::to_string);
    let source_kind = if card_key.is_some() || origin.is_some() || desired.is_some() {
        HarnessSourceKind::Ledger
    } else if session_id.is_some() {
        HarnessSourceKind::Session
    } else if bot_id.is_some() {
        HarnessSourceKind::Bot
    } else {
        HarnessSourceKind::Unknown
    };
    Ok(HarnessRunView {
        run_id: run_id.to_string(),
        project_id: raw["projectId"].as_str().unwrap_or_default().to_string(),
        provider: raw["provider"].as_str().unwrap_or_default().to_string(),
        state: raw["state"].as_str().unwrap_or_default().to_string(),
        connected: raw["connected"].as_bool().unwrap_or(false),
        read_only: raw["readOnly"].as_bool().unwrap_or(true),
        last_observed_at,
        source_kind,
        card_key,
        origin,
        desired,
        session_id,
        model,
        bot_id,
        domain,
    })
}

pub fn parse_harness_progress_list_value(
    value: &Value,
) -> Result<HarnessProgressListView, DeskError> {
    let schema = value["schema"].as_u64().unwrap_or(0) as u32;
    if schema != 1 {
        return Err(DeskError::Protocol(
            "invalid_harness_progress:unsupported_schema".into(),
        ));
    }
    let arr = value["runs"]
        .as_array()
        .ok_or_else(|| DeskError::Protocol("invalid_harness_progress:missing_runs".into()))?;
    let mut runs = Vec::with_capacity(arr.len());
    for raw in arr {
        runs.push(parse_harness_run_value(raw)?);
    }
    let managed_run_count = value["summary"]["managedRunCount"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or(runs.len());
    Ok(HarnessProgressListView {
        schema,
        generated_at: value["generatedAt"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        managed_run_count,
        runs,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalActionDecision {
    pub approval_id: String,
    pub canonical_payload_sha256: String,
    pub permission_version: i64,
    pub effect_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalActionView {
    pub action_id: String,
    pub approval_id: Option<String>,
    pub state: String,
    pub action_kind: String,
    pub connection_id: String,
    pub service_kind: String,
    pub target_ref: String,
    pub canonical_payload_sha256: String,
    pub permission_version: i64,
    pub effect_id: String,
    pub device_scope: String,
    pub approved_at: Option<i64>,
    pub outcome_code: Option<String>,
    pub external_ref: Option<String>,
    pub external_link: Option<String>,
    pub expires_at: i64,
}

impl PersonalActionView {
    pub fn can_execute(&self) -> bool {
        self.state == "pending_approval" && self.approved_at.is_some() && self.approval_id.is_some()
    }

    pub fn requires_reconcile(&self) -> bool {
        self.state == "outcome_uncertain"
    }

    pub fn decision(&self) -> Option<PersonalActionDecision> {
        let approval_id = self.approval_id.clone()?;
        if approval_id.trim().is_empty()
            || self.canonical_payload_sha256.trim().is_empty()
            || self.effect_id.trim().is_empty()
        {
            return None;
        }
        Some(PersonalActionDecision {
            approval_id,
            canonical_payload_sha256: self.canonical_payload_sha256.clone(),
            permission_version: self.permission_version,
            effect_id: self.effect_id.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalActionOutcomeView {
    pub ok: bool,
    pub reconciled: Option<bool>,
    pub reconcile_required: bool,
    pub http_status: u16,
    pub state: String,
    pub action_id: String,
    pub effect_id: String,
    pub external_ref: Option<String>,
    pub external_link: Option<String>,
    pub outcome_code: Option<String>,
    pub action: PersonalActionView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalActionAuditEntry {
    pub audit_id: String,
    pub action_id: String,
    pub event_kind: String,
    pub actor: String,
    pub recorded_at: i64,
    pub outcome: String,
    pub outcome_code: String,
    pub external_ref: Option<String>,
}

pub fn parse_personal_action_value(raw: &Value) -> Result<PersonalActionView, DeskError> {
    let invalid = |msg: &str| DeskError::Protocol(format!("invalid_personal_action:{msg}"));
    let action_id = raw["actionId"]
        .as_str()
        .filter(|id| is_valid_personal_action_id(id))
        .ok_or_else(|| invalid("invalid_action_id"))?;
    Ok(PersonalActionView {
        action_id: action_id.to_string(),
        approval_id: raw["approvalId"].as_str().map(ToString::to_string),
        state: raw["state"].as_str().unwrap_or_default().to_string(),
        action_kind: raw["actionKind"].as_str().unwrap_or_default().to_string(),
        connection_id: raw["connectionId"].as_str().unwrap_or_default().to_string(),
        service_kind: raw["serviceKind"].as_str().unwrap_or_default().to_string(),
        target_ref: raw["targetRef"].as_str().unwrap_or_default().to_string(),
        canonical_payload_sha256: raw["canonicalPayloadSha256"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        permission_version: raw["permissionVersion"].as_i64().unwrap_or(0),
        effect_id: raw["effectId"].as_str().unwrap_or_default().to_string(),
        device_scope: raw["deviceScope"].as_str().unwrap_or_default().to_string(),
        approved_at: raw["approvedAt"].as_i64(),
        outcome_code: raw["outcomeCode"].as_str().map(ToString::to_string),
        external_ref: raw["externalRef"].as_str().map(ToString::to_string),
        external_link: raw["externalLink"].as_str().map(ToString::to_string),
        expires_at: raw["expiresAt"].as_i64().unwrap_or(0),
    })
}

pub fn decode_personal_action_http_result(
    status: u16,
    body_text: &str,
    is_reconcile: bool,
) -> Result<PersonalActionOutcomeView, DeskError> {
    let parsed: Option<Value> = serde_json::from_str(body_text).ok();
    let structured_allowed = (200..300).contains(&status) || status == 502 || status == 503;
    if structured_allowed
        && let Some(raw) = parsed
        && raw.get("action").is_some()
        && raw.get("state").is_some()
    {
        let action = parse_personal_action_value(&raw["action"])?;
        let ok = raw["ok"].as_bool().unwrap_or(false);
        let reconciled = is_reconcile.then(|| raw["reconciled"].as_bool().unwrap_or(false));
        let reconcile_required = raw["reconcileRequired"]
            .as_bool()
            .unwrap_or(action.state == "outcome_uncertain");
        return Ok(PersonalActionOutcomeView {
            ok,
            reconciled,
            reconcile_required,
            http_status: status,
            state: raw["state"].as_str().unwrap_or(&action.state).to_string(),
            action_id: raw["actionId"]
                .as_str()
                .unwrap_or(&action.action_id)
                .to_string(),
            effect_id: raw["effectId"]
                .as_str()
                .unwrap_or(&action.effect_id)
                .to_string(),
            external_ref: raw["externalRef"].as_str().map(ToString::to_string),
            external_link: raw["externalLink"].as_str().map(ToString::to_string),
            outcome_code: raw["outcomeCode"].as_str().map(ToString::to_string),
            action,
        });
    }
    Err(DeskError::HttpStatus {
        status,
        message: body_text.to_string(),
    })
}

pub fn parse_personal_action_audit_value(
    value: &Value,
) -> Result<Vec<PersonalActionAuditEntry>, DeskError> {
    let arr = value["audit"]
        .as_array()
        .ok_or_else(|| DeskError::Protocol("invalid_personal_audit:missing_audit".into()))?;
    let mut entries = Vec::with_capacity(arr.len());
    for raw in arr {
        entries.push(PersonalActionAuditEntry {
            audit_id: raw["auditId"].as_str().unwrap_or_default().to_string(),
            action_id: raw["actionId"].as_str().unwrap_or_default().to_string(),
            event_kind: raw["eventKind"].as_str().unwrap_or_default().to_string(),
            actor: raw["actor"].as_str().unwrap_or_default().to_string(),
            recorded_at: raw["recordedAt"].as_i64().unwrap_or(0),
            outcome: raw["outcome"].as_str().unwrap_or_default().to_string(),
            outcome_code: raw["outcomeCode"].as_str().unwrap_or_default().to_string(),
            external_ref: raw["externalRef"].as_str().map(ToString::to_string),
        });
    }
    Ok(entries)
}

impl DeskClient {
    async fn parity_bot_json(
        &self,
        method: Method,
        bot_id: &str,
        tail: &str,
        body: Option<&Value>,
    ) -> Result<Value, DeskError> {
        if !is_valid_safe_route_id(bot_id) {
            return Err(DeskError::InvalidConfig("invalid bot_id".into()));
        }
        let url = self.bot_scoped_url(bot_id, Some(tail))?;
        let mut req = self
            .authorized_request(method, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store");
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(resp).await
    }

    pub async fn get_bot_dashboard(&self, bot_id: &str) -> Result<BotDashboardView, DeskError> {
        let raw = self
            .parity_bot_json(Method::GET, bot_id, "dashboard", None)
            .await?;
        parse_bot_dashboard_value(raw, bot_id)
    }

    pub async fn get_bot_dashboard_diagnostics(&self, bot_id: &str) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::GET, bot_id, "dashboard/diagnostics", None)
            .await
    }

    pub async fn apply_bot_dashboard_starter(
        &self,
        bot_id: &str,
        question_id: Option<&str>,
        prompt: Option<&str>,
        current_draft: &str,
        mode: &str,
        explicit_replace: bool,
    ) -> Result<Value, DeskError> {
        let mut body = json!({
            "currentDraft": current_draft,
            "mode": mode,
            "explicitReplace": explicit_replace,
        });
        if let Some(qid) = question_id {
            body["questionId"] = json!(qid);
        }
        if let Some(p) = prompt {
            body["prompt"] = json!(p);
        }
        self.parity_bot_json(Method::POST, bot_id, "dashboard/starter-draft", Some(&body))
            .await
    }

    pub async fn preview_bot_dashboard(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::POST, bot_id, "dashboard/preview", Some(body))
            .await
    }

    pub async fn confirm_bot_dashboard(
        &self,
        bot_id: &str,
        preview_sha256: &str,
        request_id: Option<&str>,
        milestones: Option<&Value>,
    ) -> Result<Value, DeskError> {
        if preview_sha256.trim().is_empty() {
            return Err(DeskError::InvalidConfig("preview_sha256 required".into()));
        }
        let mut body = json!({
            "confirm": true,
            "previewSha256": preview_sha256,
        });
        if let Some(rid) = request_id {
            body["requestId"] = json!(rid);
        }
        if let Some(ms) = milestones {
            body["milestones"] = ms.clone();
        }
        self.parity_bot_json(Method::POST, bot_id, "dashboard/confirm", Some(&body))
            .await
    }

    pub async fn record_bot_dashboard_metrics(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::POST, bot_id, "dashboard/metrics", Some(body))
            .await
    }

    pub async fn update_bot_dashboard_decisions(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::POST, bot_id, "dashboard/decisions", Some(body))
            .await
    }

    pub async fn delete_bot_dashboard(&self, bot_id: &str) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::POST, bot_id, "dashboard/delete", Some(&json!({})))
            .await
    }

    pub async fn restore_bot_dashboard(&self, bot_id: &str) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::POST, bot_id, "dashboard/restore", Some(&json!({})))
            .await
    }

    pub async fn revoke_bot_dashboard(&self, bot_id: &str) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::POST, bot_id, "dashboard/revoke", Some(&json!({})))
            .await
    }

    pub async fn list_bot_memory(
        &self,
        bot_id: &str,
        include_inactive: bool,
    ) -> Result<BotMemoryListView, DeskError> {
        let mut url = self.bot_scoped_url(bot_id, Some("memory"))?;
        if include_inactive {
            url.query_pairs_mut().append_pair("includeInactive", "true");
        }
        let resp = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let raw: Value = decode_json_response(resp).await?;
        parse_bot_memory_list_value(&raw, bot_id)
    }

    pub async fn get_bot_memory_pack(
        &self,
        bot_id: &str,
        token_cap: Option<u64>,
        scope_ref: Option<&str>,
    ) -> Result<Value, DeskError> {
        let mut url = self.bot_scoped_url(bot_id, Some("memory/pack"))?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(cap) = token_cap {
                pairs.append_pair("tokenCap", &cap.to_string());
            }
            if let Some(scope) = scope_ref.filter(|s| !s.trim().is_empty()) {
                pairs.append_pair("scopeRef", scope.trim());
            }
        }
        let resp = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(resp).await
    }

    pub async fn create_bot_memory(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<BotMemoryReceiptView, DeskError> {
        let raw = self
            .parity_bot_json(Method::POST, bot_id, "memory", Some(body))
            .await?;
        parse_bot_memory_receipt_value(&raw, bot_id)
    }

    pub async fn propose_bot_memory(&self, bot_id: &str, body: &Value) -> Result<Value, DeskError> {
        self.parity_bot_json(Method::POST, bot_id, "memory/propose", Some(body))
            .await
    }

    pub async fn update_bot_memory(
        &self,
        bot_id: &str,
        note_id: &str,
        body: &Value,
    ) -> Result<BotMemoryReceiptView, DeskError> {
        if !is_valid_safe_route_id(note_id) {
            return Err(DeskError::InvalidConfig("invalid note_id".into()));
        }
        let tail = format!("memory/{}", encode_path_segment(note_id));
        let raw = self
            .parity_bot_json(Method::PATCH, bot_id, &tail, Some(body))
            .await?;
        parse_bot_memory_receipt_value(&raw, bot_id)
    }

    pub async fn approve_bot_memory(
        &self,
        bot_id: &str,
        note_id: &str,
        body: &Value,
    ) -> Result<BotMemoryReceiptView, DeskError> {
        if !is_valid_safe_route_id(note_id) {
            return Err(DeskError::InvalidConfig("invalid note_id".into()));
        }
        let tail = format!("memory/{}/approve", encode_path_segment(note_id));
        let raw = self
            .parity_bot_json(Method::POST, bot_id, &tail, Some(body))
            .await?;
        parse_bot_memory_receipt_value(&raw, bot_id)
    }

    pub async fn forget_bot_memory(
        &self,
        bot_id: &str,
        note_id: &str,
        expected_rev: i64,
    ) -> Result<Value, DeskError> {
        if !is_valid_safe_route_id(note_id) {
            return Err(DeskError::InvalidConfig("invalid note_id".into()));
        }
        let tail = format!("memory/{}", encode_path_segment(note_id));
        let mut url = self.bot_scoped_url(bot_id, Some(&tail))?;
        url.query_pairs_mut()
            .append_pair("expectedRev", &expected_rev.to_string());
        let resp = self
            .authorized_request(Method::DELETE, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(resp).await
    }

    pub async fn expire_bot_memory(
        &self,
        bot_id: &str,
        now_ms: Option<i64>,
    ) -> Result<Value, DeskError> {
        let mut body = json!({});
        if let Some(ms) = now_ms {
            body["nowMs"] = json!(ms);
        }
        self.parity_bot_json(Method::POST, bot_id, "memory/expire", Some(&body))
            .await
    }

    pub async fn get_bot_result_checklist(
        &self,
        bot_id: &str,
        block_id: &str,
    ) -> Result<BotResultChecklistView, DeskError> {
        if !is_valid_checklist_id(block_id) {
            return Err(DeskError::InvalidConfig("invalid block_id".into()));
        }
        let tail = format!("result-checklists/{}", encode_path_segment(block_id));
        let raw = self
            .parity_bot_json(Method::GET, bot_id, &tail, None)
            .await?;
        parse_bot_result_checklist_value(&raw, bot_id, block_id)
    }

    pub async fn patch_bot_result_checklist_item(
        &self,
        bot_id: &str,
        block_id: &str,
        item_id: &str,
        checked: bool,
        conversation_id: Option<&str>,
    ) -> Result<BotResultChecklistView, DeskError> {
        if !is_valid_checklist_id(block_id) || !is_valid_checklist_id(item_id) {
            return Err(DeskError::InvalidConfig("invalid checklist id".into()));
        }
        let tail = format!(
            "result-checklists/{}/items/{}",
            encode_path_segment(block_id),
            encode_path_segment(item_id)
        );
        let mut body = json!({ "checked": checked });
        if let Some(cid) = conversation_id.filter(|s| !s.trim().is_empty()) {
            body["conversationId"] = json!(cid);
        }
        let raw = self
            .parity_bot_json(Method::PATCH, bot_id, &tail, Some(&body))
            .await?;
        parse_bot_result_checklist_value(&raw, bot_id, block_id)
    }

    pub async fn list_project_materials(
        &self,
        project_id: &str,
        query: Option<&str>,
        limit: Option<u32>,
    ) -> Result<ProjectMaterialsListView, DeskError> {
        if !is_valid_safe_route_id(project_id) {
            return Err(DeskError::InvalidConfig("invalid project_id".into()));
        }
        let path = format!("api/projects/{}/materials", encode_path_segment(project_id));
        let mut url = self.config().http_url(&path)?;
        let clamped_limit = limit
            .unwrap_or(DEFAULT_PROJECT_MATERIALS_LIMIT)
            .clamp(1, MAX_PROJECT_MATERIALS_LIMIT);
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("limit", &clamped_limit.to_string());
            if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("q", q);
            }
        }
        let resp = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let raw: Value = decode_json_response(resp).await?;
        parse_project_materials_list_value(&raw, project_id)
    }

    pub async fn get_project_material(
        &self,
        project_id: &str,
        material_id: &str,
        for_send: bool,
    ) -> Result<ProjectMaterialDetailView, DeskError> {
        if !is_valid_safe_route_id(project_id) || material_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig("invalid material target".into()));
        }
        let path = format!(
            "api/projects/{}/materials/{}",
            encode_path_segment(project_id),
            encode_path_segment(material_id)
        );
        let mut url = self.config().http_url(&path)?;
        if for_send {
            url.query_pairs_mut().append_pair("forSend", "true");
        }
        let resp = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let raw: Value = decode_json_response(resp).await?;
        parse_project_material_detail_value(&raw, project_id, material_id)
    }

    pub async fn list_harness_progress(
        &self,
        project_id: Option<&str>,
        provider: Option<&str>,
    ) -> Result<HarnessProgressListView, DeskError> {
        let mut url = self.config().http_url("api/harness-progress")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("projectId", pid);
            }
            if let Some(prov) = provider.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("provider", prov);
            }
        }
        let resp = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let raw: Value = decode_json_response(resp).await?;
        parse_harness_progress_list_value(&raw)
    }

    pub async fn get_harness_progress(&self, run_id: &str) -> Result<HarnessRunView, DeskError> {
        if !is_valid_safe_route_id(run_id) {
            return Err(DeskError::InvalidConfig("invalid run_id".into()));
        }
        let path = format!("api/harness-progress/{}", encode_path_segment(run_id));
        let url = self.config().http_url(&path)?;
        let resp = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let raw: Value = decode_json_response(resp).await?;
        parse_harness_run_value(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_receipts_match_server() {
        let empty = json!({
            "botId": "bot-1",
            "state": "empty",
            "confirmedVersion": 0,
            "goal": "",
            "milestones": [],
            "metrics": [{
                "metricId": "m-zero",
                "label": "완료 수",
                "value": 0,
                "valueState": "known",
                "isZero": true,
                "unit": "건",
                "freshness": "fresh",
                "stale": false
            }, {
                "metricId": "m-unknown",
                "label": "지연",
                "value": null,
                "valueState": "unknown",
                "isZero": false,
                "unit": "ms",
                "freshness": "unknown",
                "stale": false
            }],
            "decisionItems": [],
            "pendingApprovalsCount": 1,
            "staleAfterSec": 60,
            "freshness": "fresh",
            "stale": false,
            "starterQuestions": [{
                "questionId": "q1",
                "label": "요약",
                "prompt": "오늘 요약해줘",
                "autoSend": false
            }],
            "codingComplete": false
        });
        let parsed = parse_bot_dashboard_value(empty, "bot-1").unwrap();
        assert_eq!(parsed.state, DashboardStateKind::Empty);
        assert_eq!(parsed.metrics.len(), 2);
        assert_eq!(parsed.metrics[0].value, Some(0.0));
        assert!(parsed.metrics[0].is_zero);
        assert_eq!(parsed.metrics[1].value, None);
        assert!(!parsed.metrics[1].is_zero);
        assert_eq!(parsed.starter_questions.len(), 1);

        let deleted = json!({
            "botId": "bot-1",
            "state": "deleted",
            "confirmedVersion": 2,
            "deletedAt": 1700000000000i64,
            "canRestore": true,
            "codingComplete": false,
            "starterQuestions": []
        });
        let del_parsed = parse_bot_dashboard_value(deleted, "bot-1").unwrap();
        assert_eq!(del_parsed.state, DashboardStateKind::Deleted);
        assert!(del_parsed.can_restore);

        let bad = json!({
            "botId": "bot-1",
            "state": "empty",
            "confirmedVersion": 0,
            "codingComplete": true
        });
        assert!(parse_bot_dashboard_value(bad, "bot-1").is_err());

        let revoked = DeskError::HttpStatus {
            status: 410,
            message: r#"{"error":{"code":"dashboard_revoked"}}"#.to_string(),
        };
        assert!(is_dashboard_revoked_error(&revoked));
    }

    #[test]
    fn memory_revision_conflict_preserves_draft() {
        let err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_rev_conflict"}}"#.to_string(),
        };
        assert!(is_memory_conflict_error(&err));
        let receipt = json!({
            "note": {
                "botId": "bot-1",
                "noteId": "n1",
                "rev": 3,
                "title": "제목",
                "body": "본문",
                "bodySha256": "abc",
                "provenance": "owner",
                "status": "active",
                "pinned": true,
                "priority": 10,
                "updatedAt": 1700000000000i64
            },
            "memoryGeneration": 7
        });
        let parsed = parse_bot_memory_receipt_value(&receipt, "bot-1").unwrap();
        assert_eq!(parsed.note.rev, 3);
        assert_eq!(parsed.memory_generation, 7);
    }

    #[test]
    fn checklist_patch_never_creates_approval() {
        let ok = json!({
            "botId": "bot-1",
            "blockId": "blk-1",
            "conversationId": "conv-1",
            "items": [{ "itemId": "i-1", "checked": true, "updatedAt": "2026-12-22T00:00:00Z" }],
            "isRunDoneTruth": false,
            "createsApproval": false
        });
        let parsed = parse_bot_result_checklist_value(&ok, "bot-1", "blk-1").unwrap();
        assert!(!parsed.is_run_done_truth);
        assert!(!parsed.creates_approval);
        assert!(parsed.items[0].checked);

        let mut bad = ok;
        bad["createsApproval"] = json!(true);
        assert!(parse_bot_result_checklist_value(&bad, "bot-1", "blk-1").is_err());
    }

    #[test]
    fn materials_revalidate_before_send() {
        let detail = json!({
            "materialId": "mat-1",
            "projectId": "proj-1",
            "relPath": "docs/spec.md",
            "title": "명세",
            "kind": "document",
            "sizeBytes": 120,
            "sha256": "deadbeef",
            "excerpt": "요약",
            "truncated": false,
            "previewAvailable": true,
            "content": "전체 내용"
        });
        let parsed = parse_project_material_detail_value(&detail, "proj-1", "mat-1").unwrap();
        assert!(parsed.preview_available);
        assert_eq!(parsed.content.as_deref(), Some("전체 내용"));
        assert!(parse_project_material_detail_value(&detail, "other", "mat-1").is_err());
    }

    #[test]
    fn uncertain_execution_requires_reconcile() {
        let body = json!({
            "ok": false,
            "reconcileRequired": true,
            "state": "outcome_uncertain",
            "actionId": "act_1",
            "effectId": "eff_1",
            "outcomeCode": "provider_timeout",
            "action": {
                "actionId": "act_1",
                "approvalId": "apr_1",
                "state": "outcome_uncertain",
                "actionKind": "mail.send",
                "connectionId": "conn_1",
                "serviceKind": "gmail",
                "targetRef": "a@example.com",
                "canonicalPayloadSha256": "hash1",
                "permissionVersion": 2,
                "effectId": "eff_1",
                "deviceScope": "owner_devices",
                "approvedAt": 100,
                "expiresAt": 999
            }
        });
        let outcome = decode_personal_action_http_result(502, &body.to_string(), false).unwrap();
        assert!(!outcome.ok);
        assert!(outcome.reconcile_required);
        assert_eq!(outcome.http_status, 502);
        assert!(outcome.action.requires_reconcile());
        assert!(!outcome.action.can_execute());
    }

    #[test]
    fn harness_decodes_all_three_sources() {
        let payload = json!({
            "schema": 1,
            "generatedAt": "2026-12-22T00:00:00Z",
            "summary": { "managedRunCount": 3 },
            "runs": [
                {
                    "schema": 1,
                    "runId": "r1",
                    "projectId": "p1",
                    "provider": "claude",
                    "state": "WORKING",
                    "connected": true,
                    "readOnly": false,
                    "lastObservedAt": "2026-12-22T00:00:00Z",
                    "cardKey": "c1",
                    "origin": "af",
                    "desired": "running"
                },
                {
                    "schema": 1,
                    "runId": "r2",
                    "projectId": "p1",
                    "provider": "codex",
                    "state": "idle",
                    "connected": true,
                    "readOnly": true,
                    "lastObservedAt": 1700000000000i64,
                    "sessionId": "s1",
                    "model": "gpt"
                },
                {
                    "schema": 1,
                    "runId": "r3",
                    "projectId": "p1",
                    "provider": "gemini",
                    "state": "active",
                    "connected": false,
                    "readOnly": true,
                    "lastObservedAt": null,
                    "botId": "b1",
                    "domain": "qa"
                }
            ]
        });
        let parsed = parse_harness_progress_list_value(&payload).unwrap();
        assert_eq!(parsed.managed_run_count, 3);
        assert_eq!(parsed.runs[0].source_kind, HarnessSourceKind::Ledger);
        assert_eq!(
            parsed.runs[0].last_observed_at,
            HarnessObservedAt::Iso("2026-12-22T00:00:00Z".into())
        );
        assert_eq!(parsed.runs[1].source_kind, HarnessSourceKind::Session);
        assert_eq!(
            parsed.runs[1].last_observed_at,
            HarnessObservedAt::Epoch(1700000000000)
        );
        assert_eq!(parsed.runs[2].source_kind, HarnessSourceKind::Bot);
        assert_eq!(parsed.runs[2].last_observed_at, HarnessObservedAt::None);
    }

    #[test]
    fn capability_helpers_fail_closed() {
        assert!(!is_result_checklists_available(None));
        assert!(!is_project_materials_available(None));
        assert!(!is_material_ref_guard_available(None));
        assert!(!is_personal_action_available(None));
    }
}
