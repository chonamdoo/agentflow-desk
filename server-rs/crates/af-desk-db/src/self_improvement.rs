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

fn resolve_lifecycle_phase(kind: &str, payload: &Value, review_status: &str) -> &'static str {
    if payload.get("lastReplay").is_some_and(|v| v.is_object())
        || payload
            .get("replayCount")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 0)
        || review_status == "reviewed"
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
    let payload: Value = serde_json::from_str(&payload_raw).unwrap_or_else(|_| json!({}));
    let provenance = payload
        .get("provenance")
        .and_then(Value::as_str)
        .unwrap_or("client");
    let effective_review_status = resolve_review_status(
        model_observed.as_deref(),
        Some(&review_status),
        Some(provenance),
    );
    let lifecycle_phase = resolve_lifecycle_phase(&kind, &payload, &effective_review_status);
    let report_count = payload
        .get("reportCount")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let approved_by = payload.get("approvedBy").cloned().unwrap_or(Value::Null);
    let reviewed_by = payload.get("reviewedBy").cloned().unwrap_or(Value::Null);
    let reviewed_at = payload.get("reviewedAt").cloned().unwrap_or(Value::Null);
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
    let (text, source_ref, source_refs, created_at, occurrence_count, kind, rollback) =
        match parsed.as_ref().and_then(Value::as_object) {
            Some(obj) => (
                obj.get("text")
                    .or_else(|| obj.get("lesson"))
                    .and_then(Value::as_str)
                    .unwrap_or(&raw_lesson)
                    .to_string(),
                obj.get("sourceRef")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                obj.get("sourceRefs").cloned().unwrap_or_else(|| json!([])),
                obj.get("createdAt")
                    .and_then(Value::as_str)
                    .unwrap_or(&last_seen_at)
                    .to_string(),
                obj.get("occurrenceCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(1),
                obj.get("kind")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                obj.get("rollback").cloned().unwrap_or(Value::Null),
            ),
            None => (
                raw_lesson,
                None,
                json!([]),
                last_seen_at.clone(),
                1,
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

fn preserve_audit_fields(existing: &Value, target: &mut Value) {
    let Some(src_obj) = existing.as_object() else {
        return;
    };
    let Some(dst_obj) = target.as_object_mut() else {
        return;
    };
    for key in [
        "authorId",
        "approvedBy",
        "approvedAt",
        "reviewedBy",
        "reviewedAt",
        "reviewDecision",
        "lastReview",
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
                    let existing_row: Option<(String, String, String, String, String, String, String)> =
                        tx.query_row(
                            "SELECT id, kind, status, review_status, evidence_json, source_run_ids_json, payload_json
                             FROM self_improvement_proposals
                             WHERE project_id = ?1 AND id = ?2
                             LIMIT 1",
                            params![pid, id],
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
                                "SELECT id, kind, status, review_status, evidence_json, source_run_ids_json, payload_json
                                 FROM self_improvement_proposals
                                 WHERE project_id = ?1
                                   AND kind IN ('defect_or_design_change', 'gate_first_note', 'lx_experience_draft')
                                   AND lower(COALESCE(json_extract(payload_json, '$.category'), '')) = ?2
                                   AND COALESCE(json_extract(payload_json, '$.recommendationCode'), '') = ?3
                                 ORDER BY created_at ASC, id ASC
                                 LIMIT 1",
                                params![pid, cat, code],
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
                            .optional()
                            .ok()
                            .flatten()
                        });
                    if existing_row
                        .as_ref()
                        .is_some_and(|(_, existing_kind, ..)| existing_kind == "impossible_task")
                    {
                        continue;
                    }
                    let effective_id = existing_row
                        .as_ref()
                        .map(|(eid, ..)| eid.as_str())
                        .unwrap_or(id);
                    let effective_status = if existing_row
                        .as_ref()
                        .is_some_and(|(_, _, st, ..)| st == "dismissed")
                    {
                        "dismissed"
                    } else {
                        validated_status
                    };
                    let device_class = proposal
                        .get("deviceClass")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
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
                    let incoming_review_status = existing_row
                        .as_ref()
                        .map(|(_, _, _, existing_rs, ..)| existing_rs.as_str())
                        .filter(|rs| *rs == "reviewed")
                        .or_else(|| proposal.get("reviewStatus").and_then(Value::as_str));
                    let review_status = resolve_review_status(
                        model_observed.as_deref(),
                        incoming_review_status,
                        Some(provenance),
                    );
                    let target_path = normalize_opt_nonempty(
                        proposal
                            .get("targetLessonPath")
                            .or_else(|| proposal.get("targetPath"))
                            .and_then(Value::as_str),
                    )
                    .map(|p| sanitize_bounded_text(&p, 260))
                    .filter(|p| !p.is_empty());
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

                    let (merged_evidence, merged_runs) = if let Some((
                        _,
                        _,
                        _,
                        _,
                        ref existing_ev_raw,
                        ref existing_runs_raw,
                        ref existing_payload_raw,
                    )) = existing_row
                    {
                        let existing_payload: Value =
                            serde_json::from_str(existing_payload_raw)
                                .unwrap_or_else(|_| json!({}));
                        let mut ev_list = parse_string_vec_json(existing_ev_raw);
                        let mut new_ev_added = 0u64;
                        for ev in incoming_evidence {
                            let before = ev_list.len();
                            push_unique_bounded(&mut ev_list, ev, MAX_PROPOSAL_EVIDENCE_ITEMS);
                            if ev_list.len() > before {
                                new_ev_added += 1;
                            }
                        }
                        let mut runs_list = parse_string_vec_json(existing_runs_raw);
                        for run_id in incoming_runs {
                            push_unique_bounded(&mut runs_list, run_id, 64);
                        }
                        let batch_reports = proposal
                            .get("batchReportCount")
                            .and_then(Value::as_u64)
                            .or_else(|| {
                                if proposal.get("reinforcedFromProposalId").is_some_and(|v| !v.is_null()) {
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
                            .unwrap_or_else(|| (ev_list.len() as u64).max(1));
                        let next_recurrence = prev_recurrence.saturating_add(new_ev_added);
                        if let Some(obj) = sanitized_payload.as_object_mut() {
                            obj.insert("proposalId".to_string(), json!(effective_id));
                            obj.insert("evidenceHistory".to_string(), json!(ev_list));
                            obj.insert("sourceRunIds".to_string(), json!(runs_list));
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
                        preserve_audit_fields(&existing_payload, &mut sanitized_payload);
                        (ev_list, runs_list)
                    } else {
                        let initial_reports = proposal
                            .get("batchReportCount")
                            .and_then(Value::as_u64)
                            .or_else(|| proposal.get("reportCount").and_then(Value::as_u64))
                            .unwrap_or(1)
                            .max(1);
                        if let Some(obj) = sanitized_payload.as_object_mut() {
                            obj.entry("reportCount".to_string())
                                .or_insert_with(|| json!(initial_reports));
                            obj.entry("duplicateReportCount".to_string())
                                .or_insert_with(|| json!(initial_reports.saturating_sub(1)));
                            obj.entry("authorId".to_string())
                                .or_insert_with(|| json!("system:ledger"));
                        }
                        (incoming_evidence, incoming_runs)
                    };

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
            obj.insert("firstReportedAt".to_string(), json!(now));
            obj.insert("lastReportedAt".to_string(), json!(now));
            obj.insert("lifecyclePhase".to_string(), json!("hypothesis"));
            obj.insert("autoDeployBlocked".to_string(), json!(true));
            obj.entry("authorId".to_string())
                .or_insert_with(|| json!("system:impossible"));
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
                    let mut merged_evidence = parse_string_vec_json(&existing_ev_raw);
                    for ev in &evidence_items {
                        push_unique_bounded(
                            &mut merged_evidence,
                            ev.clone(),
                            MAX_PROPOSAL_EVIDENCE_ITEMS,
                        );
                    }
                    let mut merged_runs = parse_string_vec_json(&existing_runs_raw);
                    for run_id in &incoming_run_ids {
                        push_unique_bounded(&mut merged_runs, run_id.clone(), 64);
                    }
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
                    if let Some(obj) = payload_val.as_object_mut() {
                        obj.insert("reportCount".to_string(), json!(next_report_count));
                        obj.insert("duplicateReportCount".to_string(), json!(next_dup_count));
                        obj.insert("lastReportedAt".to_string(), json!(now));
                        obj.insert("evidence".to_string(), json!(merged_evidence));
                        obj.insert("sourceRunIds".to_string(), json!(merged_runs));
                    }
                    let next_ev_json = serde_json::to_string(&merged_evidence)?;
                    let next_runs_json = serde_json::to_string(&merged_runs)?;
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
                let existing: Option<(String, String, String, String, String)> = tx
                    .query_row(
                        "SELECT kind, status, lesson, remove_when, payload_json
                         FROM self_improvement_proposals
                         WHERE project_id = ?1 AND id = ?2",
                        params![pid, prop_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()?;
                let Some((cur_kind, cur_status, cur_lesson, cur_remove_when, cur_payload_raw)) =
                    existing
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
                let next_lesson = redacted_lesson.unwrap_or(cur_lesson);
                let next_remove_when = cleaned_remove_when.unwrap_or(cur_remove_when);
                let mut payload_val: Value =
                    serde_json::from_str(&cur_payload_raw).unwrap_or_else(|_| json!({}));
                if !payload_val.is_object() {
                    payload_val = json!({});
                }
                if let Some(obj) = payload_val.as_object_mut() {
                    if let Some(ref rc) = validated_reason_category {
                        obj.insert("reasonCategory".to_string(), json!(rc));
                    }
                    if cur_status != "dismissed" && next_status == "dismissed" {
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
                    } else if cur_status == "dismissed" && next_status != "dismissed" {
                        let actor_label = cleaned_actor
                            .clone()
                            .unwrap_or_else(|| "unknown".to_string());
                        obj.insert("reopenedBy".to_string(), json!(actor_label));
                        obj.insert("reopenedAt".to_string(), json!(now));
                    }
                }
                let next_payload_json = serde_json::to_string(&payload_val)?;
                tx.execute(
                    "UPDATE self_improvement_proposals
                     SET status = ?3, lesson = ?4, remove_when = ?5, payload_json = ?6, updated_at = ?7
                     WHERE project_id = ?1 AND id = ?2",
                    params![
                        pid,
                        prop_id,
                        next_status,
                        next_lesson,
                        next_remove_when,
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
                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT status, payload_json
                         FROM self_improvement_proposals
                         WHERE project_id = ?1 AND id = ?2",
                        params![pid, prop_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((cur_status, cur_payload_raw)) = existing else {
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
                    } else if decision.as_deref() == Some("reject")
                        && effective_status == "dismissed"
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
            let effective_pr_key = attempt
                .target_pr_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .or_else(|| {
                    attempt
                        .same_pr_flag
                        .then(|| source_pr.clone().unwrap_or_else(|| "__same_pr__".to_string()))
                });

            if let Some(ref pr_key) = effective_pr_key {
                let is_source_pr = attempt.same_pr_flag || source_pr.as_deref() == Some(pr_key);
                let base_attempts = if is_source_pr { rounds_attempted } else { 0 };
                let prior_replays = payload_val
                    .get("samePrReplayCounts")
                    .and_then(|m| m.get(pr_key))
                    .and_then(Value::as_u64)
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
            let mut recent_7d_rollback_events = 0u64;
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
                let occurrences = obj
                    .get("occurrenceCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                let recent_occurrences = if let Some(ts_arr) =
                    obj.get("occurrenceTimestamps").and_then(Value::as_array)
                {
                    ts_arr
                        .iter()
                        .filter_map(Value::as_str)
                        .filter_map(|s| DateTime::parse_from_rfc3339(s).ok())
                        .filter(|dt| dt.with_timezone(&Utc) >= cutoff)
                        .count() as u64
                } else if is_recent {
                    1
                } else {
                    0
                };
                distinct_rollback_lessons += 1;
                total_rollback_events += occurrences;
                recent_7d_rollback_events += recent_occurrences;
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
                rollback_incidents.push(json!({
                    "lessonId": lesson_id,
                    "originSessionId": origin_session_id,
                    "checkpoint": checkpoint,
                    "cause": cause,
                    "occurrenceCount": occurrences,
                    "recent7dOccurrenceCount": recent_occurrences,
                    "sourceRef": source_ref,
                    "sourceRefs": source_refs,
                    "affectedFiles": affected_files,
                    "lastSeenAt": last_seen_at,
                }));
            }
            let threshold = 5;
            Ok(json!({
                "activeLessonCount": active,
                "recent7dLessonCount": recent,
                "weeklyThreshold": threshold,
                "tightenVerificationRecommended": recent >= threshold,
                "rollbackFrequency": {
                    "totalRollbackEvents": total_rollback_events,
                    "distinctRollbackLessons": distinct_rollback_lessons,
                    "recent7dRollbackEvents": recent_7d_rollback_events,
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
                        .unwrap_or_else(|| now.clone());
                    let next_occurrences = existing_obj
                        .and_then(|v| v.get("occurrenceCount").and_then(Value::as_u64))
                        .unwrap_or(1)
                        + 1;
                    let mut occurrence_timestamps: Vec<String> = existing_obj
                        .and_then(|v| v.get("occurrenceTimestamps").and_then(Value::as_array))
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(ToString::to_string)
                                .collect()
                        })
                        .unwrap_or_else(|| vec![existing_last_seen]);
                    occurrence_timestamps.push(now.clone());
                    if occurrence_timestamps.len() > 512 {
                        let prune_cutoff = Utc::now() - Duration::days(30);
                        occurrence_timestamps.retain(|ts| {
                            DateTime::parse_from_rfc3339(ts)
                                .map(|dt| dt.with_timezone(&Utc) >= prune_cutoff)
                                .unwrap_or(false)
                        });
                    }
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
                    let mut payload = json!({
                        "text": cleaned_text,
                        "sourceRef": cleaned_source,
                        "sourceRefs": source_refs,
                        "occurrenceCount": next_occurrences,
                        "occurrenceTimestamps": occurrence_timestamps,
                        "createdAt": existing_created,
                    });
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
                let mut payload = json!({
                    "text": cleaned_text,
                    "sourceRef": cleaned_source,
                    "sourceRefs": source_refs,
                    "occurrenceCount": 1,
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
    fn sanitize_bounded_text_preserves_whitespace_strips_controls_and_protects_markers() {
        let with_ws = "Line one   spaced\n  Line two\twith Bearer topSecretToken999999";
        let redacted = sanitize_bounded_text(with_ws, 200);
        assert_eq!(
            redacted,
            "Line one   spaced\n  Line two\twith Bearer [REDACTED]"
        );

        let with_ctrl = "Use\x07 key=sk-\x001234567890abcdef123456 safely";
        let ctrl_redacted = sanitize_bounded_text(with_ctrl, 200);
        assert_eq!(ctrl_redacted, "Use key=[REDACTED] safely");
        assert!(af_redact::inspect_text_clean(&ctrl_redacted).is_ok());

        let boundary_raw = format!("{} password=mySecretValue12345", "a".repeat(20));
        let boundary_out = sanitize_bounded_text(&boundary_raw, 35);
        assert_eq!(boundary_out, format!("{} password=", "a".repeat(20)));
        assert!(af_redact::inspect_text_clean(&boundary_out).is_ok());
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
    fn impossible_task_dedup_audit_review_rollback_frequency_and_harness_issue_dedup() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

        let payload = json!({
            "asked": "Rebuild ledger cache cleanly",
            "wentWrong": "Stale index survived restart",
            "reasonCategory": "verification_gap",
            "failedModel": "model-old",
            "failedProvider": "codex",
            "sourceSessionId": "sess-1",
            "roundsAttempted": 3,
            "evidence": ["Stale index survived restart", "Stale index survived restart"],
            "sourceRunIds": ["run-1", "run-1"],
        });
        let (first, dup1) = db
            .record_impossible_task("proj-c27", "imp-1", Some("imp_key_1"), &payload)
            .expect("first impossible");
        assert!(!dup1);
        assert_eq!(first["reportCount"], 1);
        assert_eq!(first["evidence"].as_array().expect("evidence").len(), 1);
        assert_eq!(first["sourceRunIds"], json!(["run-1"]));
        assert_eq!(first["lifecyclePhase"], "hypothesis");
        assert_eq!(first["autoDeployBlocked"], true);

        let dup_payload_with_new = json!({
            "asked": "Rebuild ledger cache cleanly",
            "wentWrong": "Stale index survived restart",
            "reasonCategory": "verification_gap",
            "failedModel": "model-old",
            "failedProvider": "codex",
            "sourceSessionId": "sess-1",
            "roundsAttempted": 3,
            "evidence": ["Stale index survived restart", "Second failure trace on restart"],
            "sourceRunIds": ["run-1", "run-2"],
        });
        let (second, dup2) = db
            .record_impossible_task(
                "proj-c27",
                "imp-2",
                Some("imp_key_1"),
                &dup_payload_with_new,
            )
            .expect("duplicate impossible");
        assert!(dup2);
        assert_eq!(second["id"], first["id"]);
        assert_eq!(second["reportCount"], 2);
        assert_eq!(second["payload"]["duplicateReportCount"], 1);
        assert_eq!(
            second["evidence"],
            json!([
                "Stale index survived restart",
                "Second failure trace on restart"
            ])
        );
        assert_eq!(second["sourceRunIds"], json!(["run-1", "run-2"]));
        assert_eq!(
            db.list_self_improvement_proposals("proj-c27")
                .expect("list")
                .len(),
            1
        );

        let reclassified = db
            .update_self_improvement_proposal(
                "proj-c27",
                "imp-1",
                &ProposalAuditUpdate {
                    status: None,
                    lesson: None,
                    remove_when: None,
                    actor: Some("owner-1"),
                    cancel_reason: None,
                    reason_category: Some("real_model_limit"),
                },
            )
            .expect("reclassify");
        assert_eq!(
            reclassified["payload"]["reasonCategory"],
            "real_model_limit"
        );
        assert_eq!(reclassified["evidence"].as_array().expect("ev").len(), 2);

        let dismissed = db
            .update_self_improvement_proposal(
                "proj-c27",
                "imp-1",
                &ProposalAuditUpdate {
                    status: Some("dismissed"),
                    lesson: None,
                    remove_when: None,
                    actor: Some("owner-2"),
                    cancel_reason: Some("Duplicate of resolved issue"),
                    reason_category: None,
                },
            )
            .expect("dismiss");
        assert_eq!(dismissed["status"], "dismissed");
        assert_eq!(dismissed["dismissedBy"], "owner-2");
        assert_eq!(dismissed["cancelReason"], "Duplicate of resolved issue");
        let original_dismissed_at = dismissed["dismissedAt"].as_str().unwrap().to_string();
        assert_eq!(
            dismissed["payload"]["cancellationHistory"]
                .as_array()
                .expect("history")
                .len(),
            1
        );

        let edited_after_dismiss = db
            .update_self_improvement_proposal(
                "proj-c27",
                "imp-1",
                &ProposalAuditUpdate {
                    status: None,
                    lesson: Some("Clarified dismissal note"),
                    remove_when: None,
                    actor: Some("owner-3"),
                    cancel_reason: Some("Should not overwrite"),
                    reason_category: None,
                },
            )
            .expect("edit dismissed");
        assert_eq!(edited_after_dismiss["status"], "dismissed");
        assert_eq!(edited_after_dismiss["dismissedBy"], "owner-2");
        assert_eq!(edited_after_dismiss["dismissedAt"], original_dismissed_at);
        assert_eq!(
            edited_after_dismiss["cancelReason"],
            "Duplicate of resolved issue"
        );
        assert_eq!(
            edited_after_dismiss["payload"]["cancellationHistory"]
                .as_array()
                .expect("history")
                .len(),
            1
        );

        let review_dismissed_err = db
            .record_proposal_review(
                "proj-c27",
                "imp-1",
                &json!({"authenticatedActor": "owner-3", "decision": "approve_draft"}),
                "reviewed",
                None,
            )
            .expect_err("dismissed proposal must block review");
        assert!(matches!(
            review_dismissed_err,
            DbError::Conflict {
                code: "proposal_dismissed",
                ..
            }
        ));
        let unchanged = db
            .get_self_improvement_proposal("proj-c27", "imp-1")
            .expect("reload");
        assert!(unchanged["approvedBy"].is_null());

        let replay_body = json!({"model": "model-new", "acceptanceCriteria": ["Cache clean"], "verifyCommand": "cargo test"});
        let replay_err = db
            .record_impossible_replay(
                "proj-c27",
                "imp-1",
                &ReplayAttemptInput {
                    replay: &replay_body,
                    allow_same_model: false,
                    same_pr_flag: false,
                    target_pr_id: None,
                    requested_patch_round: None,
                    max_rounds: 3,
                },
            )
            .expect_err("dismissed impossible task must block replay");
        assert!(matches!(
            replay_err,
            DbError::Conflict {
                code: "proposal_dismissed",
                ..
            }
        ));

        let rb_meta = json!({
            "originSessionId": "sess-rb-1",
            "checkpoint": 2,
            "cause": "Revert broken migration",
            "changedFiles": ["src/lib.rs"],
            "deletedFiles": [],
            "affectedFiles": ["src/lib.rs"],
        });
        let rb1 = db
            .upsert_self_improvement_lesson_with_metadata(
                "proj-c27",
                "[rollback] Restored checkpoint 2 for Revert broken migration. Verify changes to src/lib.rs before retrying.",
                Some("sess-rb-1:2"),
                Some(&rb_meta),
            )
            .expect("rollback 1");
        assert_eq!(rb1["occurrenceCount"], 1);
        let rb1_id = rb1["id"].as_str().unwrap().to_string();
        let ten_days_ago = (Utc::now() - Duration::days(10)).to_rfc3339();
        db.with_write_tx(|tx| {
            let raw: String = tx.query_row(
                "SELECT lesson FROM self_improvement_lessons WHERE id = ?1",
                params![rb1_id],
                |r| r.get(0),
            )?;
            let mut val: Value = serde_json::from_str(&raw)?;
            val["occurrenceTimestamps"] = json!([ten_days_ago]);
            tx.execute(
                "UPDATE self_improvement_lessons SET lesson = ?2, last_seen_at = ?3 WHERE id = ?1",
                params![rb1_id, val.to_string(), ten_days_ago],
            )?;
            Ok(())
        })
        .expect("backdate first rollback occurrence");

        let rb2 = db
            .upsert_self_improvement_lesson_with_metadata(
                "proj-c27",
                "[rollback] Restored checkpoint 2 for Revert broken migration. Verify changes to src/lib.rs before retrying.",
                Some("sess-rb-1:2"),
                Some(&rb_meta),
            )
            .expect("rollback 2");
        assert_eq!(rb2["deduplicated"], true);
        assert_eq!(rb2["occurrenceCount"], 2);

        let meter = db
            .self_improvement_slop_meter("proj-c27")
            .expect("slop meter");
        assert_eq!(meter["rollbackFrequency"]["totalRollbackEvents"], 2);
        assert_eq!(meter["rollbackFrequency"]["distinctRollbackLessons"], 1);
        assert_eq!(meter["rollbackFrequency"]["recent7dRollbackEvents"], 1);
        let incident = &meter["rollbackFrequency"]["incidents"][0];
        assert_eq!(incident["originSessionId"], "sess-rb-1");
        assert_eq!(incident["checkpoint"], 2);
        assert_eq!(incident["cause"], "Revert broken migration");
        assert_eq!(incident["occurrenceCount"], 2);
        assert_eq!(incident["recent7dOccurrenceCount"], 1);

        for idx in 0..205 {
            db.upsert_self_improvement_lesson(
                "proj-c27-many",
                &format!("Regular non-rollback lesson number {idx}"),
                None,
            )
            .expect("seed non-rollback lesson");
        }
        let old_rb_meta = json!({
            "originSessionId": "sess-old-205",
            "checkpoint": 1,
            "cause": "Rollback beyond 200 rows",
            "affectedFiles": ["src/main.rs"],
        });
        let beyond_rb = db
            .upsert_self_improvement_lesson_with_metadata(
                "proj-c27-many",
                "[rollback] Restored checkpoint 1 for Rollback beyond 200 rows. Verify changes to src/main.rs before retrying.",
                Some("sess-old-205:1"),
                Some(&old_rb_meta),
            )
            .expect("seed rollback");
        let beyond_id = beyond_rb["id"].as_str().unwrap().to_string();
        let older_ts = (Utc::now() - Duration::days(2)).to_rfc3339();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE self_improvement_lessons SET last_seen_at = ?2 WHERE id = ?1",
                params![beyond_id, older_ts],
            )?;
            Ok(())
        })
        .expect("age rollback row past top 200");
        let meter_many = db
            .self_improvement_slop_meter("proj-c27-many")
            .expect("slop meter many");
        assert_eq!(meter_many["rollbackFrequency"]["totalRollbackEvents"], 1);
        assert_eq!(
            meter_many["rollbackFrequency"]["distinctRollbackLessons"],
            1
        );
        assert_eq!(meter_many["rollbackFrequency"]["recent7dRollbackEvents"], 1);

        let issue_payload = json!({
            "category": "environment",
            "summary": "CLI unavailable",
            "evidence": "missing binary",
            "tool_name": "provider_probe",
        });
        let (seq1, dedup1) = db
            .append_harness_issue_dedup(Some("sess-h-1"), &issue_payload)
            .expect("issue 1");
        assert!(!dedup1);
        let (seq2, dedup2) = db
            .append_harness_issue_dedup(Some("sess-h-1"), &issue_payload)
            .expect("issue 2");
        assert!(dedup2);
        assert_eq!(seq1, seq2);
        let (seq3, dedup3) = db
            .append_harness_issue_dedup(Some("sess-h-2"), &issue_payload)
            .expect("issue 3");
        assert!(!dedup3);
        assert_ne!(seq1, seq3);
    }

    #[test]
    fn atomic_same_pr_replay_cap_handles_concurrent_requests_and_new_pr_separately() {
        let db =
            std::sync::Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db"));
        let payload = json!({
            "asked": "Eliminate flaky lock",
            "wentWrong": "Round 2 still leaked lock",
            "reasonCategory": "verification_gap",
            "failedModel": "model-v1",
            "sourcePrId": "pr-200",
            "roundsAttempted": 2,
        });
        db.record_impossible_task("proj-race", "imp-race", Some("race-key"), &payload)
            .expect("seed");

        let mut handles = Vec::new();
        for i in 0..2 {
            let db_c = std::sync::Arc::clone(&db);
            handles.push(std::thread::spawn(move || {
                let body = json!({
                    "model": "model-v2",
                    "prId": "pr-200",
                    "acceptanceCriteria": [format!("Attempt {i} releases lock cleanly")],
                    "verifyCommand": "cargo test lock",
                });
                db_c.record_impossible_replay(
                    "proj-race",
                    "imp-race",
                    &ReplayAttemptInput {
                        replay: &body,
                        allow_same_model: false,
                        same_pr_flag: false,
                        target_pr_id: Some("pr-200"),
                        requested_patch_round: None,
                        max_rounds: 3,
                    },
                )
            }));
        }
        let mut ok_count = 0usize;
        let mut cap_err_count = 0usize;
        for h in handles {
            match h.join().expect("join") {
                Ok((spec, _)) => {
                    assert_eq!(spec["prAttemptTotal"], 3);
                    ok_count += 1;
                }
                Err(DbError::Conflict {
                    code: "same_pr_round_cap_reached",
                    ..
                }) => {
                    cap_err_count += 1;
                }
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        assert_eq!(ok_count, 1);
        assert_eq!(cap_err_count, 1);

        let body_seq = json!({
            "model": "model-v2",
            "prId": "pr-200",
            "acceptanceCriteria": ["Sequential 4th attempt must fail"],
            "verifyCommand": "cargo test lock",
        });
        let seq_err = db
            .record_impossible_replay(
                "proj-race",
                "imp-race",
                &ReplayAttemptInput {
                    replay: &body_seq,
                    allow_same_model: false,
                    same_pr_flag: false,
                    target_pr_id: Some("pr-200"),
                    requested_patch_round: None,
                    max_rounds: 3,
                },
            )
            .expect_err("4th attempt on same PR must fail");
        assert!(matches!(
            seq_err,
            DbError::Conflict {
                code: "same_pr_round_cap_reached",
                ..
            }
        ));

        let state = db
            .get_self_improvement_proposal("proj-race", "imp-race")
            .expect("get");
        assert_eq!(state["payload"]["replayCount"], 1);
        assert_eq!(state["payload"]["samePrReplayCounts"]["pr-200"], 1);

        for expected in 1..=3u64 {
            let new_pr_body = json!({
                "model": "model-v2",
                "prId": "pr-201",
                "acceptanceCriteria": [format!("Fresh PR attempt {expected}")],
                "verifyCommand": "cargo test lock",
            });
            let (spec, _) = db
                .record_impossible_replay(
                    "proj-race",
                    "imp-race",
                    &ReplayAttemptInput {
                        replay: &new_pr_body,
                        allow_same_model: false,
                        same_pr_flag: false,
                        target_pr_id: Some("pr-201"),
                        requested_patch_round: None,
                        max_rounds: 3,
                    },
                )
                .expect("fresh PR up to 3 attempts");
            assert_eq!(spec["prAttemptTotal"], expected);
        }
        let new_pr_4th = json!({
            "model": "model-v2",
            "prId": "pr-201",
            "acceptanceCriteria": ["Fresh PR 4th attempt must fail"],
            "verifyCommand": "cargo test lock",
        });
        let err4 = db
            .record_impossible_replay(
                "proj-race",
                "imp-race",
                &ReplayAttemptInput {
                    replay: &new_pr_4th,
                    allow_same_model: false,
                    same_pr_flag: false,
                    target_pr_id: Some("pr-201"),
                    requested_patch_round: None,
                    max_rounds: 3,
                },
            )
            .expect_err("4th attempt on new PR must also cap");
        assert!(matches!(
            err4,
            DbError::Conflict {
                code: "same_pr_round_cap_reached",
                ..
            }
        ));
    }
}
