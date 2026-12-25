use std::collections::HashSet;

use af_redact::{MarkerStyle, is_sensitive_key, is_sensitive_key_value, redact_spans};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::migrate::{DbError, DeskDb};
use crate::validation::truncate_utf8_chars;
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

pub const MAX_SELF_IMPROVEMENT_LESSON_CHARS: usize = 300;
const MAX_PROPOSAL_CUE_CHARS: usize = 300;
const MAX_PROPOSAL_LESSON_CHARS: usize = 600;
const MAX_PROPOSAL_REMOVE_WHEN_CHARS: usize = 600;
const MAX_PROPOSAL_COMMAND_CHARS: usize = 300;
const MAX_PROPOSAL_EVIDENCE_ENTRY_CHARS: usize = 600;
const MAX_PROPOSAL_EVIDENCE_ITEMS: usize = 32;
const MAX_PROPOSAL_PAYLOAD_STRING_CHARS: usize = 1200;
const MAX_PROPOSAL_PAYLOAD_DEPTH: usize = 8;

const ALLOWED_PROPOSAL_STATUSES: &[&str] = &["draft", "proposed", "dismissed"];
const ALLOWED_IMPOSSIBLE_REASON_CATEGORIES: &[&str] =
    &["unclear_request", "verification_gap", "real_model_limit"];

#[derive(Default)]
pub struct ProposalAuditUpdate<'a> {
    pub status: Option<&'a str>,
    pub lesson: Option<&'a str>,
    pub remove_when: Option<&'a str>,
    pub actor: Option<&'a str>,
    pub cancel_reason: Option<&'a str>,
    pub reason_category: Option<&'a str>,
}

pub struct ReplayAttemptInput<'a> {
    pub replay: &'a Value,
    pub allow_same_model: bool,
    pub same_pr_flag: bool,
    pub target_pr_id: Option<&'a str>,
    pub requested_patch_round: Option<u64>,
    pub max_rounds: u64,
}
const PROMOTION_GATED_STAGES: &[&str] = &[
    "staged",
    "local",
    "team",
    "promote",
    "promoted",
    "experiment",
    "auto_attached",
    "auto_promote",
];

pub(crate) fn ensure_self_improvement_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS self_improvement_proposals (
            id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            device_class TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'proposed',
            cue TEXT NOT NULL DEFAULT '',
            lesson TEXT NOT NULL DEFAULT '',
            evidence_json TEXT NOT NULL DEFAULT '[]',
            remove_when TEXT NOT NULL DEFAULT '',
            model_observed TEXT,
            review_status TEXT NOT NULL DEFAULT 'inconclusive',
            target_path TEXT,
            suggested_command TEXT,
            source_run_ids_json TEXT NOT NULL DEFAULT '[]',
            payload_json TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (project_id, id),
            CHECK (status IN ('draft', 'proposed', 'dismissed')),
            CHECK (json_valid(evidence_json)),
            CHECK (json_valid(source_run_ids_json)),
            CHECK (json_valid(payload_json))
        );
        CREATE INDEX IF NOT EXISTS idx_self_improvement_proposals_project
            ON self_improvement_proposals (project_id, updated_at DESC);
        CREATE TABLE IF NOT EXISTS self_improvement_lessons (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            key TEXT NOT NULL,
            lesson TEXT NOT NULL,
            last_seen_at TEXT NOT NULL,
            removed_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_self_improvement_lessons_project_key
            ON self_improvement_lessons (project_id, key);
        CREATE INDEX IF NOT EXISTS idx_self_improvement_lessons_project_seen
            ON self_improvement_lessons (project_id, last_seen_at);",
    )?;

    let existing_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'self_improvement_proposals' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(sql) = existing_sql
        && !sql.contains("PRIMARY KEY (project_id, id)")
    {
        conn.execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE self_improvement_proposals_v2 (
                 id TEXT NOT NULL,
                 project_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 device_class TEXT NOT NULL,
                 status TEXT NOT NULL DEFAULT 'proposed',
                 cue TEXT NOT NULL DEFAULT '',
                 lesson TEXT NOT NULL DEFAULT '',
                 evidence_json TEXT NOT NULL DEFAULT '[]',
                 remove_when TEXT NOT NULL DEFAULT '',
                 model_observed TEXT,
                 review_status TEXT NOT NULL DEFAULT 'inconclusive',
                 target_path TEXT,
                 suggested_command TEXT,
                 source_run_ids_json TEXT NOT NULL DEFAULT '[]',
                 payload_json TEXT NOT NULL DEFAULT '{}',
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL,
                 PRIMARY KEY (project_id, id),
                 CHECK (status IN ('draft', 'proposed', 'dismissed')),
                 CHECK (json_valid(evidence_json)),
                 CHECK (json_valid(source_run_ids_json)),
                 CHECK (json_valid(payload_json))
             );
             INSERT OR REPLACE INTO self_improvement_proposals_v2
             SELECT id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                    remove_when, model_observed, review_status, target_path, suggested_command,
                    source_run_ids_json, payload_json, created_at, updated_at
             FROM self_improvement_proposals;
             DROP TABLE self_improvement_proposals;
             ALTER TABLE self_improvement_proposals_v2 RENAME TO self_improvement_proposals;
             CREATE INDEX IF NOT EXISTS idx_self_improvement_proposals_project
                 ON self_improvement_proposals (project_id, updated_at DESC);
             COMMIT;",
        )?;
    }

    Ok(())
}

pub fn validate_proposal_status_or_stage(raw: &str) -> Result<&'static str, DbError> {
    let normalized = raw.trim().to_ascii_lowercase();
    if PROMOTION_GATED_STAGES.contains(&normalized.as_str()) {
        return Err(DbError::Forbidden {
            code: "promotion_gated_by_m7_g7",
            message: format!(
                "Stage '{raw}' is blocked by M7/G7; maximum allowed stage is 'proposed'"
            ),
        });
    }
    match normalized.as_str() {
        "draft" => Ok("draft"),
        "proposed" => Ok("proposed"),
        "dismissed" => Ok("dismissed"),
        _ => Err(DbError::InvalidInput {
            code: "invalid_proposal_status",
            message: format!(
                "Proposal status must be one of {} (got '{raw}')",
                ALLOWED_PROPOSAL_STATUSES.join(", ")
            ),
        }),
    }
}

fn truncate_preserving_redacted_markers(text: &str, max_chars: usize) -> &str {
    let prefix = truncate_utf8_chars(text, max_chars);
    if prefix.len() == text.len() {
        return prefix;
    }
    let marker = "[REDACTED]";
    let cut = prefix.len();
    let lookback = cut.saturating_sub(marker.len() - 1);
    for pos in lookback..cut {
        if text.is_char_boundary(pos) && text[pos..].starts_with(marker) && pos + marker.len() > cut
        {
            return &text[..pos];
        }
    }
    prefix
}

fn sanitize_bounded_text(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_control() || ch.is_whitespace())
        .collect();
    let redacted = redact_spans(&cleaned, MarkerStyle::Static);
    truncate_preserving_redacted_markers(redacted.as_str().trim(), max_chars)
        .trim()
        .to_string()
}

fn redact_sensitive_payload_value(key: &str, value: &Value) -> Value {
    match value {
        Value::Null | Value::Bool(_) => value.clone(),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Value::String(String::new())
            } else if !is_sensitive_key_value(key, trimmed) {
                Value::String(sanitize_bounded_text(s, MAX_PROPOSAL_PAYLOAD_STRING_CHARS))
            } else {
                Value::String(MarkerStyle::Static.format(trimmed))
            }
        }
        Value::Array(items) if items.is_empty() => Value::Array(Vec::new()),
        Value::Object(map) if map.is_empty() => Value::Object(Map::new()),
        _ => Value::String(MarkerStyle::Static.format(key)),
    }
}

fn sanitize_json_payload(value: &Value, depth: usize) -> Value {
    if depth >= MAX_PROPOSAL_PAYLOAD_DEPTH {
        return Value::Null;
    }
    match value {
        Value::String(s) => {
            Value::String(sanitize_bounded_text(s, MAX_PROPOSAL_PAYLOAD_STRING_CHARS))
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .take(MAX_PROPOSAL_EVIDENCE_ITEMS)
                .map(|item| sanitize_json_payload(item, depth + 1))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                let safe_key = sanitize_bounded_text(k, MAX_PROPOSAL_PAYLOAD_STRING_CHARS);
                let safe_val = if is_sensitive_key(k) {
                    redact_sensitive_payload_value(k, v)
                } else {
                    sanitize_json_payload(v, depth + 1)
                };
                out.insert(safe_key, safe_val);
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn sanitize_and_cap_lesson(raw: &str) -> Result<String, DbError> {
    let capped = sanitize_bounded_text(raw, MAX_SELF_IMPROVEMENT_LESSON_CHARS);
    if capped.is_empty() {
        return Err(DbError::InvalidInput {
            code: "invalid_lesson",
            message: "Lesson text must not be empty".to_string(),
        });
    }
    Ok(capped)
}

pub fn normalize_lesson_dedup_key(text: &str) -> String {
    let normalized: String = text
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("si_{}", &digest[..24])
}

fn normalize_opt_nonempty(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn resolve_review_status(
    model_observed: Option<&str>,
    requested: Option<&str>,
    provenance: Option<&str>,
) -> String {
    if provenance != Some("ledger") || normalize_opt_nonempty(model_observed).is_none() {
        return "inconclusive".to_string();
    }
    match requested
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("pending_human_review") => "pending_human_review".to_string(),
        Some("reviewed") => "reviewed".to_string(),
        Some("inconclusive") => "inconclusive".to_string(),
        _ => "pending_human_review".to_string(),
    }
}

fn has_active_approval(payload: &Value, review_status: &str, status: &str) -> bool {
    if review_status != "reviewed" || status == "dismissed" {
        return false;
    }
    if let Some(decision) = payload.get("reviewDecision").and_then(Value::as_str) {
        return decision == "approve_draft";
    }
    payload
        .get("approvedBy")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
}

fn resolve_lifecycle_phase(
    kind: &str,
    status: &str,
    payload: &Value,
    review_status: &str,
) -> &'static str {
    if status != "dismissed"
        && (payload.get("lastReplay").is_some_and(|v| v.is_object())
            || payload
                .get("replayCount")
                .and_then(Value::as_u64)
                .is_some_and(|n| n > 0)
            || has_active_approval(payload, review_status, status))
    {
        return "verification";
    }
    if kind == "observation" {
        return "observation";
    }
    "hypothesis"
}

fn decode_proposal_row(row: &rusqlite::Row<'_>) -> Result<Value, rusqlite::Error> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let kind: String = row.get(2)?;
    let device_class: String = row.get(3)?;
    let status: String = row.get(4)?;
    let cue: String = row.get(5)?;
    let lesson: String = row.get(6)?;
    let evidence_raw: String = row.get(7)?;
    let remove_when: String = row.get(8)?;
    let model_observed: Option<String> = row.get(9)?;
    let review_status: String = row.get(10)?;
    let target_path: Option<String> = row.get(11)?;
    let suggested_command: Option<String> = row.get(12)?;
    let source_run_ids_raw: String = row.get(13)?;
    let payload_raw: String = row.get(14)?;
    let created_at: String = row.get(15)?;
    let updated_at: String = row.get(16)?;

    let evidence: Value = serde_json::from_str(&evidence_raw).unwrap_or_else(|_| json!([]));
    let source_run_ids: Value =
        serde_json::from_str(&source_run_ids_raw).unwrap_or_else(|_| json!([]));
    let mut payload: Value = serde_json::from_str(&payload_raw).unwrap_or_else(|_| json!({}));
    let provenance = payload
        .get("provenance")
        .and_then(Value::as_str)
        .unwrap_or("client")
        .to_string();
    let effective_review_status = resolve_review_status(
        model_observed.as_deref(),
        Some(&review_status),
        Some(&provenance),
    );
    let lifecycle_phase =
        resolve_lifecycle_phase(&kind, &status, &payload, &effective_review_status);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("lifecyclePhase".to_string(), json!(lifecycle_phase));
        obj.insert("reviewStatus".to_string(), json!(effective_review_status));
    }
    let report_count = payload
        .get("reportCount")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let approved_by = if has_active_approval(&payload, &effective_review_status, &status) {
        payload.get("approvedBy").cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let reviewed_by = if effective_review_status == "reviewed" {
        payload.get("reviewedBy").cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let reviewed_at = if effective_review_status == "reviewed" {
        payload.get("reviewedAt").cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let dismissed_by = payload.get("dismissedBy").cloned().unwrap_or(Value::Null);
    let dismissed_at = payload.get("dismissedAt").cloned().unwrap_or(Value::Null);
    let cancel_reason = payload.get("cancelReason").cloned().unwrap_or(Value::Null);

    Ok(json!({
        "id": id,
        "projectId": project_id,
        "kind": kind,
        "deviceClass": device_class,
        "status": status,
        "lifecyclePhase": lifecycle_phase,
        "autoDeployBlocked": true,
        "maxAllowedStage": "proposed",
        "provenance": provenance,
        "cue": cue,
        "lesson": lesson,
        "evidence": evidence,
        "removeWhen": remove_when,
        "modelObserved": model_observed,
        "reviewStatus": effective_review_status,
        "reportCount": report_count,
        "approvedBy": approved_by,
        "reviewedBy": reviewed_by,
        "reviewedAt": reviewed_at,
        "dismissedBy": dismissed_by,
        "dismissedAt": dismissed_at,
        "cancelReason": cancel_reason,
        "targetPath": target_path,
        "suggestedCommand": suggested_command,
        "sourceRunIds": source_run_ids,
        "payload": payload,
        "createdAt": created_at,
        "updatedAt": updated_at,
    }))
}

fn push_unique_bounded(items: &mut Vec<String>, candidate: String, limit: usize) {
    if !candidate.is_empty() && items.len() < limit && !items.contains(&candidate) {
        items.push(candidate);
    }
}

fn extract_sanitized_evidence_array(proposal: &Value) -> Value {
    let mut deduped: Vec<String> = Vec::new();
    if let Some(arr) = proposal.get("evidenceHistory").and_then(Value::as_array) {
        for raw in arr.iter().filter_map(Value::as_str) {
            let clean = sanitize_bounded_text(raw, MAX_PROPOSAL_EVIDENCE_ENTRY_CHARS);
            push_unique_bounded(&mut deduped, clean, MAX_PROPOSAL_EVIDENCE_ITEMS);
        }
    } else if let Some(arr) = proposal.get("evidence").and_then(Value::as_array) {
        for raw in arr.iter().filter_map(Value::as_str) {
            let clean = sanitize_bounded_text(raw, MAX_PROPOSAL_EVIDENCE_ENTRY_CHARS);
            push_unique_bounded(&mut deduped, clean, MAX_PROPOSAL_EVIDENCE_ITEMS);
        }
    } else if let Some(text) = proposal.get("evidence").and_then(Value::as_str) {
        let clean = sanitize_bounded_text(text, MAX_PROPOSAL_EVIDENCE_ENTRY_CHARS);
        push_unique_bounded(&mut deduped, clean, MAX_PROPOSAL_EVIDENCE_ITEMS);
    }
    Value::Array(deduped.into_iter().map(Value::String).collect())
}

fn extract_source_run_ids(proposal: &Value) -> Value {
    if let Some(arr) = proposal.get("sourceRunIds").and_then(Value::as_array) {
        let mut deduped: Vec<String> = Vec::new();
        for raw in arr.iter().filter_map(Value::as_str) {
            let clean = sanitize_bounded_text(raw, 128);
            push_unique_bounded(&mut deduped, clean, 64);
        }
        return Value::Array(deduped.into_iter().map(Value::String).collect());
    }
    json!([])
}

fn decode_lesson_row(
    id: String,
    project_id: String,
    key: String,
    raw_lesson: String,
    last_seen_at: String,
) -> Value {
    let parsed = serde_json::from_str::<Value>(&raw_lesson).ok();
    let (
        text,
        source_ref,
        source_refs,
        created_at,
        occurrence_count,
        occurrence_count_lower_bound,
        kind,
        rollback,
    ) = match parsed.as_ref().and_then(Value::as_object) {
        Some(obj) => {
            let created_at = obj
                .get("createdAt")
                .and_then(Value::as_str)
                .unwrap_or(&last_seen_at)
                .to_string();
            let explicit_count = obj.get("occurrenceCount").and_then(Value::as_u64);
            let distinct_created_and_last_seen = match (
                DateTime::parse_from_rfc3339(&created_at).ok(),
                DateTime::parse_from_rfc3339(&last_seen_at).ok(),
            ) {
                (Some(c), Some(l)) => c.with_timezone(&Utc) != l.with_timezone(&Utc),
                _ => created_at != last_seen_at,
            };
            let occurrence_count = match explicit_count {
                Some(count) => count.max(1),
                None if distinct_created_and_last_seen => 2,
                None => 1,
            };
            let lower_bound = explicit_count.is_none()
                || obj
                    .get("legacyOccurrenceCountLowerBound")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            (
                obj.get("text")
                    .or_else(|| obj.get("lesson"))
                    .and_then(Value::as_str)
                    .unwrap_or(&raw_lesson)
                    .to_string(),
                obj.get("sourceRef")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                obj.get("sourceRefs").cloned().unwrap_or_else(|| json!([])),
                created_at,
                occurrence_count,
                lower_bound,
                obj.get("kind")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                obj.get("rollback").cloned().unwrap_or(Value::Null),
            )
        }
        None => (
            raw_lesson,
            None,
            json!([]),
            last_seen_at.clone(),
            1,
            true,
            None,
            Value::Null,
        ),
    };
    json!({
        "id": id,
        "projectId": project_id,
        "key": key,
        "text": text,
        "sourceRef": source_ref,
        "sourceRefs": source_refs,
        "occurrenceCount": occurrence_count,
        "occurrenceCountLowerBound": occurrence_count_lower_bound,
        "kind": kind,
        "rollback": rollback,
        "createdAt": created_at,
        "lastSeenAt": last_seen_at,
    })
}

fn normalize_ws_lower(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn parse_string_vec_json(raw: &str) -> Vec<String> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .map(|arr| {
            arr.into_iter()
                .filter_map(|item| item.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn normalize_db_device_class(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    lower.strip_prefix("class_").unwrap_or(&lower).to_string()
}

struct MergedUniqueVec {
    items: Vec<String>,
    existing_unique_count: u64,
    newly_added_count: u64,
}

fn merge_unique_bounded_json_vec(
    existing_raw: &str,
    incoming: &[String],
    limit: usize,
) -> MergedUniqueVec {
    let mut items: Vec<String> = Vec::new();
    for existing in parse_string_vec_json(existing_raw) {
        push_unique_bounded(&mut items, existing, limit);
    }
    let existing_unique_count = items.len() as u64;
    let mut newly_added_count = 0u64;
    for candidate in incoming {
        let before = items.len();
        push_unique_bounded(&mut items, candidate.clone(), limit);
        if items.len() > before {
            newly_added_count += 1;
        }
    }
    MergedUniqueVec {
        items,
        existing_unique_count,
        newly_added_count,
    }
}

struct ExistingProposalSnapshot {
    id: String,
    kind: String,
    device_class: String,
    status: String,
    review_status: String,
    cue: String,
    lesson: String,
    remove_when: String,
    target_path: Option<String>,
    suggested_command: Option<String>,
    evidence_raw: String,
    source_run_ids_raw: String,
    payload_raw: String,
}

fn decode_existing_proposal_snapshot(
    r: &rusqlite::Row<'_>,
) -> Result<ExistingProposalSnapshot, rusqlite::Error> {
    Ok(ExistingProposalSnapshot {
        id: r.get(0)?,
        kind: r.get(1)?,
        device_class: r.get(2)?,
        status: r.get(3)?,
        review_status: r.get(4)?,
        cue: r.get(5)?,
        lesson: r.get(6)?,
        remove_when: r.get(7)?,
        target_path: r.get(8)?,
        suggested_command: r.get(9)?,
        evidence_raw: r.get(10)?,
        source_run_ids_raw: r.get(11)?,
        payload_raw: r.get(12)?,
    })
}

fn opt_trimmed_str<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn opt_trimmed_lower(val: &Value, key: &str) -> Option<String> {
    opt_trimmed_str(val, key).map(str::to_ascii_lowercase)
}

fn extract_valid_author_id(val: &Value) -> Option<&str> {
    val.as_object()
        .and_then(|obj| obj.get("authorId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "unknown" | "anonymous" | "none" | "null"
                )
        })
}

fn is_system_author_id(author: &str) -> bool {
    author.to_ascii_lowercase().starts_with("system:")
}

struct IncomingApprovalTarget<'a> {
    kind: &'a str,
    device_class: &'a str,
    cue: &'a str,
    lesson: &'a str,
    remove_when: &'a str,
    target_path: Option<&'a str>,
    suggested_command: Option<&'a str>,
    payload: &'a Value,
}

fn is_same_approval_target(
    existing: &ExistingProposalSnapshot,
    existing_payload: &Value,
    incoming: &IncomingApprovalTarget<'_>,
) -> bool {
    existing.kind == incoming.kind
        && normalize_db_device_class(&existing.device_class)
            == normalize_db_device_class(incoming.device_class)
        && existing.target_path.as_deref() == incoming.target_path
        && existing.cue == incoming.cue
        && existing.lesson == incoming.lesson
        && existing.remove_when == incoming.remove_when
        && existing.suggested_command.as_deref() == incoming.suggested_command
        && opt_trimmed_str(existing_payload, "lessonId")
            == opt_trimmed_str(incoming.payload, "lessonId")
        && opt_trimmed_lower(existing_payload, "targetSurface")
            == opt_trimmed_lower(incoming.payload, "targetSurface")
}

fn preserve_non_approval_audit_fields(
    existing: &Value,
    target: &mut Value,
    provenance: &str,
) -> bool {
    let Some(dst_obj) = target.as_object_mut() else {
        return false;
    };
    let existing_author = extract_valid_author_id(existing).map(ToString::to_string);
    let incoming_author =
        extract_valid_author_id(&Value::Object(dst_obj.clone())).map(ToString::to_string);
    let author_promoted = match existing_author {
        Some(author) => {
            dst_obj.insert("authorId".to_string(), json!(author));
            false
        }
        None => {
            if provenance == "ledger"
                && let Some(sys_author) = incoming_author.filter(|a| is_system_author_id(a))
            {
                dst_obj.insert("authorId".to_string(), json!(sys_author));
                true
            } else {
                dst_obj.remove("authorId");
                false
            }
        }
    };
    let Some(src_obj) = existing.as_object() else {
        return author_promoted;
    };
    for key in [
        "reviewHistory",
        "dismissedBy",
        "cancelledBy",
        "dismissedAt",
        "cancelReason",
        "cancellationHistory",
        "reopenedBy",
        "reopenedAt",
    ] {
        if let Some(val) = src_obj.get(key)
            && !val.is_null()
        {
            dst_obj.insert(key.to_string(), val.clone());
        }
    }
    author_promoted
}

fn preserve_approval_audit_fields(existing: &Value, target: &mut Value) {
    let Some(src_obj) = existing.as_object() else {
        return;
    };
    let Some(dst_obj) = target.as_object_mut() else {
        return;
    };
    for key in [
        "approvedBy",
        "approvedAt",
        "reviewedBy",
        "reviewedAt",
        "reviewDecision",
        "lastReview",
    ] {
        if let Some(val) = src_obj.get(key)
            && !val.is_null()
        {
            dst_obj.insert(key.to_string(), val.clone());
        }
    }
}

fn clear_approval_audit_fields(target: &mut Value) {
    let Some(dst_obj) = target.as_object_mut() else {
        return;
    };
    for key in [
        "approvedBy",
        "approvedAt",
        "reviewedBy",
        "reviewedAt",
        "reviewDecision",
        "lastReview",
    ] {
        dst_obj.remove(key);
    }
}

struct OccurrenceEventRecord {
    event_id: String,
    ts: String,
}

fn push_unique_occurrence_event(
    events: &mut Vec<OccurrenceEventRecord>,
    seen_ids: &mut HashSet<String>,
    event_id: String,
    ts: String,
) {
    if seen_ids.insert(event_id.clone()) {
        events.push(OccurrenceEventRecord { event_id, ts });
    }
}

fn parse_occurrence_events(arr: &[Value]) -> Vec<OccurrenceEventRecord> {
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    for entry in arr {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(event_id) = obj
            .get("eventId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(ts) = obj
            .get("ts")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| DateTime::parse_from_rfc3339(s).is_ok())
        else {
            continue;
        };
        push_unique_occurrence_event(
            &mut out,
            &mut seen_ids,
            event_id.to_string(),
            ts.to_string(),
        );
    }
    out
}

fn occurrence_events_to_json(events: &[OccurrenceEventRecord]) -> Value {
    Value::Array(
        events
            .iter()
            .map(|ev| json!({ "eventId": ev.event_id, "ts": ev.ts }))
            .collect(),
    )
}

struct RecoveredLegacyOccurrences {
    known_events: Vec<OccurrenceEventRecord>,
    effective_occurrence_count: u64,
    unattributed_count: u64,
    occurrence_count_is_lower_bound: bool,
}

fn recover_legacy_occurrence_timestamps(
    conn: &rusqlite::Connection,
    lesson_id: &str,
    obj: Option<&serde_json::Map<String, Value>>,
    last_seen_at: &str,
    explicit_occurrence_count: Option<u64>,
) -> Result<RecoveredLegacyOccurrences, DbError> {
    let mut stmt = conn.prepare(
        "SELECT seq, type, ts FROM events
         WHERE type IN ('self_improvement.lesson.created', 'self_improvement.rollback.recorded')
           AND json_extract(payload, '$.lessonId') = ?1
         ORDER BY seq ASC",
    )?;
    let event_rows = stmt
        .query_map([lesson_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut created_event: Option<(String, DateTime<Utc>)> = None;
    let mut rollback_events: Vec<(i64, String, DateTime<Utc>)> = Vec::new();
    for (seq, event_type, ts) in event_rows {
        let Ok(parsed_dt) = DateTime::parse_from_rfc3339(&ts) else {
            continue;
        };
        let utc_dt = parsed_dt.with_timezone(&Utc);
        if event_type == "self_improvement.lesson.created" {
            if created_event.is_none() {
                created_event = Some((ts, utc_dt));
            }
        } else {
            rollback_events.push((seq, ts, utc_dt));
        }
    }

    let created_at_payload: Option<(String, DateTime<Utc>)> = obj
        .and_then(|m| m.get("createdAt").and_then(Value::as_str))
        .and_then(|s| {
            DateTime::parse_from_rfc3339(s)
                .ok()
                .map(|dt| (s.to_string(), dt.with_timezone(&Utc)))
        });

    let mut known_events: Vec<OccurrenceEventRecord> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let created_event_id = format!("lesson-created:{lesson_id}");
    if let Some((ref ts, _)) = created_at_payload {
        push_unique_occurrence_event(
            &mut known_events,
            &mut seen_ids,
            created_event_id,
            ts.clone(),
        );
    } else if let Some((ref ts, _)) = created_event {
        push_unique_occurrence_event(
            &mut known_events,
            &mut seen_ids,
            created_event_id,
            ts.clone(),
        );
    }

    for (seq, ts, _) in &rollback_events {
        push_unique_occurrence_event(
            &mut known_events,
            &mut seen_ids,
            format!("event:{seq}"),
            ts.clone(),
        );
    }

    if let Ok(last_seen_parsed) = DateTime::parse_from_rfc3339(last_seen_at) {
        let last_seen_dt = last_seen_parsed.with_timezone(&Utc);
        let should_include_last_seen = if known_events.is_empty() {
            true
        } else if let Some(max_rb_dt) = rollback_events.iter().map(|(_, _, dt)| *dt).max() {
            last_seen_dt > max_rb_dt
        } else if let Some((_, ca_dt)) = created_at_payload {
            last_seen_dt != ca_dt
        } else if let Some((_, ev_dt)) = created_event {
            last_seen_dt > ev_dt
        } else {
            false
        };
        if should_include_last_seen {
            push_unique_occurrence_event(
                &mut known_events,
                &mut seen_ids,
                format!("legacy-last-seen:{lesson_id}:{last_seen_at}"),
                last_seen_at.to_string(),
            );
        }
    }

    let known_len = known_events.len() as u64;
    let (effective_occurrence_count, unattributed_count, occurrence_count_is_lower_bound) =
        match explicit_occurrence_count {
            Some(explicit) => {
                let target = explicit.max(known_len).max(1);
                let unattributed = target.saturating_sub(known_len);
                (target, unattributed, false)
            }
            None => (known_len.max(1), 0, true),
        };

    Ok(RecoveredLegacyOccurrences {
        known_events,
        effective_occurrence_count,
        unattributed_count,
        occurrence_count_is_lower_bound,
    })
}

impl DeskDb {
    pub fn list_self_improvement_proposals(&self, project_id: &str) -> Result<Vec<Value>, DbError> {
        let pid = project_id.trim();
        if pid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_project_id",
                message: "projectId must not be empty".to_string(),
            });
        }
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                        remove_when, model_observed, review_status, target_path, suggested_command,
                        source_run_ids_json, payload_json, created_at, updated_at
                 FROM self_improvement_proposals
                 WHERE project_id = ?1
                 ORDER BY CASE status WHEN 'dismissed' THEN 1 ELSE 0 END ASC, updated_at DESC, id ASC",
            )?;
            let rows = stmt
                .query_map([pid], decode_proposal_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
    ) -> Result<Value, DbError> {
        let pid = project_id.trim();
        let prop_id = proposal_id.trim();
        if pid.is_empty() || prop_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "projectId and proposalId are required".to_string(),
            });
        }
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                            remove_when, model_observed, review_status, target_path, suggested_command,
                            source_run_ids_json, payload_json, created_at, updated_at
                     FROM self_improvement_proposals
                     WHERE project_id = ?1 AND id = ?2",
                    params![pid, prop_id],
                    decode_proposal_row,
                )
                .optional()?;
            row.ok_or_else(|| DbError::NotFound {
                code: "proposal_not_found",
                message: format!("Self-improvement proposal '{prop_id}' not found"),
            })
        })
    }

    pub fn upsert_self_improvement_proposals(
        &self,
        project_id: &str,
        proposals: &[Value],
    ) -> Result<Vec<Value>, DbError> {
        let pid = project_id.trim().to_string();
        if pid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_project_id",
                message: "projectId must not be empty".to_string(),
            });
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for proposal in proposals {
                    let id = proposal
                        .get("proposalId")
                        .or_else(|| proposal.get("id"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| DbError::InvalidInput {
                            code: "invalid_proposal",
                            message: "Proposal requires non-empty id or proposalId".to_string(),
                        })?;
                    let requested_status = proposal
                        .get("status")
                        .or_else(|| proposal.get("proposalStatus"))
                        .and_then(Value::as_str)
                        .unwrap_or("proposed");
                    let validated_status = validate_proposal_status_or_stage(requested_status)?;
                    let kind = proposal
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("lx_experience_draft");
                    let device_class = proposal
                        .get("deviceClass")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
                    let normalized_device_class = normalize_db_device_class(device_class);
                    let target_path = normalize_opt_nonempty(
                        proposal
                            .get("targetLessonPath")
                            .or_else(|| proposal.get("targetPath"))
                            .and_then(Value::as_str),
                    )
                    .map(|p| sanitize_bounded_text(&p, 260))
                    .filter(|p| !p.is_empty());
                    let incoming_cat = proposal
                        .get("category")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty());
                    let incoming_code = proposal
                        .get("recommendationCode")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    let existing_row: Option<ExistingProposalSnapshot> = tx
                        .query_row(
                            "SELECT id, kind, device_class, status, review_status, cue, lesson,
                                    remove_when, target_path, suggested_command, evidence_json,
                                    source_run_ids_json, payload_json
                             FROM self_improvement_proposals
                             WHERE project_id = ?1 AND id = ?2
                             LIMIT 1",
                            params![pid, id],
                            decode_existing_proposal_snapshot,
                        )
                        .optional()?
                        .or_else(|| {
                            if !matches!(
                                kind,
                                "defect_or_design_change"
                                    | "gate_first_note"
                                    | "lx_experience_draft"
                            ) {
                                return None;
                            }
                            let (Some(cat), Some(code)) =
                                (incoming_cat.as_deref(), incoming_code.as_deref())
                            else {
                                return None;
                            };
                            tx.query_row(
                                "SELECT id, kind, device_class, status, review_status, cue, lesson,
                                        remove_when, target_path, suggested_command, evidence_json,
                                        source_run_ids_json, payload_json
                                 FROM self_improvement_proposals
                                 WHERE project_id = ?1
                                   AND kind = ?2
                                   AND replace(lower(device_class), 'class_', '') = ?3
                                   AND lower(COALESCE(json_extract(payload_json, '$.category'), '')) = ?4
                                   AND COALESCE(json_extract(payload_json, '$.recommendationCode'), '') = ?5
                                   AND COALESCE(target_path, '') = COALESCE(?6, '')
                                 ORDER BY created_at ASC, id ASC
                                 LIMIT 1",
                                params![
                                    pid,
                                    kind,
                                    normalized_device_class,
                                    cat,
                                    code,
                                    target_path,
                                ],
                                decode_existing_proposal_snapshot,
                            )
                            .optional()
                            .ok()
                            .flatten()
                        });
                    if existing_row
                        .as_ref()
                        .is_some_and(|existing| existing.kind == "impossible_task")
                    {
                        continue;
                    }
                    let effective_id = existing_row
                        .as_ref()
                        .map(|existing| existing.id.as_str())
                        .unwrap_or(id);
                    let effective_status = if existing_row
                        .as_ref()
                        .is_some_and(|existing| existing.status == "dismissed")
                    {
                        "dismissed"
                    } else {
                        validated_status
                    };
                    let cue = sanitize_bounded_text(
                        proposal
                            .get("cue")
                            .or_else(|| proposal.get("triggerCondition"))
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        MAX_PROPOSAL_CUE_CHARS,
                    );
                    let lesson = sanitize_bounded_text(
                        proposal
                            .get("lesson")
                            .or_else(|| proposal.get("summarySentence"))
                            .or_else(|| proposal.get("gateSuggestion"))
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        MAX_PROPOSAL_LESSON_CHARS,
                    );
                    let remove_when = sanitize_bounded_text(
                        proposal
                            .get("removeWhen")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        MAX_PROPOSAL_REMOVE_WHEN_CHARS,
                    );
                    let provenance = proposal
                        .get("provenance")
                        .and_then(Value::as_str)
                        .unwrap_or("client");
                    let model_observed = if provenance == "ledger" {
                        normalize_opt_nonempty(
                            proposal
                                .get("modelObserved")
                                .or_else(|| proposal.get("currentModelObserved"))
                                .or_else(|| {
                                    proposal.get("scope").and_then(|s| s.get("modelObserved"))
                                })
                                .and_then(Value::as_str),
                        )
                        .map(|m| sanitize_bounded_text(&m, 128))
                        .filter(|m| !m.is_empty())
                    } else {
                        None
                    };
                    let suggested_command = normalize_opt_nonempty(
                        proposal
                            .get("suggestedHumanCommand")
                            .or_else(|| proposal.get("suggestedCommand"))
                            .and_then(Value::as_str),
                    )
                    .map(|cmd| sanitize_bounded_text(&cmd, MAX_PROPOSAL_COMMAND_CHARS))
                    .filter(|cmd| !cmd.is_empty());

                    let incoming_evidence: Vec<String> =
                        extract_sanitized_evidence_array(proposal)
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect();
                    let incoming_runs: Vec<String> = extract_source_run_ids(proposal)
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect();
                    let mut sanitized_payload = sanitize_json_payload(proposal, 0);
                    if !sanitized_payload.is_object() {
                        sanitized_payload = json!({});
                    }

                    let (merged_evidence, merged_runs, review_status) = if let Some(ref existing) =
                        existing_row
                    {
                        let existing_payload: Value =
                            serde_json::from_str(&existing.payload_raw)
                                .unwrap_or_else(|_| json!({}));
                        let ev_merged = merge_unique_bounded_json_vec(
                            &existing.evidence_raw,
                            &incoming_evidence,
                            MAX_PROPOSAL_EVIDENCE_ITEMS,
                        );
                        let runs_merged = merge_unique_bounded_json_vec(
                            &existing.source_run_ids_raw,
                            &incoming_runs,
                            64,
                        );
                        let same_target = is_same_approval_target(
                            existing,
                            &existing_payload,
                            &IncomingApprovalTarget {
                                kind,
                                device_class,
                                cue: &cue,
                                lesson: &lesson,
                                remove_when: &remove_when,
                                target_path: target_path.as_deref(),
                                suggested_command: suggested_command.as_deref(),
                                payload: &sanitized_payload,
                            },
                        );
                        let existing_has_valid_author =
                            extract_valid_author_id(&existing_payload).is_some();
                        let author_promoted = !existing_has_valid_author
                            && provenance == "ledger"
                            && extract_valid_author_id(&sanitized_payload)
                                .is_some_and(is_system_author_id);
                        let can_preserve_review = same_target
                            && !author_promoted
                            && existing_has_valid_author
                            && has_active_approval(
                                &existing_payload,
                                &existing.review_status,
                                &existing.status,
                            )
                            && provenance == "ledger"
                            && model_observed.is_some();
                        let requested_rs = if can_preserve_review {
                            Some("reviewed")
                        } else {
                            proposal
                                .get("reviewStatus")
                                .and_then(Value::as_str)
                                .filter(|rs| !rs.eq_ignore_ascii_case("reviewed"))
                        };
                        let resolved_rs = resolve_review_status(
                            model_observed.as_deref(),
                            requested_rs,
                            Some(provenance),
                        );
                        let batch_reports = proposal
                            .get("batchReportCount")
                            .and_then(Value::as_u64)
                            .or_else(|| {
                                if proposal
                                    .get("reinforcedFromProposalId")
                                    .is_some_and(|v| !v.is_null())
                                {
                                    None
                                } else {
                                    proposal.get("reportCount").and_then(Value::as_u64)
                                }
                            })
                            .unwrap_or(1)
                            .max(1);
                        let prev_reports = existing_payload
                            .get("reportCount")
                            .and_then(Value::as_u64)
                            .unwrap_or(1)
                            .max(1);
                        let next_reports = prev_reports.saturating_add(batch_reports);
                        let prev_recurrence = existing_payload
                            .get("recurrenceCount")
                            .and_then(Value::as_u64)
                            .unwrap_or_else(|| ev_merged.existing_unique_count.max(1));
                        let next_recurrence =
                            prev_recurrence.saturating_add(ev_merged.newly_added_count);
                        if let Some(obj) = sanitized_payload.as_object_mut() {
                            obj.insert("proposalId".to_string(), json!(effective_id));
                            obj.insert("evidenceHistory".to_string(), json!(ev_merged.items));
                            obj.insert("sourceRunIds".to_string(), json!(runs_merged.items));
                            obj.insert("reportCount".to_string(), json!(next_reports));
                            obj.insert(
                                "duplicateReportCount".to_string(),
                                json!(next_reports.saturating_sub(1)),
                            );
                            obj.insert("recurrenceCount".to_string(), json!(next_recurrence));
                            obj.insert(
                                "reinforcedFromProposalId".to_string(),
                                json!(effective_id),
                            );
                        }
                        let promoted = preserve_non_approval_audit_fields(
                            &existing_payload,
                            &mut sanitized_payload,
                            provenance,
                        );
                        if can_preserve_review && !promoted && resolved_rs == "reviewed" {
                            preserve_approval_audit_fields(
                                &existing_payload,
                                &mut sanitized_payload,
                            );
                        } else {
                            clear_approval_audit_fields(&mut sanitized_payload);
                        }
                        (ev_merged.items, runs_merged.items, resolved_rs)
                    } else {
                        let requested_rs = proposal
                            .get("reviewStatus")
                            .and_then(Value::as_str)
                            .filter(|rs| !rs.eq_ignore_ascii_case("reviewed"));
                        let resolved_rs = resolve_review_status(
                            model_observed.as_deref(),
                            requested_rs,
                            Some(provenance),
                        );
                        let initial_reports = proposal
                            .get("batchReportCount")
                            .and_then(Value::as_u64)
                            .or_else(|| proposal.get("reportCount").and_then(Value::as_u64))
                            .unwrap_or(1)
                            .max(1);
                        let initial_recurrence = (incoming_evidence.len() as u64).max(1);
                        if let Some(obj) = sanitized_payload.as_object_mut() {
                            obj.entry("reportCount".to_string())
                                .or_insert_with(|| json!(initial_reports));
                            obj.entry("duplicateReportCount".to_string())
                                .or_insert_with(|| json!(initial_reports.saturating_sub(1)));
                            obj.entry("recurrenceCount".to_string())
                                .or_insert_with(|| json!(initial_recurrence));
                        }
                        clear_approval_audit_fields(&mut sanitized_payload);
                        (incoming_evidence, incoming_runs, resolved_rs)
                    };

                    let next_lifecycle_phase = resolve_lifecycle_phase(
                        kind,
                        effective_status,
                        &sanitized_payload,
                        &review_status,
                    );
                    if let Some(obj) = sanitized_payload.as_object_mut() {
                        obj.insert("lifecyclePhase".to_string(), json!(next_lifecycle_phase));
                        obj.insert("reviewStatus".to_string(), json!(review_status));
                    }

                    let evidence_json = serde_json::to_string(&merged_evidence)?;
                    let source_run_ids_json = serde_json::to_string(&merged_runs)?;
                    let payload_json = serde_json::to_string(&sanitized_payload)?;

                    tx.execute(
                        "INSERT INTO self_improvement_proposals (
                            id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                            remove_when, model_observed, review_status, target_path,
                            suggested_command, source_run_ids_json, payload_json, created_at, updated_at
                         ) VALUES (
                            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                            ?9, ?10, ?11, ?12,
                            ?13, ?14, ?15, ?16, ?16
                         )
                         ON CONFLICT(project_id, id) DO UPDATE SET
                            kind = excluded.kind,
                            device_class = excluded.device_class,
                            status = CASE
                                WHEN self_improvement_proposals.status = 'dismissed' THEN 'dismissed'
                                ELSE excluded.status
                            END,
                            cue = excluded.cue,
                            lesson = excluded.lesson,
                            evidence_json = excluded.evidence_json,
                            remove_when = excluded.remove_when,
                            model_observed = excluded.model_observed,
                            review_status = excluded.review_status,
                            target_path = excluded.target_path,
                            suggested_command = excluded.suggested_command,
                            source_run_ids_json = excluded.source_run_ids_json,
                            payload_json = excluded.payload_json,
                            updated_at = excluded.updated_at
                         WHERE self_improvement_proposals.kind <> 'impossible_task'",
                        params![
                            effective_id,
                            pid,
                            kind,
                            device_class,
                            effective_status,
                            cue,
                            lesson,
                            evidence_json,
                            remove_when,
                            model_observed,
                            review_status,
                            target_path,
                            suggested_command,
                            source_run_ids_json,
                            payload_json,
                            now,
                        ],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "self_improvement.proposals.refreshed",
                    &json!({ "projectId": pid, "count": proposals.len() }),
                )?;
                Ok(())
            })
        })?;
        self.list_self_improvement_proposals(&pid)
    }

    pub fn record_impossible_task(
        &self,
        project_id: &str,
        proposal_id: &str,
        dedup_key: Option<&str>,
        proposal: &Value,
    ) -> Result<(Value, bool), DbError> {
        let pid = project_id.trim().to_string();
        let prop_id = proposal_id.trim().to_string();
        if pid.is_empty() || prop_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_proposal",
                message: "projectId and proposalId are required".to_string(),
            });
        }
        let device_class = proposal
            .get("deviceClass")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_string();
        let cleaned_dedup = dedup_key
            .map(|k| sanitize_bounded_text(k, 128))
            .filter(|k| !k.is_empty());
        let cue = sanitize_bounded_text(
            proposal
                .get("cue")
                .or_else(|| proposal.get("asked"))
                .and_then(Value::as_str)
                .unwrap_or(""),
            MAX_PROPOSAL_CUE_CHARS,
        );
        let lesson = sanitize_bounded_text(
            proposal
                .get("lesson")
                .or_else(|| proposal.get("wentWrong"))
                .and_then(Value::as_str)
                .unwrap_or(""),
            MAX_PROPOSAL_LESSON_CHARS,
        );
        let mut evidence_items: Vec<String> = Vec::new();
        if let Some(arr) = extract_sanitized_evidence_array(proposal).as_array() {
            for item in arr.iter().filter_map(Value::as_str) {
                push_unique_bounded(
                    &mut evidence_items,
                    item.to_string(),
                    MAX_PROPOSAL_EVIDENCE_ITEMS,
                );
            }
        }
        if !lesson.is_empty() {
            push_unique_bounded(
                &mut evidence_items,
                lesson.clone(),
                MAX_PROPOSAL_EVIDENCE_ITEMS,
            );
        }
        let incoming_run_ids: Vec<String> = extract_source_run_ids(proposal)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect();
        let provenance = proposal
            .get("provenance")
            .and_then(Value::as_str)
            .unwrap_or("client");
        let model_observed = if provenance == "ledger" {
            normalize_opt_nonempty(
                proposal
                    .get("modelObserved")
                    .or_else(|| proposal.get("failedModel"))
                    .and_then(Value::as_str),
            )
            .map(|m| sanitize_bounded_text(&m, 128))
            .filter(|m| !m.is_empty())
        } else {
            None
        };
        let review_status =
            resolve_review_status(model_observed.as_deref(), None, Some(provenance));
        let mut sanitized_payload = sanitize_json_payload(proposal, 0);
        if !sanitized_payload.is_object() {
            sanitized_payload = json!({});
        }
        let now = now_iso();
        if let Some(obj) = sanitized_payload.as_object_mut() {
            if let Some(ref k) = cleaned_dedup {
                obj.insert("dedupKey".to_string(), json!(k));
            }
            obj.insert("provenance".to_string(), json!(provenance));
            obj.insert("reportCount".to_string(), json!(1));
            obj.insert("duplicateReportCount".to_string(), json!(0));
            obj.insert(
                "recurrenceCount".to_string(),
                json!((evidence_items.len() as u64).max(1)),
            );
            obj.insert("firstReportedAt".to_string(), json!(now));
            obj.insert("lastReportedAt".to_string(), json!(now));
            obj.insert("lifecyclePhase".to_string(), json!("hypothesis"));
            obj.insert("autoDeployBlocked".to_string(), json!(true));
        }

        let (resolved_id, deduplicated) = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing_row: Option<(String, String, String, String)> = tx
                    .query_row(
                        "SELECT id, evidence_json, source_run_ids_json, payload_json
                         FROM self_improvement_proposals
                         WHERE project_id = ?1 AND kind = 'impossible_task'
                           AND (id = ?2 OR (?3 IS NOT NULL AND json_extract(payload_json, '$.dedupKey') = ?3))
                         LIMIT 1",
                        params![pid, prop_id, cleaned_dedup],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                if let Some((found_id, existing_ev_raw, existing_runs_raw, existing_payload_raw)) =
                    existing_row
                {
                    let ev_merged = merge_unique_bounded_json_vec(
                        &existing_ev_raw,
                        &evidence_items,
                        MAX_PROPOSAL_EVIDENCE_ITEMS,
                    );
                    let runs_merged =
                        merge_unique_bounded_json_vec(&existing_runs_raw, &incoming_run_ids, 64);
                    let mut payload_val: Value =
                        serde_json::from_str(&existing_payload_raw).unwrap_or_else(|_| json!({}));
                    if !payload_val.is_object() {
                        payload_val = json!({});
                    }
                    let next_report_count = payload_val
                        .get("reportCount")
                        .and_then(Value::as_u64)
                        .unwrap_or(1)
                        + 1;
                    let next_dup_count = payload_val
                        .get("duplicateReportCount")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        + 1;
                    let prev_recurrence = payload_val
                        .get("recurrenceCount")
                        .and_then(Value::as_u64)
                        .unwrap_or_else(|| ev_merged.existing_unique_count.max(1));
                    let next_recurrence =
                        prev_recurrence.saturating_add(ev_merged.newly_added_count);
                    if let Some(obj) = payload_val.as_object_mut() {
                        obj.insert("reportCount".to_string(), json!(next_report_count));
                        obj.insert("duplicateReportCount".to_string(), json!(next_dup_count));
                        obj.insert("recurrenceCount".to_string(), json!(next_recurrence));
                        obj.insert("lastReportedAt".to_string(), json!(now));
                        obj.insert("evidence".to_string(), json!(ev_merged.items));
                        obj.insert("sourceRunIds".to_string(), json!(runs_merged.items));
                    }
                    let next_ev_json = serde_json::to_string(&ev_merged.items)?;
                    let next_runs_json = serde_json::to_string(&runs_merged.items)?;
                    let next_payload_json = serde_json::to_string(&payload_val)?;
                    tx.execute(
                        "UPDATE self_improvement_proposals
                         SET evidence_json = ?3,
                             source_run_ids_json = ?4,
                             payload_json = ?5,
                             updated_at = ?6
                         WHERE project_id = ?1 AND id = ?2 AND kind = 'impossible_task'",
                        params![
                            pid,
                            found_id,
                            next_ev_json,
                            next_runs_json,
                            next_payload_json,
                            now,
                        ],
                    )?;
                    append_event_on_conn(
                        tx,
                        None,
                        "self_improvement.impossible.duplicate_reported",
                        &json!({
                            "projectId": pid,
                            "proposalId": found_id,
                            "reportCount": next_report_count,
                            "dedupKey": cleaned_dedup,
                        }),
                    )?;
                    return Ok((found_id, true));
                }

                let evidence_json = serde_json::to_string(&evidence_items)?;
                let source_run_ids_json = serde_json::to_string(&incoming_run_ids)?;
                let payload_json = serde_json::to_string(&sanitized_payload)?;
                tx.execute(
                    "INSERT INTO self_improvement_proposals (
                        id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                        remove_when, model_observed, review_status, target_path,
                        suggested_command, source_run_ids_json, payload_json, created_at, updated_at
                     ) VALUES (
                        ?1, ?2, 'impossible_task', ?3, 'proposed', ?4, ?5, ?6,
                        '', ?7, ?8, NULL,
                        NULL, ?9, ?10, ?11, ?11
                     )",
                    params![
                        prop_id,
                        pid,
                        device_class,
                        cue,
                        lesson,
                        evidence_json,
                        model_observed,
                        review_status,
                        source_run_ids_json,
                        payload_json,
                        now,
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "self_improvement.impossible.recorded",
                    &json!({
                        "projectId": pid,
                        "proposalId": prop_id,
                        "reasonCategory": sanitized_payload.get("reasonCategory"),
                        "dedupKey": cleaned_dedup,
                    }),
                )?;
                Ok((prop_id, false))
            })
        })?;
        let saved = self.get_self_improvement_proposal(&pid, &resolved_id)?;
        Ok((saved, deduplicated))
    }

    pub fn update_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
        update: &ProposalAuditUpdate<'_>,
    ) -> Result<Value, DbError> {
        let pid = project_id.trim().to_string();
        let prop_id = proposal_id.trim().to_string();
        if pid.is_empty() || prop_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "projectId and proposalId are required".to_string(),
            });
        }
        let validated_status = match update.status {
            Some(raw) => Some(validate_proposal_status_or_stage(raw)?),
            None => None,
        };
        let redacted_lesson = match update.lesson {
            Some(raw) => Some(sanitize_and_cap_lesson(raw)?),
            None => None,
        };
        let cleaned_remove_when = update
            .remove_when
            .map(|raw| sanitize_bounded_text(raw, MAX_PROPOSAL_REMOVE_WHEN_CHARS));
        let cleaned_actor = update
            .actor
            .map(|raw| sanitize_bounded_text(raw, 128))
            .filter(|s| !s.is_empty());
        let cleaned_cancel_reason = update
            .cancel_reason
            .map(|raw| sanitize_bounded_text(raw, MAX_PROPOSAL_CUE_CHARS))
            .filter(|s| !s.is_empty());
        let validated_reason_category = match update.reason_category {
            Some(raw) => {
                let norm = raw.trim();
                if ALLOWED_IMPOSSIBLE_REASON_CATEGORIES.contains(&norm) {
                    Some(norm.to_string())
                } else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_reason_category",
                        message: "Choose unclear_request, verification_gap or real_model_limit"
                            .to_string(),
                    });
                }
            }
            None => None,
        };
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                type ExistingProposalUpdateRow = (
                    String,
                    String,
                    String,
                    String,
                    String,
                    Option<String>,
                    String,
                );
                let existing: Option<ExistingProposalUpdateRow> = tx
                    .query_row(
                        "SELECT kind, status, lesson, remove_when, review_status, model_observed, payload_json
                         FROM self_improvement_proposals
                         WHERE project_id = ?1 AND id = ?2",
                        params![pid, prop_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((
                    cur_kind,
                    cur_status,
                    cur_lesson,
                    cur_remove_when,
                    cur_review_status,
                    cur_model_observed,
                    cur_payload_raw,
                )) = existing
                else {
                    return Err(DbError::NotFound {
                        code: "proposal_not_found",
                        message: format!("Self-improvement proposal '{prop_id}' not found"),
                    });
                };
                if validated_reason_category.is_some() && cur_kind != "impossible_task" {
                    return Err(DbError::InvalidInput {
                        code: "invalid_reason_category",
                        message: "reasonCategory is only valid for impossible_task proposals"
                            .to_string(),
                    });
                }
                let next_status = validated_status.unwrap_or(cur_status.as_str());
                let next_lesson = redacted_lesson.unwrap_or_else(|| cur_lesson.clone());
                let next_remove_when = cleaned_remove_when.unwrap_or_else(|| cur_remove_when.clone());
                let content_changed =
                    next_lesson != cur_lesson || next_remove_when != cur_remove_when;
                let reopened = cur_status == "dismissed" && next_status != "dismissed";
                let dismissed_now = cur_status != "dismissed" && next_status == "dismissed";
                let mut payload_val: Value =
                    serde_json::from_str(&cur_payload_raw).unwrap_or_else(|_| json!({}));
                if !payload_val.is_object() {
                    payload_val = json!({});
                }
                let provenance = payload_val
                    .get("provenance")
                    .and_then(Value::as_str)
                    .unwrap_or("client")
                    .to_string();
                if let Some(obj) = payload_val.as_object_mut() {
                    if let Some(ref rc) = validated_reason_category {
                        obj.insert("reasonCategory".to_string(), json!(rc));
                    }
                    if dismissed_now {
                        let actor_label = cleaned_actor
                            .clone()
                            .unwrap_or_else(|| "unknown".to_string());
                        obj.insert("dismissedBy".to_string(), json!(actor_label));
                        obj.insert("cancelledBy".to_string(), json!(actor_label));
                        obj.insert("dismissedAt".to_string(), json!(now));
                        if let Some(ref reason) = cleaned_cancel_reason {
                            obj.insert("cancelReason".to_string(), json!(reason));
                        }
                        let mut history = obj
                            .get("cancellationHistory")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        if history.len() >= 16 {
                            let drain_len = history.len() - 15;
                            history.drain(0..drain_len);
                        }
                        history.push(json!({
                            "actor": actor_label,
                            "reason": cleaned_cancel_reason,
                            "at": now,
                        }));
                        obj.insert("cancellationHistory".to_string(), Value::Array(history));
                    } else if reopened {
                        let actor_label = cleaned_actor
                            .clone()
                            .unwrap_or_else(|| "unknown".to_string());
                        obj.insert("reopenedBy".to_string(), json!(actor_label));
                        obj.insert("reopenedAt".to_string(), json!(now));
                    }
                }
                let next_review_status = if content_changed || reopened || dismissed_now {
                    clear_approval_audit_fields(&mut payload_val);
                    resolve_review_status(cur_model_observed.as_deref(), None, Some(&provenance))
                } else {
                    cur_review_status
                };
                let next_phase = resolve_lifecycle_phase(
                    &cur_kind,
                    next_status,
                    &payload_val,
                    &next_review_status,
                );
                if let Some(obj) = payload_val.as_object_mut() {
                    obj.insert("lifecyclePhase".to_string(), json!(next_phase));
                    obj.insert("reviewStatus".to_string(), json!(next_review_status));
                }
                let next_payload_json = serde_json::to_string(&payload_val)?;
                tx.execute(
                    "UPDATE self_improvement_proposals
                     SET status = ?3, lesson = ?4, remove_when = ?5, review_status = ?6, payload_json = ?7, updated_at = ?8
                     WHERE project_id = ?1 AND id = ?2",
                    params![
                        pid,
                        prop_id,
                        next_status,
                        next_lesson,
                        next_remove_when,
                        next_review_status,
                        next_payload_json,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "self_improvement.proposal.updated",
                    &json!({
                        "projectId": pid,
                        "proposalId": prop_id,
                        "status": next_status,
                        "actor": cleaned_actor,
                        "cancelReason": cleaned_cancel_reason,
                    }),
                )?;
                Ok(())
            })
        })?;
        self.get_self_improvement_proposal(&pid, &prop_id)
    }

    pub fn record_proposal_review(
        &self,
        project_id: &str,
        proposal_id: &str,
        review_record: &Value,
        next_review_status: &str,
        next_status: Option<&str>,
    ) -> Result<Value, DbError> {
        let pid = project_id.trim().to_string();
        let prop_id = proposal_id.trim().to_string();
        if pid.is_empty() || prop_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "projectId and proposalId are required".to_string(),
            });
        }
        let validated_status = match next_status {
            Some(raw) => Some(validate_proposal_status_or_stage(raw)?),
            None => None,
        };
        let sanitized_review = sanitize_json_payload(review_record, 0);
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                type ExistingProposalReviewRow = (
                    String,
                    String,
                    String,
                    String,
                    String,
                    String,
                    Option<String>,
                    String,
                    String,
                );
                let existing: Option<ExistingProposalReviewRow> = tx
                    .query_row(
                        "SELECT kind, status, device_class, cue, lesson, remove_when, model_observed, payload_json, updated_at
                         FROM self_improvement_proposals
                         WHERE project_id = ?1 AND id = ?2",
                        params![pid, prop_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                                r.get(8)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((
                    cur_kind,
                    cur_status,
                    cur_device_class,
                    cur_cue,
                    cur_lesson,
                    cur_remove_when,
                    cur_model_observed,
                    cur_payload_raw,
                    cur_updated_at,
                )) = existing
                else {
                    return Err(DbError::NotFound {
                        code: "proposal_not_found",
                        message: format!("Self-improvement proposal '{prop_id}' not found"),
                    });
                };
                if cur_status == "dismissed" {
                    return Err(DbError::Conflict {
                        code: "proposal_dismissed",
                        message: "Dismissed proposal cannot be approved or reviewed".to_string(),
                    });
                }
                let effective_status = validated_status.unwrap_or(cur_status.as_str());
                let mut payload_val: Value =
                    serde_json::from_str(&cur_payload_raw).unwrap_or_else(|_| json!({}));
                if !payload_val.is_object() {
                    payload_val = json!({});
                }
                if let Some(expected) = sanitized_review
                    .get("expectedSnapshot")
                    .and_then(Value::as_object)
                {
                    let cur_provenance = payload_val
                        .get("provenance")
                        .and_then(Value::as_str)
                        .unwrap_or("client");
                    let matches_snapshot = expected.get("updatedAt").and_then(Value::as_str)
                        == Some(cur_updated_at.as_str())
                        && expected.get("deviceClass").and_then(Value::as_str)
                            == Some(cur_device_class.as_str())
                        && expected.get("cue").and_then(Value::as_str) == Some(cur_cue.as_str())
                        && expected.get("lesson").and_then(Value::as_str)
                            == Some(cur_lesson.as_str())
                        && expected.get("removeWhen").and_then(Value::as_str)
                            == Some(cur_remove_when.as_str())
                        && expected.get("modelObserved").and_then(Value::as_str)
                            == cur_model_observed.as_deref()
                        && expected.get("provenance").and_then(Value::as_str)
                            == Some(cur_provenance)
                        && expected.get("authorId").and_then(Value::as_str)
                            == extract_valid_author_id(&payload_val);
                    if !matches_snapshot {
                        return Err(DbError::Conflict {
                            code: "proposal_modified_during_review",
                            message: "Proposal changed before review could be persisted; reload and review again".to_string(),
                        });
                    }
                }
                let reviewer_id = sanitized_review
                    .get("authenticatedActor")
                    .or_else(|| sanitized_review.get("reviewerId"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let decision = sanitized_review
                    .get("decision")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                if let Some(obj) = payload_val.as_object_mut() {
                    let mut entry = sanitized_review.clone();
                    if let Some(eobj) = entry.as_object_mut() {
                        eobj.remove("expectedSnapshot");
                        eobj.insert("reviewedAt".to_string(), json!(now));
                        eobj.insert("reviewerId".to_string(), json!(reviewer_id));
                    }
                    obj.insert("lastReview".to_string(), entry.clone());
                    obj.insert("reviewedBy".to_string(), json!(reviewer_id));
                    obj.insert("reviewedAt".to_string(), json!(now));
                    obj.insert("reviewDecision".to_string(), json!(decision));
                    if decision.as_deref() == Some("approve_draft") {
                        obj.insert("approvedBy".to_string(), json!(reviewer_id));
                        obj.insert("approvedAt".to_string(), json!(now));
                    } else {
                        obj.remove("approvedBy");
                        obj.remove("approvedAt");
                        if decision.as_deref() == Some("reject") && effective_status == "dismissed"
                        {
                            let actor_label =
                                reviewer_id.clone().unwrap_or_else(|| "unknown".to_string());
                            obj.insert("dismissedBy".to_string(), json!(actor_label));
                            obj.insert("cancelledBy".to_string(), json!(actor_label));
                            obj.insert("dismissedAt".to_string(), json!(now));
                            let reason_opt = sanitized_review
                                .get("reason")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            if let Some(ref reason) = reason_opt {
                                obj.insert("cancelReason".to_string(), json!(reason));
                            }
                            let mut cancel_history = obj
                                .get("cancellationHistory")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            if cancel_history.len() >= 16 {
                                let drain_len = cancel_history.len() - 15;
                                cancel_history.drain(0..drain_len);
                            }
                            cancel_history.push(json!({
                                "actor": actor_label,
                                "reason": reason_opt,
                                "at": now,
                            }));
                            obj.insert(
                                "cancellationHistory".to_string(),
                                Value::Array(cancel_history),
                            );
                        }
                    }
                    let mut history = obj
                        .get("reviewHistory")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if history.len() >= 16 {
                        let drain_len = history.len() - 15;
                        history.drain(0..drain_len);
                    }
                    history.push(entry);
                    obj.insert("reviewHistory".to_string(), Value::Array(history));
                }
                let next_phase = resolve_lifecycle_phase(
                    &cur_kind,
                    effective_status,
                    &payload_val,
                    next_review_status,
                );
                if let Some(obj) = payload_val.as_object_mut() {
                    obj.insert("lifecyclePhase".to_string(), json!(next_phase));
                    obj.insert("reviewStatus".to_string(), json!(next_review_status));
                }
                let next_payload_json = serde_json::to_string(&payload_val)?;
                tx.execute(
                    "UPDATE self_improvement_proposals
                     SET status = ?3, review_status = ?4, payload_json = ?5, updated_at = ?6
                     WHERE project_id = ?1 AND id = ?2",
                    params![
                        pid,
                        prop_id,
                        effective_status,
                        next_review_status,
                        next_payload_json,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "self_improvement.proposal.reviewed",
                    &json!({
                        "projectId": pid,
                        "proposalId": prop_id,
                        "reviewerId": reviewer_id,
                        "decision": decision,
                        "status": effective_status,
                    }),
                )?;
                Ok(())
            })
        })?;
        self.get_self_improvement_proposal(&pid, &prop_id)
    }

    pub fn record_impossible_replay(
        &self,
        project_id: &str,
        proposal_id: &str,
        attempt: &ReplayAttemptInput<'_>,
    ) -> Result<(Value, Value), DbError> {
        let mut sanitized = sanitize_json_payload(attempt.replay, 0);
        if &sanitized != attempt.replay {
            return Err(DbError::InvalidInput {
                code: "invalid_replay_spec",
                message: "Replay fields must fit storage limits and contain no credentials or control characters".into(),
            });
        }
        if attempt
            .requested_patch_round
            .is_some_and(|r| r > attempt.max_rounds)
        {
            return Err(DbError::Conflict {
                code: "same_pr_round_cap_reached",
                message:
                    "A 4th incremental patch on the same PR is not allowed; start a fresh approach"
                        .into(),
            });
        }
        let now = now_iso();
        sanitized["preparedAt"] = json!(now);
        self.with_write_tx(|tx| {
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT status, payload_json FROM self_improvement_proposals
                     WHERE project_id = ?1 AND id = ?2 AND kind = 'impossible_task'",
                    params![project_id, proposal_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((status, payload_raw)) = row else {
                return Err(DbError::NotFound {
                    code: "proposal_not_found",
                    message: "Impossible task not found".into(),
                });
            };
            if status == "dismissed" {
                return Err(DbError::Conflict {
                    code: "proposal_dismissed",
                    message: "Dismissed impossible task cannot be replayed".into(),
                });
            }
            let mut payload_val: Value =
                serde_json::from_str(&payload_raw).unwrap_or_else(|_| json!({}));
            if !payload_val.is_object() {
                payload_val = json!({});
            }
            let asked_norm = normalize_ws_lower(payload_val["asked"].as_str().unwrap_or_default());
            if !asked_norm.is_empty()
                && let Some(items) = sanitized["acceptanceCriteria"].as_array()
                && items.len() == 1
                && items[0]
                    .as_str()
                    .is_some_and(|c| normalize_ws_lower(c) == asked_norm)
            {
                return Err(DbError::InvalidInput {
                    code: "blind_replay_forbidden",
                    message: "Strengthen acceptance criteria instead of re-sending the original request verbatim".into(),
                });
            }
            if payload_val["failedModel"] == sanitized["model"] && !attempt.allow_same_model {
                return Err(DbError::InvalidInput {
                    code: "different_model_required",
                    message:
                        "Choose a different model or explicitly enable same-model verification"
                            .into(),
                });
            }

            let rounds_attempted = payload_val
                .get("roundsAttempted")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let source_pr = payload_val
                .get("sourcePrId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let normalized_target_pr = attempt
                .target_pr_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if attempt.same_pr_flag
                && let Some(ref target_pr) = normalized_target_pr
            {
                let matches_source = source_pr
                    .as_deref()
                    .is_some_and(|src| src.eq_ignore_ascii_case(target_pr));
                if !matches_source {
                    return Err(DbError::InvalidInput {
                        code: "conflicting_pr_reference",
                        message: "samePr cannot be combined with a different or unmatched prId"
                            .into(),
                    });
                }
            }
            let (effective_pr_key, is_source_pr) = if attempt.same_pr_flag {
                let key = source_pr
                    .as_deref()
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_else(|| "__same_pr__".to_string());
                (Some(key), true)
            } else if let Some(ref target_pr) = normalized_target_pr {
                let matches_source = source_pr
                    .as_deref()
                    .is_some_and(|src| src.eq_ignore_ascii_case(target_pr));
                (Some(target_pr.to_ascii_lowercase()), matches_source)
            } else {
                (None, false)
            };

            if let Some(ref pr_key) = effective_pr_key {
                let base_attempts = if is_source_pr { rounds_attempted } else { 0 };
                let prior_replays = payload_val
                    .get("samePrReplayCounts")
                    .and_then(Value::as_object)
                    .map(|m| {
                        m.iter()
                            .filter(|(k, _)| k.eq_ignore_ascii_case(pr_key))
                            .filter_map(|(_, v)| v.as_u64())
                            .fold(0u64, u64::saturating_add)
                    })
                    .unwrap_or(0);
                let total_attempts_before = base_attempts.saturating_add(prior_replays);
                if total_attempts_before >= attempt.max_rounds {
                    return Err(DbError::Conflict {
                        code: "same_pr_round_cap_reached",
                        message: "A 4th incremental patch on the same PR is not allowed; start a fresh approach".into(),
                    });
                }
                sanitized["prAttemptTotal"] = json!(total_attempts_before + 1);
                if let Some(obj) = payload_val.as_object_mut() {
                    let mut pr_counts = obj
                        .get("samePrReplayCounts")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    pr_counts.retain(|k, _| !k.eq_ignore_ascii_case(pr_key));
                    pr_counts.insert(pr_key.clone(), json!(prior_replays + 1));
                    obj.insert("samePrReplayCounts".to_string(), Value::Object(pr_counts));
                }
            }

            if let Some(obj) = payload_val.as_object_mut() {
                let next_count = obj.get("replayCount").and_then(Value::as_u64).unwrap_or(0) + 1;
                obj.insert("replayCount".to_string(), json!(next_count));
                obj.insert("lastReplay".to_string(), sanitized.clone());
                obj.insert("lifecyclePhase".to_string(), json!("verification"));
            }
            let next_payload_json = serde_json::to_string(&payload_val)?;
            tx.execute(
                "UPDATE self_improvement_proposals
                 SET payload_json = ?3, updated_at = ?4
                 WHERE project_id = ?1 AND id = ?2 AND kind = 'impossible_task'",
                params![project_id, proposal_id, next_payload_json, now],
            )?;
            append_event_on_conn(
                tx,
                None,
                "self_improvement.replay.prepared",
                &json!({"projectId": project_id, "proposalId": proposal_id}),
            )?;
            Ok((sanitized, payload_val))
        })
    }

    pub fn self_improvement_slop_meter(&self, project_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let (active, recent): (i64, i64) = conn.query_row(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE julianday(last_seen_at) >= julianday('now', '-7 days'))
                 FROM self_improvement_lessons WHERE project_id = ?1 AND removed_at IS NULL",
                [project_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let mut stmt = conn.prepare(
                "SELECT id, lesson, last_seen_at,
                        CASE WHEN julianday(last_seen_at) >= julianday('now', '-7 days') THEN 1 ELSE 0 END
                 FROM self_improvement_lessons
                 WHERE project_id = ?1 AND removed_at IS NULL
                 ORDER BY last_seen_at DESC, id ASC",
            )?;
            let rows = stmt
                .query_map([project_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)? == 1,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let cutoff = Utc::now() - Duration::days(7);
            let mut total_rollback_events = 0u64;
            let mut distinct_rollback_lessons = 0u64;
            let mut recent_7d_known_rollback_events = 0u64;
            let mut unattributed_7d_rollback_events = 0u64;
            let mut legacy_lower_bound_lessons = 0u64;
            let mut rollback_incidents: Vec<Value> = Vec::new();
            for (lesson_id, raw_lesson, last_seen_at, is_recent) in rows {
                let parsed = serde_json::from_str::<Value>(&raw_lesson).ok();
                let Some(obj) = parsed.as_ref().and_then(Value::as_object) else {
                    continue;
                };
                let text = obj
                    .get("text")
                    .or_else(|| obj.get("lesson"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let is_rollback = obj.get("kind").and_then(Value::as_str) == Some("rollback")
                    || obj.get("rollback").is_some_and(Value::is_object)
                    || text.starts_with("[rollback]");
                if !is_rollback {
                    continue;
                }
                let explicit_occurrence_count =
                    obj.get("occurrenceCount").and_then(Value::as_u64);
                let (
                    occurrences,
                    known_recent_occurrences,
                    unattributed_in_7d,
                    legacy_count_lower_bound,
                ) = if let Some(ev_arr) = obj.get("occurrenceEvents").and_then(Value::as_array) {
                    let parsed_events = parse_occurrence_events(ev_arr);
                    let occ = explicit_occurrence_count
                        .unwrap_or(parsed_events.len() as u64)
                        .max(1);
                    let recent_known = parsed_events
                        .iter()
                        .filter_map(|ev| DateTime::parse_from_rfc3339(&ev.ts).ok())
                        .filter(|dt| dt.with_timezone(&Utc) >= cutoff)
                        .count() as u64;
                    let legacy_unattributed = obj
                        .get("unattributedLegacyOccurrences")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let legacy_may_be_recent = obj
                        .get("unattributedLegacyUpperBoundAt")
                        .and_then(Value::as_str)
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                        .map(|dt| dt.with_timezone(&Utc) >= cutoff)
                        .unwrap_or(is_recent);
                    let unattr = if legacy_may_be_recent {
                        legacy_unattributed
                    } else {
                        0
                    };
                    let lower_bound = explicit_occurrence_count.is_none()
                        || obj
                            .get("legacyOccurrenceCountLowerBound")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                    (occ, recent_known, unattr, lower_bound)
                } else if let Some(ts_arr) =
                    obj.get("occurrenceTimestamps").and_then(Value::as_array)
                {
                    let occ = explicit_occurrence_count
                        .unwrap_or(ts_arr.len() as u64)
                        .max(1);
                    let recent_known = ts_arr
                        .iter()
                        .filter_map(Value::as_str)
                        .filter_map(|s| DateTime::parse_from_rfc3339(s).ok())
                        .filter(|dt| dt.with_timezone(&Utc) >= cutoff)
                        .count() as u64;
                    let legacy_unattributed = obj
                        .get("unattributedLegacyOccurrences")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let legacy_may_be_recent = obj
                        .get("unattributedLegacyUpperBoundAt")
                        .and_then(Value::as_str)
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                        .map(|dt| dt.with_timezone(&Utc) >= cutoff)
                        .unwrap_or(is_recent);
                    let unattr = if legacy_may_be_recent {
                        legacy_unattributed
                    } else {
                        0
                    };
                    let lower_bound = explicit_occurrence_count.is_none()
                        || obj
                            .get("legacyOccurrenceCountLowerBound")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                    (occ, recent_known, unattr, lower_bound)
                } else {
                    let recovered = recover_legacy_occurrence_timestamps(
                        conn,
                        &lesson_id,
                        Some(obj),
                        &last_seen_at,
                        explicit_occurrence_count,
                    )?;
                    let recent_known = recovered
                        .known_events
                        .iter()
                        .filter_map(|ev| DateTime::parse_from_rfc3339(&ev.ts).ok())
                        .filter(|dt| dt.with_timezone(&Utc) >= cutoff)
                        .count() as u64;
                    let unattr = if is_recent {
                        recovered.unattributed_count
                    } else {
                        0
                    };
                    (
                        recovered.effective_occurrence_count,
                        recent_known,
                        unattr,
                        recovered.occurrence_count_is_lower_bound,
                    )
                };
                if legacy_count_lower_bound {
                    legacy_lower_bound_lessons += 1;
                }
                distinct_rollback_lessons += 1;
                total_rollback_events += occurrences;
                recent_7d_known_rollback_events += known_recent_occurrences;
                unattributed_7d_rollback_events += unattributed_in_7d;
                let rb = obj.get("rollback").and_then(Value::as_object);
                let source_ref = obj
                    .get("sourceRef")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let (fallback_session, fallback_cp) = source_ref
                    .as_deref()
                    .and_then(|s| s.rsplit_once(':'))
                    .map(|(sid, cp)| (Some(sid.to_string()), cp.parse::<i64>().ok()))
                    .unwrap_or((None, None));
                let origin_session_id = rb
                    .and_then(|m| m.get("originSessionId").and_then(Value::as_str))
                    .map(ToString::to_string)
                    .or(fallback_session);
                let checkpoint = rb
                    .and_then(|m| m.get("checkpoint").and_then(Value::as_i64))
                    .or(fallback_cp);
                let cause = rb
                    .and_then(|m| m.get("cause").and_then(Value::as_str))
                    .map(ToString::to_string)
                    .unwrap_or_else(|| text.to_string());
                let affected_files = rb
                    .and_then(|m| m.get("affectedFiles"))
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                let source_refs = obj
                    .get("sourceRefs")
                    .cloned()
                    .unwrap_or_else(|| match &source_ref {
                        Some(sr) => json!([sr]),
                        None => json!([]),
                    });
                let incident_recent_exact =
                    unattributed_in_7d == 0 && !legacy_count_lower_bound;
                rollback_incidents.push(json!({
                    "lessonId": lesson_id,
                    "originSessionId": origin_session_id,
                    "checkpoint": checkpoint,
                    "cause": cause,
                    "occurrenceCount": occurrences,
                    "occurrenceCountLowerBound": legacy_count_lower_bound,
                    "recent7dOccurrenceCount": if incident_recent_exact {
                        json!(known_recent_occurrences)
                    } else {
                        Value::Null
                    },
                    "recent7dKnownOccurrenceCount": known_recent_occurrences,
                    "unattributedOccurrenceCount": unattributed_in_7d,
                    "recent7dExact": incident_recent_exact,
                    "exact": incident_recent_exact,
                    "sourceRef": source_ref,
                    "sourceRefs": source_refs,
                    "affectedFiles": affected_files,
                    "lastSeenAt": last_seen_at,
                }));
            }
            let threshold = 5;
            let recent_7d_exact =
                unattributed_7d_rollback_events == 0 && legacy_lower_bound_lessons == 0;
            Ok(json!({
                "activeLessonCount": active,
                "recent7dLessonCount": recent,
                "weeklyThreshold": threshold,
                "tightenVerificationRecommended": recent >= threshold,
                "rollbackFrequency": {
                    "totalRollbackEvents": total_rollback_events,
                    "totalRollbackEventsLowerBound": legacy_lower_bound_lessons > 0,
                    "legacyLowerBoundLessons": legacy_lower_bound_lessons,
                    "distinctRollbackLessons": distinct_rollback_lessons,
                    "recent7dRollbackEvents": if recent_7d_exact {
                        json!(recent_7d_known_rollback_events)
                    } else {
                        Value::Null
                    },
                    "recent7dKnownRollbackEvents": recent_7d_known_rollback_events,
                    "unattributedLegacyRollbackEvents": unattributed_7d_rollback_events,
                    "recent7dExact": recent_7d_exact,
                    "exact": recent_7d_exact,
                    "incidents": rollback_incidents,
                }
            }))
        })
    }

    pub fn list_self_improvement_lessons(&self, project_id: &str) -> Result<Vec<Value>, DbError> {
        let pid = project_id.trim();
        if pid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_project_id",
                message: "projectId must not be empty".to_string(),
            });
        }
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, key, lesson, last_seen_at
                 FROM self_improvement_lessons
                 WHERE project_id = ?1 AND removed_at IS NULL
                 ORDER BY last_seen_at DESC, id ASC
                 LIMIT 200",
            )?;
            let rows = stmt
                .query_map([pid], |row| {
                    Ok(decode_lesson_row(
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn upsert_self_improvement_lesson(
        &self,
        project_id: &str,
        text: &str,
        source_ref: Option<&str>,
    ) -> Result<Value, DbError> {
        self.upsert_self_improvement_lesson_with_metadata(project_id, text, source_ref, None)
    }

    pub fn upsert_self_improvement_lesson_with_metadata(
        &self,
        project_id: &str,
        text: &str,
        source_ref: Option<&str>,
        rollback_metadata: Option<&Value>,
    ) -> Result<Value, DbError> {
        let pid = project_id.trim().to_string();
        if pid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_project_id",
                message: "projectId must not be empty".to_string(),
            });
        }
        let cleaned_text = sanitize_and_cap_lesson(text)?;
        let cleaned_source = source_ref
            .map(|s| sanitize_bounded_text(s, 200))
            .filter(|s| !s.is_empty());
        let cleaned_rollback = rollback_metadata.map(|v| sanitize_json_payload(v, 0));
        let dedup_key = normalize_lesson_dedup_key(&cleaned_text);
        let now = now_iso();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let forgotten: Option<String> = tx
                    .query_row(
                        "SELECT id FROM self_improvement_lessons
                         WHERE project_id = ?1 AND key = ?2 AND removed_at IS NOT NULL
                         LIMIT 1",
                        params![pid, dedup_key],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(forgotten_id) = forgotten {
                    return Ok(json!({
                        "id": forgotten_id,
                        "projectId": pid,
                        "key": dedup_key,
                        "forgotten": true,
                        "relearned": false,
                    }));
                }

                let existing: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT id, lesson, last_seen_at FROM self_improvement_lessons
                         WHERE project_id = ?1 AND key = ?2 AND removed_at IS NULL
                         LIMIT 1",
                        params![pid, dedup_key],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;

                if let Some((existing_id, existing_raw, existing_last_seen)) = existing {
                    let existing_val = serde_json::from_str::<Value>(&existing_raw).ok();
                    let existing_obj = existing_val.as_ref().and_then(Value::as_object);
                    let existing_created = existing_obj
                        .and_then(|v| v.get("createdAt").and_then(Value::as_str))
                        .map(ToString::to_string)
                        .unwrap_or_else(|| existing_last_seen.clone());
                    let explicit_occurrence_count = existing_obj
                        .and_then(|v| v.get("occurrenceCount").and_then(Value::as_u64));
                    let (
                        prev_occurrences,
                        mut occurrence_events,
                        unattributed_legacy,
                        unattributed_upper_bound,
                        legacy_count_lower_bound,
                    ) = if let Some(ev_arr) = existing_obj
                        .and_then(|v| v.get("occurrenceEvents").and_then(Value::as_array))
                    {
                        let list = parse_occurrence_events(ev_arr);
                        let prev_occ = explicit_occurrence_count
                            .unwrap_or(list.len() as u64)
                            .max(1);
                        let unattr = existing_obj
                            .and_then(|v| {
                                v.get("unattributedLegacyOccurrences")
                                    .and_then(Value::as_u64)
                            })
                            .unwrap_or(0);
                        let upper = existing_obj
                            .and_then(|v| {
                                v.get("unattributedLegacyUpperBoundAt")
                                    .and_then(Value::as_str)
                            })
                            .map(ToString::to_string);
                        let lower_bound = explicit_occurrence_count.is_none()
                            || existing_obj
                                .and_then(|v| {
                                    v.get("legacyOccurrenceCountLowerBound")
                                        .and_then(Value::as_bool)
                                })
                                .unwrap_or(false);
                        (prev_occ, list, unattr, upper, lower_bound)
                    } else if let Some(arr) = existing_obj
                        .and_then(|v| v.get("occurrenceTimestamps").and_then(Value::as_array))
                    {
                        let mut list = Vec::new();
                        let mut seen = HashSet::new();
                        for (idx, ts) in arr.iter().filter_map(Value::as_str).enumerate() {
                            if DateTime::parse_from_rfc3339(ts).is_ok() {
                                push_unique_occurrence_event(
                                    &mut list,
                                    &mut seen,
                                    format!("legacy-ts:{existing_id}:{idx}:{ts}"),
                                    ts.to_string(),
                                );
                            }
                        }
                        let prev_occ = explicit_occurrence_count
                            .unwrap_or(list.len() as u64)
                            .max(1);
                        let unattr = existing_obj
                            .and_then(|v| {
                                v.get("unattributedLegacyOccurrences")
                                    .and_then(Value::as_u64)
                            })
                            .unwrap_or(0);
                        let upper = existing_obj
                            .and_then(|v| {
                                v.get("unattributedLegacyUpperBoundAt")
                                    .and_then(Value::as_str)
                            })
                            .map(ToString::to_string);
                        let lower_bound = explicit_occurrence_count.is_none()
                            || existing_obj
                                .and_then(|v| {
                                    v.get("legacyOccurrenceCountLowerBound")
                                        .and_then(Value::as_bool)
                                })
                                .unwrap_or(false);
                        (prev_occ, list, unattr, upper, lower_bound)
                    } else {
                        let recovered = recover_legacy_occurrence_timestamps(
                            tx,
                            &existing_id,
                            existing_obj,
                            &existing_last_seen,
                            explicit_occurrence_count,
                        )?;
                        let upper = if recovered.unattributed_count > 0
                            || recovered.occurrence_count_is_lower_bound
                        {
                            Some(existing_last_seen)
                        } else {
                            None
                        };
                        (
                            recovered.effective_occurrence_count,
                            recovered.known_events,
                            recovered.unattributed_count,
                            upper,
                            recovered.occurrence_count_is_lower_bound,
                        )
                    };
                    let next_occurrences = prev_occurrences + 1;
                    let mut source_refs: Vec<String> = existing_obj
                        .and_then(|v| v.get("sourceRefs").and_then(Value::as_array))
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(ToString::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some(prev_src) =
                        existing_obj.and_then(|v| v.get("sourceRef").and_then(Value::as_str))
                    {
                        push_unique_bounded(&mut source_refs, prev_src.to_string(), 16);
                    }
                    if let Some(ref next_src) = cleaned_source {
                        push_unique_bounded(&mut source_refs, next_src.clone(), 16);
                    }
                    let effective_rollback = cleaned_rollback
                        .clone()
                        .or_else(|| existing_obj.and_then(|v| v.get("rollback")).cloned());
                    let kind = if effective_rollback.is_some()
                        || cleaned_text.starts_with("[rollback]")
                    {
                        Some("rollback")
                    } else {
                        existing_obj.and_then(|v| v.get("kind").and_then(Value::as_str))
                    };
                    let new_event_id = if kind == Some("rollback") {
                        let seq = append_event_on_conn(
                            tx,
                            None,
                            "self_improvement.rollback.recorded",
                            &json!({ "projectId": pid, "lessonId": existing_id }),
                        )?;
                        format!("event:{seq}")
                    } else {
                        format!("lesson-update:{existing_id}:{next_occurrences}:{now}")
                    };
                    let mut seen_event_ids: HashSet<String> = occurrence_events
                        .iter()
                        .map(|ev| ev.event_id.clone())
                        .collect();
                    push_unique_occurrence_event(
                        &mut occurrence_events,
                        &mut seen_event_ids,
                        new_event_id,
                        now.clone(),
                    );
                    if occurrence_events.len() > 512 {
                        let prune_cutoff = Utc::now() - Duration::days(30);
                        occurrence_events.retain(|ev| {
                            DateTime::parse_from_rfc3339(&ev.ts)
                                .map(|dt| dt.with_timezone(&Utc) >= prune_cutoff)
                                .unwrap_or(false)
                        });
                    }
                    let occurrence_timestamps: Vec<String> = occurrence_events
                        .iter()
                        .map(|ev| ev.ts.clone())
                        .collect();
                    let mut payload = json!({
                        "text": cleaned_text,
                        "sourceRef": cleaned_source,
                        "sourceRefs": source_refs,
                        "occurrenceCount": next_occurrences,
                        "occurrenceEvents": occurrence_events_to_json(&occurrence_events),
                        "occurrenceTimestamps": occurrence_timestamps,
                        "createdAt": existing_created,
                    });
                    if unattributed_legacy > 0 {
                        payload["unattributedLegacyOccurrences"] = json!(unattributed_legacy);
                    }
                    if legacy_count_lower_bound {
                        payload["legacyOccurrenceCountLowerBound"] = json!(true);
                    }
                    if (unattributed_legacy > 0 || legacy_count_lower_bound)
                        && let Some(ref upper) = unattributed_upper_bound
                    {
                        payload["unattributedLegacyUpperBoundAt"] = json!(upper);
                    }
                    if let Some(k) = kind {
                        payload["kind"] = json!(k);
                    }
                    if let Some(ref rb) = effective_rollback {
                        payload["rollback"] = rb.clone();
                    }
                    let encoded = serde_json::to_string(&payload)?;
                    tx.execute(
                        "UPDATE self_improvement_lessons SET lesson = ?3, last_seen_at = ?4
                         WHERE id = ?1 AND project_id = ?2",
                        params![existing_id, pid, encoded, now],
                    )?;
                    return Ok(json!({
                        "id": existing_id,
                        "projectId": pid,
                        "key": dedup_key,
                        "text": cleaned_text,
                        "sourceRef": cleaned_source,
                        "sourceRefs": payload["sourceRefs"],
                        "occurrenceCount": next_occurrences,
                        "occurrenceCountLowerBound": legacy_count_lower_bound,
                        "kind": kind,
                        "rollback": effective_rollback.unwrap_or(Value::Null),
                        "createdAt": existing_created,
                        "lastSeenAt": now,
                        "deduplicated": true,
                        "forgotten": false,
                    }));
                }

                let id = new_uuid();
                let mut source_refs: Vec<String> = Vec::new();
                if let Some(ref src) = cleaned_source {
                    source_refs.push(src.clone());
                }
                let kind = if cleaned_rollback.is_some() || cleaned_text.starts_with("[rollback]") {
                    Some("rollback")
                } else {
                    None
                };
                let initial_events = vec![OccurrenceEventRecord {
                    event_id: format!("lesson-created:{id}"),
                    ts: now.clone(),
                }];
                let mut payload = json!({
                    "text": cleaned_text,
                    "sourceRef": cleaned_source,
                    "sourceRefs": source_refs,
                    "occurrenceCount": 1,
                    "occurrenceEvents": occurrence_events_to_json(&initial_events),
                    "occurrenceTimestamps": [now],
                    "createdAt": now,
                });
                if let Some(k) = kind {
                    payload["kind"] = json!(k);
                }
                if let Some(ref rb) = cleaned_rollback {
                    payload["rollback"] = rb.clone();
                }
                let encoded = serde_json::to_string(&payload)?;
                tx.execute(
                    "INSERT INTO self_improvement_lessons (id, project_id, key, lesson, last_seen_at, removed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                    params![id, pid, dedup_key, encoded, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "self_improvement.lesson.created",
                    &json!({ "projectId": pid, "lessonId": id, "kind": kind }),
                )?;
                Ok(json!({
                    "id": id,
                    "projectId": pid,
                    "key": dedup_key,
                    "text": cleaned_text,
                    "sourceRef": cleaned_source,
                    "sourceRefs": payload["sourceRefs"],
                    "occurrenceCount": 1,
                    "occurrenceCountLowerBound": false,
                    "kind": kind,
                    "rollback": cleaned_rollback.unwrap_or(Value::Null),
                    "createdAt": now,
                    "lastSeenAt": now,
                    "deduplicated": false,
                    "forgotten": false,
                }))
            })
        })
    }

    pub fn append_harness_issue_dedup(
        &self,
        session_id: Option<&str>,
        payload: &Value,
    ) -> Result<(i64, bool), DbError> {
        let payload_str = serde_json::to_string(payload)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing_seq: Option<i64> = tx
                    .query_row(
                        "SELECT seq FROM events
                         WHERE type = 'self_improvement.harness_issue'
                           AND session_id IS ?1
                           AND payload = ?2
                         ORDER BY seq ASC
                         LIMIT 1",
                        params![session_id, payload_str],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(seq) = existing_seq {
                    return Ok((seq, true));
                }
                let seq = append_event_on_conn(
                    tx,
                    session_id,
                    "self_improvement.harness_issue",
                    payload,
                )?;
                Ok((seq, false))
            })
        })
    }

    pub fn forget_self_improvement_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<bool, DbError> {
        let pid = project_id.trim().to_string();
        let lid = lesson_id.trim().to_string();
        if pid.is_empty() || lid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "projectId and lessonId are required".to_string(),
            });
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE self_improvement_lessons SET removed_at = ?3
                     WHERE id = ?1 AND project_id = ?2 AND removed_at IS NULL",
                    params![lid, pid, now],
                )?;
                if changed > 0 {
                    append_event_on_conn(
                        tx,
                        None,
                        "self_improvement.lesson.forgotten",
                        &json!({ "projectId": pid, "lessonId": lid }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn proposals_preserve_dismissed_and_reject_promotion_stages() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let seeded = db
            .upsert_self_improvement_proposals(
                "proj-1",
                &[json!({
                    "proposalId": "prop_abc123",
                    "kind": "lx_experience_draft",
                    "deviceClass": "B",
                    "proposalStatus": "proposed",
                    "provenance": "ledger",
                    "cue": "When editing Rust routes",
                    "lesson": "Run clippy with -D warnings",
                    "evidence": "2 rework rounds",
                    "removeWhen": "5 clean done runs",
                    "modelObserved": null
                })],
            )
            .expect("seed proposals");
        assert_eq!(seeded.len(), 1);
        assert_eq!(seeded[0]["status"], "proposed");
        assert_eq!(seeded[0]["reviewStatus"], "inconclusive");

        let dismissed = db
            .update_self_improvement_proposal(
                "proj-1",
                "prop_abc123",
                &ProposalAuditUpdate {
                    status: Some("dismissed"),
                    ..Default::default()
                },
            )
            .expect("dismiss proposal");
        assert_eq!(dismissed["status"], "dismissed");

        let refreshed = db
            .upsert_self_improvement_proposals(
                "proj-1",
                &[json!({
                    "proposalId": "prop_abc123",
                    "kind": "lx_experience_draft",
                    "deviceClass": "B",
                    "proposalStatus": "proposed",
                    "provenance": "ledger",
                    "cue": "When editing Rust routes",
                    "lesson": "Updated lesson text",
                    "evidence": "3 rework rounds",
                    "removeWhen": "5 clean done runs",
                    "modelObserved": "model-a"
                })],
            )
            .expect("refresh proposals");
        assert_eq!(refreshed[0]["status"], "dismissed");

        for stage in ["staged", "local", "team", "promote", "auto_promote"] {
            let err = db
                .update_self_improvement_proposal(
                    "proj-1",
                    "prop_abc123",
                    &ProposalAuditUpdate {
                        status: Some(stage),
                        ..Default::default()
                    },
                )
                .expect_err("promotion stage must fail closed");
            assert!(matches!(
                err,
                DbError::Forbidden {
                    code: "promotion_gated_by_m7_g7",
                    ..
                }
            ));
        }
    }

    #[test]
    fn proposal_composite_pk_isolates_projects_with_same_proposal_id() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        db.upsert_self_improvement_proposals(
            "proj-b",
            &[json!({
                "proposalId": "prop_shared_id",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "proposalStatus": "proposed",
                "provenance": "ledger",
                "cue": "Project B cue",
                "lesson": "Project B lesson",
                "evidence": "Project B evidence",
                "removeWhen": "Project B remove",
                "modelObserved": "model-b"
            })],
        )
        .expect("seed proj-b");

        db.upsert_self_improvement_proposals(
            "proj-a",
            &[json!({
                "proposalId": "prop_shared_id",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "proposalStatus": "proposed",
                "provenance": "ledger",
                "cue": "Project A cue",
                "lesson": "Project A lesson",
                "evidence": "Project A evidence",
                "removeWhen": "Project A remove",
                "modelObserved": "model-a"
            })],
        )
        .expect("seed proj-a");

        let proj_b = db
            .get_self_improvement_proposal("proj-b", "prop_shared_id")
            .expect("get proj-b");
        let proj_a = db
            .get_self_improvement_proposal("proj-a", "prop_shared_id")
            .expect("get proj-a");
        assert_eq!(proj_b["lesson"], "Project B lesson");
        assert_eq!(proj_b["modelObserved"], "model-b");
        assert_eq!(proj_a["lesson"], "Project A lesson");
        assert_eq!(proj_a["modelObserved"], "model-a");
    }

    #[test]
    fn proposal_upsert_redacts_secrets_and_bounds_all_text_fields() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let upserted = db
            .upsert_self_improvement_proposals(
                "proj-sec",
                &[json!({
                    "proposalId": "prop_secret_check",
                    "kind": "lx_experience_draft",
                    "deviceClass": "B",
                    "proposalStatus": "proposed",
                    "provenance": "ledger",
                    "cue": "When calling Bearer topSecretToken999999",
                    "lesson": "Avoid api_key=sk-1234567890abcdef123456 in logs",
                    "evidence": ["password=mySuperSecret123 leaked"],
                    "removeWhen": "Once token=ghp_1234567890abcdef123456 is rotated",
                    "suggestedHumanCommand": "af skill detach lx-test --token=secretValue99999",
                    "modelObserved": "model-a"
                })],
            )
            .expect("upsert secret proposal");
        assert_eq!(upserted[0]["cue"], "When calling Bearer [REDACTED]");
        assert_eq!(upserted[0]["lesson"], "Avoid api_key=[REDACTED] in logs");
        assert_eq!(
            upserted[0]["evidence"],
            json!(["password=[REDACTED] leaked"])
        );
        assert_eq!(
            upserted[0]["removeWhen"],
            "Once token=[REDACTED] is rotated"
        );
        assert_eq!(
            upserted[0]["suggestedCommand"],
            "af skill detach lx-test --token=[REDACTED]"
        );
        let encoded = serde_json::to_string(&upserted[0]).expect("serialize");
        for secret in [
            "topSecretToken999999",
            "sk-1234567890abcdef123456",
            "mySuperSecret123",
            "ghp_1234567890abcdef123456",
            "secretValue99999",
        ] {
            assert!(
                !encoded.contains(secret),
                "Persisted proposal must not retain secret '{secret}'"
            );
        }
        assert!(af_redact::inspect_text_clean(&encoded).is_ok());
    }

    #[test]
    fn lessons_use_dedicated_table_redact_secrets_cap_300_chars_and_never_relearn_forgotten() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

        let raw_secret = "Use Bearer superSecretToken123456 and api_key=sk-1234567890abcdef123456 with password=myPassWord99 when testing auth";
        let added = db
            .upsert_self_improvement_lesson("proj-1", raw_secret, Some("review#1"))
            .expect("add lesson");
        let saved_text = added["text"].as_str().expect("text");
        assert!(!saved_text.contains("superSecretToken123456"));
        assert!(!saved_text.contains("sk-1234567890abcdef123456"));
        assert!(!saved_text.contains("myPassWord99"));
        assert_eq!(
            saved_text,
            "Use Bearer [REDACTED] and api_key=[REDACTED] with password=[REDACTED] when testing auth"
        );
        assert!(af_redact::inspect_text_clean(saved_text).is_ok());

        let factory_count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM factory_lessons", [], |r| r.get(0))?)
            })
            .expect("count factory_lessons");
        assert_eq!(factory_count, 0);

        let long_text = "가".repeat(350);
        let capped = db
            .upsert_self_improvement_lesson("proj-1", &long_text, None)
            .expect("capped lesson");
        assert_eq!(
            capped["text"].as_str().expect("text").chars().count(),
            MAX_SELF_IMPROVEMENT_LESSON_CHARS
        );

        let first = db
            .upsert_self_improvement_lesson("proj-1", "Always validate input paths", None)
            .expect("first");
        let dup = db
            .upsert_self_improvement_lesson("proj-1", "  always   validate input paths! ", None)
            .expect("dup");
        assert_eq!(first["id"], dup["id"]);
        assert_eq!(dup["deduplicated"], true);

        let lesson_id = first["id"].as_str().expect("id");
        assert!(
            db.forget_self_improvement_lesson("proj-1", lesson_id)
                .expect("forget")
        );
        assert!(
            !db.forget_self_improvement_lesson("proj-1", lesson_id)
                .expect("forget twice returns false")
        );

        let relearn = db
            .upsert_self_improvement_lesson("proj-1", "Always validate input paths", None)
            .expect("relearn blocked");
        assert_eq!(relearn["forgotten"], true);
        assert_eq!(relearn["relearned"], false);

        let listed = db.list_self_improvement_lessons("proj-1").expect("list");
        assert!(!listed.iter().any(|item| item["id"] == lesson_id));
    }

    #[test]
    fn rd837_legacy_authorless_proposal_ledger_promotion_clears_approval_and_blocks_non_ledger() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO self_improvement_proposals (
                    id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                    remove_when, model_observed, review_status, target_path,
                    suggested_command, source_run_ids_json, payload_json, created_at, updated_at
                 ) VALUES (
                    'prop-main-authorless', 'proj-rd-auth', 'lx_experience_draft', 'B', 'proposed',
                    'legacy cue', 'legacy lesson', '[\"ev-1\"]',
                    'legacy rw', 'model-v1', 'reviewed', '.agent-flow/lessons/lx-main/EXPERIENCE.md',
                    NULL, '[\"run-1\"]',
                    '{\"category\":\"skills\",\"recommendationCode\":\"main_budget\",\"provenance\":\"ledger\",\"targetSurface\":\"skills\",\"lessonId\":\"lx-main\",\"approvedBy\":\"stale-approver\",\"reviewedBy\":\"stale-approver\"}',
                    '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'
                 )",
                [],
            )?;
            Ok(())
        })
        .expect("seed main authorless proposal with stale approval");

        let after_client = db
            .upsert_self_improvement_proposals(
                "proj-rd-auth",
                &[json!({
                    "proposalId": "prop-main-authorless",
                    "kind": "lx_experience_draft",
                    "deviceClass": "B",
                    "category": "skills",
                    "recommendationCode": "main_budget",
                    "targetLessonPath": ".agent-flow/lessons/lx-main/EXPERIENCE.md",
                    "targetSurface": "skills",
                    "lessonId": "lx-main",
                    "cue": "legacy cue",
                    "lesson": "legacy lesson",
                    "removeWhen": "legacy rw",
                    "provenance": "client",
                    "authorId": "system:af_retro",
                    "evidence": ["ev-client"],
                })],
            )
            .expect("client upsert on authorless row");
        assert!(after_client[0]["payload"].get("authorId").is_none());
        assert!(after_client[0]["approvedBy"].is_null());
        assert_eq!(after_client[0]["reviewStatus"], "inconclusive");
        assert_eq!(after_client[0]["lifecyclePhase"], "hypothesis");

        let after_ledger = db
            .upsert_self_improvement_proposals(
                "proj-rd-auth",
                &[json!({
                    "proposalId": "prop-main-authorless",
                    "kind": "lx_experience_draft",
                    "deviceClass": "B",
                    "category": "skills",
                    "recommendationCode": "main_budget",
                    "targetLessonPath": ".agent-flow/lessons/lx-main/EXPERIENCE.md",
                    "targetSurface": "skills",
                    "lessonId": "lx-main",
                    "cue": "legacy cue",
                    "lesson": "legacy lesson",
                    "removeWhen": "legacy rw",
                    "provenance": "ledger",
                    "modelObserved": "model-v1",
                    "authorId": "system:af_retro",
                    "evidence": ["ev-ledger"],
                })],
            )
            .expect("ledger upsert promotes authorless row");
        assert_eq!(after_ledger[0]["payload"]["authorId"], "system:af_retro");
        assert!(after_ledger[0]["approvedBy"].is_null());
        assert!(after_ledger[0]["payload"].get("approvedBy").is_none());
        assert_eq!(after_ledger[0]["reviewStatus"], "pending_human_review");
        assert_eq!(after_ledger[0]["lifecyclePhase"], "hypothesis");

        db.upsert_self_improvement_proposals(
            "proj-rd-auth",
            &[json!({
                "proposalId": "prop-human-owned",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "category": "skills",
                "recommendationCode": "human_owned_code",
                "targetLessonPath": ".agent-flow/lessons/lx-human/EXPERIENCE.md",
                "targetSurface": "skills",
                "lessonId": "lx-human",
                "cue": "human cue",
                "lesson": "human lesson",
                "removeWhen": "human rw",
                "provenance": "ledger",
                "modelObserved": "model-v1",
                "authorId": "desktop_owner:alice",
                "evidence": ["ev-h1"],
            })],
        )
        .expect("seed human authored row");
        let after_ledger_human = db
            .upsert_self_improvement_proposals(
                "proj-rd-auth",
                &[json!({
                    "proposalId": "prop-human-owned",
                    "kind": "lx_experience_draft",
                    "deviceClass": "B",
                    "category": "skills",
                    "recommendationCode": "human_owned_code",
                    "targetLessonPath": ".agent-flow/lessons/lx-human/EXPERIENCE.md",
                    "targetSurface": "skills",
                    "lessonId": "lx-human",
                    "cue": "human cue",
                    "lesson": "human lesson",
                    "removeWhen": "human rw",
                    "provenance": "ledger",
                    "modelObserved": "model-v1",
                    "authorId": "system:af_retro",
                    "evidence": ["ev-h2"],
                })],
            )
            .expect("ledger refresh preserves existing human author");
        let human_row = after_ledger_human
            .iter()
            .find(|r| r["id"] == "prop-human-owned")
            .expect("human row present");
        assert_eq!(human_row["payload"]["authorId"], "desktop_owner:alice");
    }

    #[test]
    fn r2_patch_invalidation_non_approval_review_clearing_snapshot_guard_and_lesson_defaults() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let base_prop = json!({
            "proposalId": "prop-r2-guard",
            "kind": "lx_experience_draft",
            "deviceClass": "B",
            "category": "skills",
            "recommendationCode": "r2_guard_code",
            "targetLessonPath": ".agent-flow/lessons/lx-r2/EXPERIENCE.md",
            "targetSurface": "skills",
            "lessonId": "lx-r2",
            "cue": "When verify fails",
            "lesson": "Initial guidance",
            "removeWhen": "5 clean runs",
            "provenance": "ledger",
            "modelObserved": "model-v1",
            "authorId": "system:af_retro",
            "evidence": ["ev-1"],
        });
        db.upsert_self_improvement_proposals("proj-r2", std::slice::from_ref(&base_prop))
            .expect("seed proposal");

        let approve_record = json!({
            "authorId": "system:af_retro",
            "authenticatedActor": "reviewer-1",
            "reviewerId": "reviewer-1",
            "decision": "approve_draft",
        });
        let approved = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &approve_record,
                "reviewed",
                None,
            )
            .expect("approve");
        assert_eq!(approved["approvedBy"], "reviewer-1");
        assert_eq!(approved["reviewStatus"], "reviewed");
        assert_eq!(approved["lifecyclePhase"], "verification");

        let patched_lesson = db
            .update_self_improvement_proposal(
                "proj-r2",
                "prop-r2-guard",
                &ProposalAuditUpdate {
                    lesson: Some("Modified guidance after approval"),
                    actor: Some("owner-1"),
                    ..Default::default()
                },
            )
            .expect("patch lesson");
        assert!(patched_lesson["approvedBy"].is_null());
        assert!(patched_lesson["payload"].get("approvedBy").is_none());
        assert_eq!(patched_lesson["reviewStatus"], "pending_human_review");
        assert_eq!(patched_lesson["lifecyclePhase"], "hypothesis");
        assert_eq!(
            patched_lesson["payload"]["reviewHistory"]
                .as_array()
                .expect("history")
                .len(),
            1
        );

        let reapproved_1 = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &approve_record,
                "reviewed",
                None,
            )
            .expect("reapprove 1");
        assert_eq!(reapproved_1["approvedBy"], "reviewer-1");
        assert_eq!(reapproved_1["lifecyclePhase"], "verification");

        let patched_rw = db
            .update_self_improvement_proposal(
                "proj-r2",
                "prop-r2-guard",
                &ProposalAuditUpdate {
                    remove_when: Some("10 clean runs"),
                    actor: Some("owner-1"),
                    ..Default::default()
                },
            )
            .expect("patch remove_when");
        assert!(patched_rw["approvedBy"].is_null());
        assert_eq!(patched_rw["reviewStatus"], "pending_human_review");
        assert_eq!(patched_rw["lifecyclePhase"], "hypothesis");

        let reapproved_2 = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &approve_record,
                "reviewed",
                None,
            )
            .expect("reapprove 2");
        assert_eq!(reapproved_2["approvedBy"], "reviewer-1");

        let dismissed = db
            .update_self_improvement_proposal(
                "proj-r2",
                "prop-r2-guard",
                &ProposalAuditUpdate {
                    status: Some("dismissed"),
                    actor: Some("owner-2"),
                    cancel_reason: Some("Paused"),
                    ..Default::default()
                },
            )
            .expect("dismiss");
        assert_eq!(dismissed["status"], "dismissed");
        assert!(dismissed["approvedBy"].is_null());
        assert_eq!(dismissed["lifecyclePhase"], "hypothesis");

        let reopened = db
            .update_self_improvement_proposal(
                "proj-r2",
                "prop-r2-guard",
                &ProposalAuditUpdate {
                    status: Some("proposed"),
                    actor: Some("owner-2"),
                    ..Default::default()
                },
            )
            .expect("reopen");
        assert_eq!(reopened["status"], "proposed");
        assert!(reopened["approvedBy"].is_null());
        assert_eq!(reopened["reviewStatus"], "pending_human_review");
        assert_eq!(reopened["lifecyclePhase"], "hypothesis");

        let reapproved_3 = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &approve_record,
                "reviewed",
                None,
            )
            .expect("reapprove 3");
        assert_eq!(reapproved_3["approvedBy"], "reviewer-1");
        assert_eq!(reapproved_3["lifecyclePhase"], "verification");

        let more_ev = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &json!({
                    "authorId": "system:af_retro",
                    "authenticatedActor": "reviewer-2",
                    "reviewerId": "reviewer-2",
                    "decision": "request_more_evidence",
                }),
                "reviewed",
                None,
            )
            .expect("request more evidence");
        assert!(more_ev["approvedBy"].is_null());
        assert!(more_ev["payload"].get("approvedBy").is_none());
        assert!(more_ev["payload"].get("approvedAt").is_none());
        assert_eq!(more_ev["reviewedBy"], "reviewer-2");
        assert_eq!(more_ev["lifecyclePhase"], "hypothesis");

        let mut refresh_same = base_prop;
        refresh_same["lesson"] = json!("Modified guidance after approval");
        refresh_same["removeWhen"] = json!("10 clean runs");
        refresh_same["evidence"] = json!(["ev-2"]);
        let after_refresh = db
            .upsert_self_improvement_proposals("proj-r2", &[refresh_same])
            .expect("refresh after non-approval");
        assert!(after_refresh[0]["approvedBy"].is_null());
        assert_eq!(after_refresh[0]["reviewStatus"], "pending_human_review");
        assert_eq!(after_refresh[0]["lifecyclePhase"], "hypothesis");

        let reapproved_4 = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &approve_record,
                "reviewed",
                None,
            )
            .expect("reapprove 4");
        let stale_snapshot_err = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &json!({
                    "authorId": "system:af_retro",
                    "authenticatedActor": "reviewer-2",
                    "reviewerId": "reviewer-2",
                    "decision": "approve_draft",
                    "expectedSnapshot": {
                        "updatedAt": "1999-01-01T00:00:00Z",
                        "deviceClass": reapproved_4["deviceClass"],
                        "modelObserved": reapproved_4["modelObserved"],
                        "provenance": "ledger",
                        "authorId": "system:af_retro",
                        "cue": reapproved_4["cue"],
                        "lesson": reapproved_4["lesson"],
                        "removeWhen": reapproved_4["removeWhen"],
                    }
                }),
                "reviewed",
                None,
            )
            .expect_err("stale snapshot must be rejected");
        assert!(matches!(
            stale_snapshot_err,
            DbError::Conflict {
                code: "proposal_modified_during_review",
                ..
            }
        ));

        let rejected = db
            .record_proposal_review(
                "proj-r2",
                "prop-r2-guard",
                &json!({
                    "authorId": "system:af_retro",
                    "authenticatedActor": "reviewer-2",
                    "reviewerId": "reviewer-2",
                    "decision": "reject",
                    "reason": "Not reproducible",
                }),
                "reviewed",
                Some("dismissed"),
            )
            .expect("reject approved proposal");
        assert_eq!(rejected["status"], "dismissed");
        assert!(rejected["approvedBy"].is_null());
        assert!(rejected["payload"].get("approvedBy").is_none());
        assert!(rejected["payload"].get("approvedAt").is_none());
        assert_eq!(rejected["lifecyclePhase"], "hypothesis");

        let inserted_lesson = db
            .upsert_self_improvement_lesson_with_metadata(
                "proj-r2",
                "[rollback] Fresh rollback insert check",
                Some("sess-r2:1"),
                None,
            )
            .expect("insert fresh rollback");
        assert_eq!(inserted_lesson["occurrenceCount"], 1);
        assert_eq!(inserted_lesson["occurrenceCountLowerBound"], false);

        let five_days_ago = (Utc::now() - Duration::days(5)).to_rfc3339();
        let legacy_no_created_text = "[rollback] Legacy row missing createdAt";
        let legacy_no_created_key = normalize_lesson_dedup_key(legacy_no_created_text);
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO self_improvement_lessons (id, project_id, key, lesson, last_seen_at, removed_at)
                 VALUES ('leg-no-created', 'proj-r2', ?1, ?2, ?3, NULL)",
                params![
                    legacy_no_created_key,
                    json!({ "text": legacy_no_created_text, "sourceRef": "sess-leg:1" }).to_string(),
                    five_days_ago,
                ],
            )?;
            Ok(())
        })
        .expect("seed legacy row without createdAt");
        let upserted_no_created = db
            .upsert_self_improvement_lesson_with_metadata(
                "proj-r2",
                legacy_no_created_text,
                Some("sess-leg:2"),
                None,
            )
            .expect("upsert legacy row missing createdAt");
        assert_eq!(upserted_no_created["createdAt"], five_days_ago);
    }
}
