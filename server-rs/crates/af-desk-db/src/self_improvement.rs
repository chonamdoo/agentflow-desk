use af_redact::{MarkerStyle, is_sensitive_key, is_sensitive_key_value, redact_spans};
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

    Ok(json!({
        "id": id,
        "projectId": project_id,
        "kind": kind,
        "deviceClass": device_class,
        "status": status,
        "maxAllowedStage": "proposed",
        "provenance": provenance,
        "cue": cue,
        "lesson": lesson,
        "evidence": evidence,
        "removeWhen": remove_when,
        "modelObserved": model_observed,
        "reviewStatus": effective_review_status,
        "targetPath": target_path,
        "suggestedCommand": suggested_command,
        "sourceRunIds": source_run_ids,
        "payload": payload,
        "createdAt": created_at,
        "updatedAt": updated_at,
    }))
}

fn extract_sanitized_evidence_array(proposal: &Value) -> Value {
    let raw_items: Vec<String> =
        if let Some(arr) = proposal.get("evidenceHistory").and_then(Value::as_array) {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| sanitize_bounded_text(s, MAX_PROPOSAL_EVIDENCE_ENTRY_CHARS))
                .filter(|s| !s.is_empty())
                .take(MAX_PROPOSAL_EVIDENCE_ITEMS)
                .collect()
        } else if let Some(arr) = proposal.get("evidence").and_then(Value::as_array) {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| sanitize_bounded_text(s, MAX_PROPOSAL_EVIDENCE_ENTRY_CHARS))
                .filter(|s| !s.is_empty())
                .take(MAX_PROPOSAL_EVIDENCE_ITEMS)
                .collect()
        } else if let Some(text) = proposal.get("evidence").and_then(Value::as_str) {
            let clean = sanitize_bounded_text(text, MAX_PROPOSAL_EVIDENCE_ENTRY_CHARS);
            if clean.is_empty() {
                Vec::new()
            } else {
                vec![clean]
            }
        } else {
            Vec::new()
        };
    Value::Array(raw_items.into_iter().map(Value::String).collect())
}

fn extract_source_run_ids(proposal: &Value) -> Value {
    if let Some(arr) = proposal.get("sourceRunIds").and_then(Value::as_array) {
        let items: Vec<Value> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|s| sanitize_bounded_text(s, 128))
            .filter(|s| !s.is_empty())
            .take(64)
            .map(Value::String)
            .collect();
        return Value::Array(items);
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
    let (text, source_ref, created_at) = match parsed.as_ref().and_then(Value::as_object) {
        Some(obj) => (
            obj.get("text")
                .or_else(|| obj.get("lesson"))
                .and_then(Value::as_str)
                .unwrap_or(&raw_lesson)
                .to_string(),
            obj.get("sourceRef")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            obj.get("createdAt")
                .and_then(Value::as_str)
                .unwrap_or(&last_seen_at)
                .to_string(),
        ),
        None => (raw_lesson, None, last_seen_at.clone()),
    };
    json!({
        "id": id,
        "projectId": project_id,
        "key": key,
        "text": text,
        "sourceRef": source_ref,
        "createdAt": created_at,
        "lastSeenAt": last_seen_at,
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
                    let existing_status: Option<String> = tx
                        .query_row(
                            "SELECT status FROM self_improvement_proposals WHERE project_id = ?1 AND id = ?2",
                            params![pid, id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let effective_status = if existing_status.as_deref() == Some("dismissed") {
                        "dismissed"
                    } else {
                        validated_status
                    };
                    let kind = proposal
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("lx_experience_draft");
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
                    let review_status = resolve_review_status(
                        model_observed.as_deref(),
                        proposal.get("reviewStatus").and_then(Value::as_str),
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
                    let evidence_json =
                        serde_json::to_string(&extract_sanitized_evidence_array(proposal))?;
                    let source_run_ids_json =
                        serde_json::to_string(&extract_source_run_ids(proposal))?;
                    let sanitized_payload = sanitize_json_payload(proposal, 0);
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
                            id,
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

    pub fn update_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
        status: Option<&str>,
        lesson: Option<&str>,
        remove_when: Option<&str>,
    ) -> Result<Value, DbError> {
        let pid = project_id.trim().to_string();
        let prop_id = proposal_id.trim().to_string();
        if pid.is_empty() || prop_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "projectId and proposalId are required".to_string(),
            });
        }
        let validated_status = match status {
            Some(raw) => Some(validate_proposal_status_or_stage(raw)?),
            None => None,
        };
        let redacted_lesson = match lesson {
            Some(raw) => Some(sanitize_and_cap_lesson(raw)?),
            None => None,
        };
        let cleaned_remove_when =
            remove_when.map(|raw| sanitize_bounded_text(raw, MAX_PROPOSAL_REMOVE_WHEN_CHARS));
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT status, lesson, remove_when FROM self_improvement_proposals
                         WHERE project_id = ?1 AND id = ?2",
                        params![pid, prop_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((cur_status, cur_lesson, cur_remove_when)) = existing else {
                    return Err(DbError::NotFound {
                        code: "proposal_not_found",
                        message: format!("Self-improvement proposal '{prop_id}' not found"),
                    });
                };
                let next_status = validated_status.unwrap_or(cur_status.as_str());
                let next_lesson = redacted_lesson.unwrap_or(cur_lesson);
                let next_remove_when = cleaned_remove_when.unwrap_or(cur_remove_when);
                tx.execute(
                    "UPDATE self_improvement_proposals
                     SET status = ?3, lesson = ?4, remove_when = ?5, updated_at = ?6
                     WHERE project_id = ?1 AND id = ?2",
                    params![
                        pid,
                        prop_id,
                        next_status,
                        next_lesson,
                        next_remove_when,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "self_improvement.proposal.updated",
                    &json!({ "projectId": pid, "proposalId": prop_id, "status": next_status }),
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
        replay: &Value,
    ) -> Result<Value, DbError> {
        let mut sanitized = sanitize_json_payload(replay, 0);
        if &sanitized != replay {
            return Err(DbError::InvalidInput {
                code: "invalid_replay_spec",
                message: "Replay fields must fit storage limits and contain no credentials or control characters".into(),
            });
        }
        let now = now_iso();
        sanitized["preparedAt"] = json!(now);
        self.with_write_tx(|tx| {
            let count = tx.execute("UPDATE self_improvement_proposals SET
                payload_json = json_set(payload_json, '$.lastReplay', json(?3), '$.replayCount', COALESCE(json_extract(payload_json, '$.replayCount'), 0) + 1),
                updated_at = ?4 WHERE project_id = ?1 AND id = ?2 AND kind = 'impossible_task'",
                params![project_id, proposal_id, sanitized.to_string(), now])?;
            if count == 0 {
                return Err(DbError::NotFound { code: "proposal_not_found", message: "Impossible task not found".into() });
            }
            append_event_on_conn(tx, None, "self_improvement.replay.prepared", &json!({"projectId":project_id,"proposalId":proposal_id}))?;
            Ok(sanitized)
        })
    }

    pub fn self_improvement_slop_meter(&self, project_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let (active, recent): (i64, i64) = conn.query_row(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE julianday(last_seen_at) >= julianday('now', '-7 days'))
                 FROM self_improvement_lessons WHERE project_id = ?1 AND removed_at IS NULL",
                [project_id], |row| Ok((row.get(0)?,row.get(1)?)))?;
            let threshold = 5;
            Ok(json!({"activeLessonCount":active,"recent7dLessonCount":recent,"weeklyThreshold":threshold,"tightenVerificationRecommended":recent >= threshold}))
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

                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT id, lesson FROM self_improvement_lessons
                         WHERE project_id = ?1 AND key = ?2 AND removed_at IS NULL
                         LIMIT 1",
                        params![pid, dedup_key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;

                if let Some((existing_id, existing_raw)) = existing {
                    let existing_created = serde_json::from_str::<Value>(&existing_raw)
                        .ok()
                        .and_then(|v| {
                            v.get("createdAt")
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                        })
                        .unwrap_or_else(|| now.clone());
                    let payload = json!({
                        "text": cleaned_text,
                        "sourceRef": cleaned_source,
                        "createdAt": existing_created,
                    });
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
                        "createdAt": existing_created,
                        "lastSeenAt": now,
                        "deduplicated": true,
                        "forgotten": false,
                    }));
                }

                let id = new_uuid();
                let payload = json!({
                    "text": cleaned_text,
                    "sourceRef": cleaned_source,
                    "createdAt": now,
                });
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
                    &json!({ "projectId": pid, "lessonId": id }),
                )?;
                Ok(json!({
                    "id": id,
                    "projectId": pid,
                    "key": dedup_key,
                    "text": cleaned_text,
                    "sourceRef": cleaned_source,
                    "createdAt": now,
                    "lastSeenAt": now,
                    "deduplicated": false,
                    "forgotten": false,
                }))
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
                Some("dismissed"),
                None,
                None,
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
                .update_self_improvement_proposal("proj-1", "prop_abc123", Some(stage), None, None)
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
}
