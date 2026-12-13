use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::get_bot_on_conn;
use crate::write::{append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::canonical_json_string;

const DEFAULT_STALE_AFTER_SEC: i64 = 900;
const MAX_STALE_AFTER_SEC: i64 = 86_400 * 30;
const MAX_MILESTONES: usize = 50;
const MAX_METRICS: usize = 64;
const MAX_DECISIONS: usize = 64;
const MAX_EVIDENCE_LINKS: usize = 16;
const MAX_EVENT_KEYS: usize = 512;
const STARTER_QUESTION_COUNT: usize = 3;

struct StoredDashboardRow {
    goal: String,
    milestones_json: String,
    starter_questions_json: String,
    layout_preview_json: Option<String>,
    confirmed_layout_json: Option<String>,
    confirmed_version: i64,
    confirmed_at: Option<i64>,
    confirmed_by: Option<String>,
    metrics_json: String,
    metric_event_keys_json: String,
    decision_items_json: String,
    stale_after_sec: i64,
    last_data_updated_at: Option<i64>,
    deleted_at: Option<i64>,
    revoked_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

fn sanitize_text(raw: &str, max_len: usize) -> String {
    let stripped = af_redact::strip_untrusted_control_and_bidi_chars(raw, false);
    let redacted = af_redact::redact_sensitive_text_untruncated(stripped.trim());
    redacted.chars().take(max_len).collect()
}

fn resolve_canonical_bot(conn: &Connection, bot_id: &str) -> Result<(String, Value), DbError> {
    let bot = get_bot_on_conn(conn, bot_id)?;
    let canonical = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    Ok((canonical, bot))
}

fn default_starter_questions_for_bot(bot: &Value) -> Vec<Value> {
    let name = sanitize_text(
        bot.get("displayName")
            .and_then(Value::as_str)
            .unwrap_or("봇"),
        80,
    );
    let role = sanitize_text(
        bot.get("role")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("업무 지원"),
        80,
    );
    vec![
        json!({
            "questionId": "starter-goal",
            "label": "목표와 완료 기준 정하기",
            "prompt": format!("{name}({role})의 핵심 목표와 이번 주 마일스톤 3개를 제안해 줘."),
            "autoSend": false,
        }),
        json!({
            "questionId": "starter-metrics",
            "label": "핵심 지표와 결측 기준 확인",
            "prompt": format!("{name} 대시보드에 추적할 핵심 지표와 근거 출처를 정리해 줘."),
            "autoSend": false,
        }),
        json!({
            "questionId": "starter-decisions",
            "label": "결정 필요 항목 점검",
            "prompt": format!("{name}에서 지금 소유자 확인이 필요한 결정 항목과 근거 링크를 요약해 줘."),
            "autoSend": false,
        }),
    ]
}

fn normalize_starter_questions(raw: Option<&Value>, bot: &Value) -> Vec<Value> {
    let mut out = Vec::with_capacity(STARTER_QUESTION_COUNT);
    if let Some(arr) = raw.and_then(Value::as_array) {
        for (idx, item) in arr.iter().take(STARTER_QUESTION_COUNT).enumerate() {
            let prompt = item
                .as_str()
                .map(|s| sanitize_text(s, 300))
                .or_else(|| {
                    item.get("prompt")
                        .and_then(Value::as_str)
                        .map(|s| sanitize_text(s, 300))
                })
                .unwrap_or_default();
            if prompt.is_empty() {
                continue;
            }
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .map(|s| sanitize_text(s, 80))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("질문 {}", idx + 1));
            let question_id = item
                .get("questionId")
                .and_then(Value::as_str)
                .map(|s| sanitize_text(s, 64))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("starter-{}", idx + 1));
            out.push(json!({
                "questionId": question_id,
                "label": label,
                "prompt": prompt,
                "autoSend": false,
            }));
        }
    }
    if out.len() < STARTER_QUESTION_COUNT {
        for fallback in default_starter_questions_for_bot(bot) {
            if out.len() >= STARTER_QUESTION_COUNT {
                break;
            }
            out.push(fallback);
        }
    }
    out.truncate(STARTER_QUESTION_COUNT);
    out
}

pub fn apply_starter_question_to_draft(
    current_draft: &str,
    question_prompt: &str,
    mode: &str,
    explicit_replace: bool,
) -> Result<Value, DbError> {
    let clean_prompt = sanitize_text(question_prompt, 500);
    if clean_prompt.is_empty() {
        return Err(DbError::InvalidInput {
            code: "empty_starter_question",
            message: "Starter question prompt must be non-empty".to_string(),
        });
    }
    let clean_draft = af_redact::strip_untrusted_control_and_bidi_chars(current_draft, true);
    let trimmed_draft = clean_draft.trim();
    let norm_mode = mode.trim().to_ascii_lowercase();
    let (next_draft, applied_mode, preserved_existing) = match norm_mode.as_str() {
        "" | "append" => {
            if trimmed_draft.is_empty() {
                (clean_prompt.clone(), "insert", false)
            } else {
                (format!("{trimmed_draft}\n\n{clean_prompt}"), "append", true)
            }
        }
        "replace" => {
            if !trimmed_draft.is_empty() && !explicit_replace {
                return Err(DbError::Conflict {
                    code: "draft_replace_requires_explicit_confirm",
                    message: "Replacing a non-empty edited draft requires explicitReplace=true"
                        .to_string(),
                });
            }
            (clean_prompt.clone(), "replace", false)
        }
        _ => {
            return Err(DbError::InvalidInput {
                code: "invalid_draft_mode",
                message: "mode must be 'append' or 'replace'".to_string(),
            });
        }
    };
    Ok(json!({
        "draft": next_draft,
        "mode": applied_mode,
        "preservedExistingDraft": preserved_existing,
        "autoSend": false,
        "sent": false,
        "runCreated": false,
        "sideEffects": 0,
    }))
}

fn load_dashboard_row_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<Option<StoredDashboardRow>, DbError> {
    conn.query_row(
        "SELECT goal, milestones_json, starter_questions_json, layout_preview_json, \
         confirmed_layout_json, confirmed_version, confirmed_at, confirmed_by, \
         metrics_json, metric_event_keys_json, decision_items_json, stale_after_sec, \
         last_data_updated_at, deleted_at, revoked_at, created_at, updated_at \
         FROM bot_dashboards WHERE bot_id = ?1 LIMIT 1",
        [bot_id],
        |r| {
            Ok(StoredDashboardRow {
                goal: r.get(0)?,
                milestones_json: r.get(1)?,
                starter_questions_json: r.get(2)?,
                layout_preview_json: r.get(3)?,
                confirmed_layout_json: r.get(4)?,
                confirmed_version: r.get(5)?,
                confirmed_at: r.get(6)?,
                confirmed_by: r.get(7)?,
                metrics_json: r.get(8)?,
                metric_event_keys_json: r.get(9)?,
                decision_items_json: r.get(10)?,
                stale_after_sec: r.get(11)?,
                last_data_updated_at: r.get(12)?,
                deleted_at: r.get(13)?,
                revoked_at: r.get(14)?,
                created_at: r.get(15)?,
                updated_at: r.get(16)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

fn parse_evidence_links(
    conn: &Connection,
    bot_id: &str,
    raw: Option<&Value>,
) -> Result<Vec<Value>, DbError> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in arr.iter().take(MAX_EVIDENCE_LINKS) {
        let kind = item
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            kind.as_str(),
            "bot_message" | "bot_page" | "work_item" | "approval" | "memory_note" | "bot_run"
        ) {
            return Err(DbError::InvalidInput {
                code: "invalid_evidence_kind",
                message: format!("Unsupported evidence link kind '{kind}'"),
            });
        }
        let target_id = item
            .get("targetId")
            .and_then(Value::as_str)
            .map(|s| sanitize_text(s, 128))
            .unwrap_or_default();
        if target_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_evidence_target",
                message: "Evidence link targetId must be non-empty".to_string(),
            });
        }
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .map(|s| sanitize_text(s, 120))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| target_id.clone());
        let verified = verify_bot_evidence_target(conn, bot_id, &kind, &target_id)?;
        out.push(json!({
            "kind": kind,
            "targetId": target_id,
            "label": label,
            "verified": verified,
        }));
    }
    Ok(out)
}

fn verify_bot_evidence_target(
    conn: &Connection,
    bot_id: &str,
    kind: &str,
    target_id: &str,
) -> Result<bool, DbError> {
    let exists: Option<i64> = match kind {
        "bot_message" => conn
            .query_row(
                "SELECT 1 FROM bot_chat_messages WHERE bot_id = ?1 AND message_id = ?2 LIMIT 1",
                params![bot_id, target_id],
                |r| r.get(0),
            )
            .optional()?,
        "bot_page" => conn
            .query_row(
                "SELECT 1 FROM bot_pages WHERE bot_id = ?1 AND page_id = ?2 AND revoked_at IS NULL LIMIT 1",
                params![bot_id, target_id],
                |r| r.get(0),
            )
            .optional()?,
        "work_item" => {
            let has_table: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_work_items')",
                [],
                |r| r.get(0),
            )?;
            if !has_table {
                None
            } else {
                let bot_project_id = crate::read_bots::bot_flag_on_conn(
                    conn,
                    "bot_project_id",
                    bot_id,
                )?
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
                conn.query_row(
                    "SELECT 1 FROM session_work_items w \
                     LEFT JOIN sessions s ON s.id = w.session_id \
                     WHERE w.id = ?1 \
                       AND (w.assignee = ?2 OR (?3 IS NOT NULL AND COALESCE(w.project_id, s.project_id) = ?3)) \
                     LIMIT 1",
                    params![target_id, bot_id, bot_project_id],
                    |r| r.get(0),
                )
                .optional()?
            }
        }
        "approval" => conn
            .query_row(
                "SELECT 1 FROM bot_approvals WHERE bot_id = ?1 AND approval_id = ?2 LIMIT 1",
                params![bot_id, target_id],
                |r| r.get(0),
            )
            .optional()?,
        "memory_note" => conn
            .query_row(
                "SELECT 1 FROM p4_bot_memory_notes WHERE bot_id = ?1 AND note_id = ?2 AND status = 'active' LIMIT 1",
                params![bot_id, target_id],
                |r| r.get(0),
            )
            .optional()?,
        "bot_run" => conn
            .query_row(
                "SELECT 1 FROM bot_runs WHERE bot_id = ?1 AND run_id = ?2 LIMIT 1",
                params![bot_id, target_id],
                |r| r.get(0),
            )
            .optional()?,
        _ => None,
    };
    Ok(exists.is_some())
}

fn normalize_milestones(
    conn: &Connection,
    bot_id: &str,
    raw: Option<&Value>,
    allow_completed: bool,
) -> Result<Vec<Value>, DbError> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (idx, item) in arr.iter().take(MAX_MILESTONES).enumerate() {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(|s| sanitize_text(s, 160))
            .unwrap_or_default();
        if title.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_milestone_title",
                message: format!("Milestone at index {idx} requires non-empty title"),
            });
        }
        let milestone_id = item
            .get("milestoneId")
            .and_then(Value::as_str)
            .map(|s| sanitize_text(s, 64))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("ms-{}", idx + 1));
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "planned".to_string());
        if !matches!(status.as_str(), "planned" | "in_progress" | "completed") {
            return Err(DbError::InvalidInput {
                code: "invalid_milestone_status",
                message: format!("Unsupported milestone status '{status}'"),
            });
        }
        if status == "completed" && !allow_completed {
            return Err(DbError::Forbidden {
                code: "owner_confirmation_required",
                message: "Only an explicit owner confirmation may mark a milestone completed"
                    .to_string(),
            });
        }
        let evidence_links = parse_evidence_links(conn, bot_id, item.get("evidenceLinks"))?;
        out.push(json!({
            "milestoneId": milestone_id,
            "title": title,
            "status": status,
            "evidenceLinks": evidence_links,
            "codingComplete": false,
            "completionTruth": "bot_milestone",
        }));
    }
    Ok(out)
}

fn revalidate_evidence_links_in_items(conn: &Connection, bot_id: &str, items: Value) -> Value {
    let Some(arr) = items.as_array() else {
        return items;
    };
    let updated: Vec<Value> = arr
        .iter()
        .cloned()
        .map(|mut item| {
            if let Some(links) = item.get("evidenceLinks").and_then(Value::as_array) {
                let rechecked: Vec<Value> = links
                    .iter()
                    .map(|link| {
                        let mut l = link.clone();
                        let kind = link.get("kind").and_then(Value::as_str).unwrap_or("");
                        let tid = link.get("targetId").and_then(Value::as_str).unwrap_or("");
                        let ok =
                            verify_bot_evidence_target(conn, bot_id, kind, tid).unwrap_or(false);
                        if let Some(m) = l.as_object_mut() {
                            m.insert("verified".to_string(), json!(ok));
                        }
                        l
                    })
                    .collect();
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("evidenceLinks".to_string(), Value::Array(rechecked));
                }
            }
            item
        })
        .collect();
    Value::Array(updated)
}

fn revalidate_layout_milestone_evidence(
    conn: &Connection,
    bot_id: &str,
    mut layout: Value,
) -> Value {
    if let Some(milestones) = layout.get("milestones").cloned() {
        let rechecked = revalidate_evidence_links_in_items(conn, bot_id, milestones);
        if let Some(obj) = layout.as_object_mut() {
            obj.insert("milestones".to_string(), rechecked);
        }
    }
    layout
}

fn resolve_confirmed_milestones_from_preview(
    conn: &Connection,
    bot_id: &str,
    preview_milestones: &[Value],
    requested: Option<&Value>,
) -> Result<Vec<Value>, DbError> {
    if preview_milestones.is_empty() {
        return Err(DbError::Conflict {
            code: "preview_required",
            message: "Preview has no milestones to confirm".to_string(),
        });
    }
    let mut status_overrides: BTreeMap<String, String> = BTreeMap::new();
    if let Some(raw_req) = requested {
        let arr = raw_req.as_array().ok_or_else(|| DbError::InvalidInput {
            code: "invalid_confirm_milestones",
            message: "confirm milestones override must be a non-empty array".to_string(),
        })?;
        if arr.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_confirm_milestones",
                message: "confirm milestones override must not be empty".to_string(),
            });
        }
        let preview_index: BTreeMap<String, &Value> = preview_milestones
            .iter()
            .filter_map(|m| {
                let id = m.get("milestoneId").and_then(Value::as_str)?.to_string();
                Some((id, m))
            })
            .collect();
        for item in arr {
            let milestone_id = item
                .get("milestoneId")
                .and_then(Value::as_str)
                .map(|s| sanitize_text(s, 64))
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_confirm_milestones",
                    message: "Each confirm milestone override requires milestoneId".to_string(),
                })?;
            let Some(preview_ms) = preview_index.get(&milestone_id) else {
                return Err(DbError::Conflict {
                    code: "confirm_milestone_mismatch",
                    message: format!(
                        "Milestone '{milestone_id}' is not present in the previewed layout"
                    ),
                });
            };
            if status_overrides.contains_key(&milestone_id) {
                return Err(DbError::InvalidInput {
                    code: "duplicate_confirm_milestone",
                    message: format!("Duplicate milestoneId '{milestone_id}' in confirm request"),
                });
            }
            if let Some(req_title) = item.get("title").and_then(Value::as_str) {
                let clean_req = sanitize_text(req_title, 160);
                let prev_title = preview_ms
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if clean_req != prev_title {
                    return Err(DbError::Conflict {
                        code: "confirm_milestone_mismatch",
                        message: format!(
                            "Milestone '{milestone_id}' title does not match previewed layout"
                        ),
                    });
                }
            }
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_milestone_status",
                    message: format!("Milestone '{milestone_id}' requires a valid status"),
                })?;
            if !matches!(status.as_str(), "planned" | "in_progress" | "completed") {
                return Err(DbError::InvalidInput {
                    code: "invalid_milestone_status",
                    message: format!("Unsupported milestone status '{status}'"),
                });
            }
            status_overrides.insert(milestone_id, status);
        }
    }
    let mut out = Vec::with_capacity(preview_milestones.len());
    for preview_ms in preview_milestones {
        let mut next = preview_ms.clone();
        let milestone_id = next
            .get("milestoneId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let evidence_links = parse_evidence_links(conn, bot_id, next.get("evidenceLinks"))?;
        if let Some(obj) = next.as_object_mut() {
            if let Some(status) = status_overrides.get(&milestone_id) {
                obj.insert("status".to_string(), json!(status));
            }
            obj.insert("evidenceLinks".to_string(), Value::Array(evidence_links));
            obj.insert("codingComplete".to_string(), json!(false));
            obj.insert("completionTruth".to_string(), json!("bot_milestone"));
        }
        out.push(next);
    }
    Ok(out)
}

fn ensure_owner_actor(actor_kind: &str) -> Result<(), DbError> {
    if actor_kind.trim().eq_ignore_ascii_case("owner") {
        return Ok(());
    }
    Err(DbError::Forbidden {
        code: "owner_confirmation_required",
        message: "Only a human owner actor can confirm or close dashboard items".to_string(),
    })
}

fn check_not_revoked(row: Option<&StoredDashboardRow>) -> Result<(), DbError> {
    if let Some(r) = row
        && r.revoked_at.is_some()
    {
        return Err(DbError::Gone {
            code: "dashboard_revoked",
            message: "Bot dashboard access has been revoked".to_string(),
        });
    }
    Ok(())
}

fn check_not_deleted(row: Option<&StoredDashboardRow>) -> Result<(), DbError> {
    if let Some(r) = row
        && r.deleted_at.is_some()
    {
        return Err(DbError::Conflict {
            code: "dashboard_deleted",
            message: "Bot dashboard is deleted; restore it before updating".to_string(),
        });
    }
    Ok(())
}

fn evaluate_metric_freshness(metric: &Value, default_stale_after_sec: i64, now_ms: i64) -> Value {
    let mut obj = metric.as_object().cloned().unwrap_or_default();
    let stale_after_sec = obj
        .get("staleAfterSec")
        .and_then(Value::as_i64)
        .unwrap_or(default_stale_after_sec)
        .clamp(1, MAX_STALE_AFTER_SEC);
    let value = obj.get("value").and_then(Value::as_f64);
    let updated_at = obj.get("updatedAt").and_then(Value::as_i64);
    let value_state = if value.is_some() { "known" } else { "unknown" };
    let is_zero = value.is_some_and(|v| v == 0.0);
    let (freshness, is_stale) = match updated_at {
        None => ("unknown", false),
        Some(ts) if now_ms.saturating_sub(ts) > stale_after_sec.saturating_mul(1000) => {
            ("stale", true)
        }
        Some(_) => ("fresh", false),
    };
    obj.insert("valueState".to_string(), json!(value_state));
    obj.insert("isZero".to_string(), json!(is_zero));
    obj.insert("staleAfterSec".to_string(), json!(stale_after_sec));
    obj.insert("freshness".to_string(), json!(freshness));
    obj.insert("stale".to_string(), json!(is_stale));
    Value::Object(obj)
}

fn compute_dashboard_freshness(
    metrics: &[Value],
    last_data_updated_at: Option<i64>,
    stale_after_sec: i64,
    now_ms: i64,
) -> (&'static str, bool) {
    if metrics
        .iter()
        .any(|m| m.get("stale").and_then(Value::as_bool) == Some(true))
    {
        return ("stale", true);
    }
    match last_data_updated_at {
        None => ("unknown", false),
        Some(ts) if now_ms.saturating_sub(ts) > stale_after_sec.saturating_mul(1000) => {
            ("stale", true)
        }
        Some(_) => ("fresh", false),
    }
}

impl DeskDb {
    pub fn get_bot_dashboard_at(&self, bot_id: &str, now_ms: i64) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let (canonical_id, bot) = resolve_canonical_bot(conn, bot_id)?;
            let row = load_dashboard_row_on_conn(conn, &canonical_id)?;
            check_not_revoked(row.as_ref())?;
            let pending_approvals: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = ?1 AND status = 'pending'",
                [&canonical_id],
                |r| r.get(0),
            )?;
            let Some(stored) = row else {
                return Ok(json!({
                    "botId": canonical_id,
                    "state": "empty",
                    "starterQuestions": default_starter_questions_for_bot(&bot),
                    "goal": "",
                    "milestones": [],
                    "preview": Value::Null,
                    "confirmed": Value::Null,
                    "confirmedVersion": 0,
                    "metrics": [],
                    "decisionItems": [],
                    "pendingApprovalsCount": pending_approvals,
                    "staleAfterSec": DEFAULT_STALE_AFTER_SEC,
                    "freshness": "unknown",
                    "stale": false,
                    "codingComplete": false,
                    "completionTruth": "bot_milestone",
                    "canRestore": false,
                }));
            };
            let stored_starters: Value =
                serde_json::from_str(&stored.starter_questions_json).unwrap_or_else(|_| json!([]));
            let starters = normalize_starter_questions(Some(&stored_starters), &bot);
            if let Some(deleted_at) = stored.deleted_at {
                return Ok(json!({
                    "botId": canonical_id,
                    "state": "deleted",
                    "deletedAt": deleted_at,
                    "canRestore": true,
                    "starterQuestions": starters,
                    "confirmedVersion": stored.confirmed_version,
                    "dashboard": Value::Null,
                    "codingComplete": false,
                }));
            }
            let raw_milestones: Value =
                serde_json::from_str(&stored.milestones_json).unwrap_or_else(|_| json!([]));
            let milestones =
                revalidate_evidence_links_in_items(conn, &canonical_id, raw_milestones);
            let raw_preview: Value = stored
                .layout_preview_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null);
            let preview = revalidate_layout_milestone_evidence(conn, &canonical_id, raw_preview);
            let raw_confirmed: Value = stored
                .confirmed_layout_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null);
            let confirmed =
                revalidate_layout_milestone_evidence(conn, &canonical_id, raw_confirmed);
            let raw_metrics: Vec<Value> =
                serde_json::from_str(&stored.metrics_json).unwrap_or_default();
            let metrics: Vec<Value> = raw_metrics
                .iter()
                .map(|m| evaluate_metric_freshness(m, stored.stale_after_sec, now_ms))
                .collect();
            let raw_decisions: Value =
                serde_json::from_str(&stored.decision_items_json).unwrap_or_else(|_| json!([]));
            let decisions = revalidate_evidence_links_in_items(conn, &canonical_id, raw_decisions);
            let (freshness, stale) = compute_dashboard_freshness(
                &metrics,
                stored.last_data_updated_at,
                stored.stale_after_sec,
                now_ms,
            );
            let state = if stored.confirmed_version > 0 {
                "confirmed"
            } else if !preview.is_null() {
                "preview"
            } else {
                "empty"
            };
            Ok(json!({
                "botId": canonical_id,
                "state": state,
                "starterQuestions": starters,
                "goal": stored.goal,
                "milestones": milestones,
                "preview": preview,
                "confirmed": confirmed,
                "confirmedVersion": stored.confirmed_version,
                "confirmedAt": stored.confirmed_at,
                "confirmedBy": stored.confirmed_by,
                "metrics": metrics,
                "decisionItems": decisions,
                "pendingApprovalsCount": pending_approvals,
                "staleAfterSec": stored.stale_after_sec,
                "lastDataUpdatedAt": stored.last_data_updated_at,
                "freshness": freshness,
                "stale": stale,
                "codingComplete": false,
                "completionTruth": "bot_milestone",
                "createdAt": stored.created_at,
                "updatedAt": stored.updated_at,
            }))
        })
    }

    pub fn preview_bot_dashboard_layout(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (canonical_id, bot) = resolve_canonical_bot(tx, bot_id)?;
                let existing = load_dashboard_row_on_conn(tx, &canonical_id)?;
                check_not_revoked(existing.as_ref())?;
                check_not_deleted(existing.as_ref())?;

                let goal = body
                    .get("goal")
                    .and_then(Value::as_str)
                    .map(|s| sanitize_text(s, 400))
                    .unwrap_or_else(|| {
                        existing
                            .as_ref()
                            .map(|r| r.goal.clone())
                            .unwrap_or_default()
                    });
                if goal.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "missing_dashboard_goal",
                        message: "Dashboard goal must be non-empty".to_string(),
                    });
                }
                let milestones = normalize_milestones(tx, &canonical_id, body.get("milestones"), false)?;
                if milestones.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "missing_dashboard_milestones",
                        message: "At least one milestone is required for layout preview".to_string(),
                    });
                }
                let widgets = body
                    .get("widgets")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .take(16)
                            .filter_map(Value::as_str)
                            .map(|s| sanitize_text(s, 48))
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    })
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| {
                        vec![
                            "goal_summary".to_string(),
                            "milestones".to_string(),
                            "metrics".to_string(),
                            "decision_items".to_string(),
                        ]
                    });
                let stale_after_sec = body
                    .get("staleAfterSec")
                    .and_then(Value::as_i64)
                    .or_else(|| existing.as_ref().map(|r| r.stale_after_sec))
                    .unwrap_or(DEFAULT_STALE_AFTER_SEC)
                    .clamp(1, MAX_STALE_AFTER_SEC);
                let starters = if body.get("starterQuestions").is_some() {
                    normalize_starter_questions(body.get("starterQuestions"), &bot)
                } else if let Some(ref row) = existing {
                    let existing_starters: Value =
                        serde_json::from_str(&row.starter_questions_json)
                            .unwrap_or_else(|_| json!([]));
                    normalize_starter_questions(Some(&existing_starters), &bot)
                } else {
                    default_starter_questions_for_bot(&bot)
                };

                let preview_core = json!({
                    "botId": canonical_id,
                    "goal": goal,
                    "milestones": milestones,
                    "widgets": widgets,
                    "staleAfterSec": stale_after_sec,
                    "starterQuestions": starters,
                });
                let preview_sha = sha256_lower_hex(canonical_json_string(&preview_core).as_bytes());
                let preview = json!({
                    "previewSha256": preview_sha,
                    "goal": goal,
                    "milestones": milestones,
                    "widgets": widgets,
                    "staleAfterSec": stale_after_sec,
                    "starterQuestions": starters,
                    "generatedAt": now,
                    "previewOnly": true,
                    "confirmed": false,
                    "countsAsApproval": false,
                });
                let preview_str = serde_json::to_string(&preview)?;

                if existing.is_some() {
                    tx.execute(
                        "UPDATE bot_dashboards \
                         SET layout_preview_json = ?2, updated_at = ?3 \
                         WHERE bot_id = ?1",
                        params![canonical_id, preview_str, now],
                    )?;
                } else {
                    let default_starters_str =
                        serde_json::to_string(&default_starter_questions_for_bot(&bot))?;
                    tx.execute(
                        "INSERT INTO bot_dashboards \
                         (bot_id, goal, milestones_json, starter_questions_json, layout_preview_json, \
                          confirmed_layout_json, confirmed_version, metrics_json, metric_event_keys_json, \
                          decision_items_json, stale_after_sec, created_at, updated_at) \
                         VALUES (?1, '', '[]', ?2, ?3, NULL, 0, '[]', '[]', '[]', ?4, ?5, ?5)",
                        params![
                            canonical_id,
                            default_starters_str,
                            preview_str,
                            DEFAULT_STALE_AFTER_SEC,
                            now
                        ],
                    )?;
                }

                append_event_on_conn(
                    tx,
                    None,
                    "bot.dashboard.previewed",
                    &json!({
                        "botId": canonical_id,
                        "previewSha256": preview_sha,
                        "confirmed": false,
                    }),
                )?;

                Ok(json!({
                    "botId": canonical_id,
                    "preview": preview,
                    "confirmedVersion": existing.as_ref().map(|r| r.confirmed_version).unwrap_or(0),
                    "requiresExplicitConfirm": true,
                    "runCreated": false,
                }))
            })
        })
    }

    pub fn confirm_bot_dashboard_layout(
        &self,
        bot_id: &str,
        body: &Value,
        actor_kind: &str,
        actor_label: &str,
    ) -> Result<Value, DbError> {
        ensure_owner_actor(actor_kind)?;
        let explicit_confirm = body.get("confirm").and_then(Value::as_bool) == Some(true);
        if !explicit_confirm {
            return Err(DbError::InvalidInput {
                code: "explicit_confirm_required",
                message: "Dashboard confirmation requires explicit confirm=true".to_string(),
            });
        }
        let expected_sha = body
            .get("previewSha256")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "missing_preview_sha256",
                message: "previewSha256 is required to confirm a dashboard preview".to_string(),
            })?
            .to_string();
        let request_id = body
            .get("requestId")
            .and_then(Value::as_str)
            .map(|s| sanitize_text(s, 128))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(new_uuid);
        let clean_actor = sanitize_text(actor_label, 80);
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (canonical_id, bot) = resolve_canonical_bot(tx, bot_id)?;
                let existing = load_dashboard_row_on_conn(tx, &canonical_id)?;
                check_not_revoked(existing.as_ref())?;
                check_not_deleted(existing.as_ref())?;

                let receipt: Option<(String, i64, String, i64)> = tx
                    .query_row(
                        "SELECT preview_sha256, confirmed_version, confirmed_layout_json, created_at \
                         FROM bot_dashboard_confirm_receipts \
                         WHERE bot_id = ?1 AND request_id = ?2 LIMIT 1",
                        params![canonical_id, request_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                if let Some((receipt_sha, receipt_version, receipt_layout_str, receipt_created_at)) =
                    receipt
                {
                    if receipt_sha != expected_sha {
                        return Err(DbError::Conflict {
                            code: "request_id_conflict",
                            message: "requestId was already used for a different previewSha256"
                                .to_string(),
                        });
                    }
                    let parsed_receipt = serde_json::from_str::<Value>(&receipt_layout_str)
                        .ok()
                        .filter(|v| v.is_object() && !v.as_object().is_some_and(serde_json::Map::is_empty))
                        .unwrap_or_else(|| {
                            existing
                                .as_ref()
                                .and_then(|r| r.confirmed_layout_json.as_deref())
                                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                                .unwrap_or(Value::Null)
                        });
                    let confirmed =
                        revalidate_layout_milestone_evidence(tx, &canonical_id, parsed_receipt);
                    return Ok(json!({
                        "botId": canonical_id,
                        "confirmed": confirmed,
                        "confirmedVersion": receipt_version,
                        "confirmedAt": receipt_created_at,
                        "requestId": request_id,
                        "idempotentReplay": true,
                        "codingComplete": false,
                        "completionTruth": "bot_milestone",
                    }));
                }

                let stored = existing.ok_or_else(|| DbError::Conflict {
                    code: "preview_required",
                    message: "Create a layout preview before confirming".to_string(),
                })?;
                let preview_str =
                    stored
                        .layout_preview_json
                        .as_deref()
                        .ok_or_else(|| DbError::Conflict {
                            code: "preview_required",
                            message: "No pending layout preview to confirm".to_string(),
                        })?;
                let preview: Value = serde_json::from_str(preview_str)?;
                let current_sha = preview
                    .get("previewSha256")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if current_sha != expected_sha {
                    return Err(DbError::Conflict {
                        code: "preview_sha_mismatch",
                        message: "previewSha256 does not match the current pending preview"
                            .to_string(),
                    });
                }

                let goal = preview
                    .get("goal")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let preview_milestones = preview
                    .get("milestones")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let milestones = resolve_confirmed_milestones_from_preview(
                    tx,
                    &canonical_id,
                    &preview_milestones,
                    body.get("milestones"),
                )?;
                let widgets = preview.get("widgets").cloned().unwrap_or_else(|| json!([]));
                let next_stale_after_sec = preview
                    .get("staleAfterSec")
                    .and_then(Value::as_i64)
                    .unwrap_or(stored.stale_after_sec)
                    .clamp(1, MAX_STALE_AFTER_SEC);
                let next_starters = if let Some(prev_starters) = preview.get("starterQuestions") {
                    normalize_starter_questions(Some(prev_starters), &bot)
                } else {
                    let existing_starters: Value =
                        serde_json::from_str(&stored.starter_questions_json)
                            .unwrap_or_else(|_| json!([]));
                    normalize_starter_questions(Some(&existing_starters), &bot)
                };
                let next_starters_str = serde_json::to_string(&next_starters)?;
                let next_version = stored.confirmed_version + 1;
                let confirmed_layout = json!({
                    "layoutSha256": expected_sha,
                    "version": next_version,
                    "goal": goal,
                    "milestones": milestones,
                    "widgets": widgets,
                    "staleAfterSec": next_stale_after_sec,
                    "starterQuestions": next_starters,
                    "confirmedAt": now,
                    "confirmedBy": clean_actor,
                    "requestId": request_id,
                    "codingComplete": false,
                    "completionTruth": "bot_milestone",
                });
                let confirmed_str = serde_json::to_string(&confirmed_layout)?;
                let milestones_str = serde_json::to_string(&milestones)?;

                tx.execute(
                    "UPDATE bot_dashboards \
                     SET goal = ?2, milestones_json = ?3, starter_questions_json = ?4, \
                         layout_preview_json = NULL, confirmed_layout_json = ?5, \
                         confirmed_version = ?6, confirmed_at = ?7, confirmed_by = ?8, \
                         stale_after_sec = ?9, updated_at = ?7 \
                     WHERE bot_id = ?1",
                    params![
                        canonical_id,
                        goal,
                        milestones_str,
                        next_starters_str,
                        confirmed_str,
                        next_version,
                        now,
                        clean_actor,
                        next_stale_after_sec
                    ],
                )?;
                tx.execute(
                    "INSERT INTO bot_dashboard_confirm_receipts \
                     (bot_id, request_id, preview_sha256, confirmed_version, confirmed_layout_json, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        canonical_id,
                        request_id,
                        expected_sha,
                        next_version,
                        confirmed_str,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.dashboard.confirmed",
                    &json!({
                        "botId": canonical_id,
                        "confirmedVersion": next_version,
                        "layoutSha256": expected_sha,
                        "requestId": request_id,
                        "codingComplete": false,
                    }),
                )?;

                Ok(json!({
                    "botId": canonical_id,
                    "confirmed": confirmed_layout,
                    "confirmedVersion": next_version,
                    "confirmedAt": now,
                    "requestId": request_id,
                    "idempotentReplay": false,
                    "codingComplete": false,
                    "completionTruth": "bot_milestone",
                }))
            })
        })
    }

    pub fn record_bot_dashboard_metrics(
        &self,
        bot_id: &str,
        body: &Value,
        now_ms: i64,
    ) -> Result<Value, DbError> {
        let items = body
            .get("metrics")
            .and_then(Value::as_array)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_metrics_payload",
                message: "Expected metrics array".to_string(),
            })?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (canonical_id, bot) = resolve_canonical_bot(tx, bot_id)?;
                let existing = load_dashboard_row_on_conn(tx, &canonical_id)?;
                check_not_revoked(existing.as_ref())?;
                check_not_deleted(existing.as_ref())?;

                let mut metric_map: BTreeMap<String, Value> = existing
                    .as_ref()
                    .and_then(|r| serde_json::from_str::<Vec<Value>>(&r.metrics_json).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|m| {
                        let id = m.get("metricId").and_then(Value::as_str)?.to_string();
                        Some((id, m))
                    })
                    .collect();
                let mut seen_keys: Vec<String> = existing
                    .as_ref()
                    .and_then(|r| serde_json::from_str::<Vec<String>>(&r.metric_event_keys_json).ok())
                    .unwrap_or_default();
                let mut key_set: BTreeSet<String> = seen_keys.iter().cloned().collect();
                let default_stale = existing
                    .as_ref()
                    .map(|r| r.stale_after_sec)
                    .unwrap_or(DEFAULT_STALE_AFTER_SEC);
                let mut deduplicated_events = 0usize;
                let mut latest_updated_at = existing.as_ref().and_then(|r| r.last_data_updated_at);

                for item in items.iter().take(MAX_METRICS) {
                    let metric_id = item
                        .get("metricId")
                        .and_then(Value::as_str)
                        .map(|s| sanitize_text(s, 64))
                        .unwrap_or_default();
                    if metric_id.is_empty() {
                        return Err(DbError::InvalidInput {
                            code: "invalid_metric_id",
                            message: "metricId must be non-empty".to_string(),
                        });
                    }
                    let event_key = item
                        .get("eventKey")
                        .and_then(Value::as_str)
                        .map(|s| sanitize_text(s, 128))
                        .filter(|s| !s.is_empty());
                    if let Some(ref key) = event_key {
                        if key_set.contains(key) {
                            deduplicated_events += 1;
                            continue;
                        }
                        key_set.insert(key.clone());
                        seen_keys.push(key.clone());
                        if seen_keys.len() > MAX_EVENT_KEYS {
                            let removed = seen_keys.remove(0);
                            key_set.remove(&removed);
                        }
                    }
                    let label = item
                        .get("label")
                        .and_then(Value::as_str)
                        .map(|s| sanitize_text(s, 120))
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            metric_map
                                .get(&metric_id)
                                .and_then(|m| m.get("label"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                        })
                        .unwrap_or_else(|| metric_id.clone());
                    let existing_metric = metric_map.get(&metric_id);
                    let unit = match item.get("unit") {
                        Some(v) => v
                            .as_str()
                            .map(|s| sanitize_text(s, 32))
                            .unwrap_or_default(),
                        None => existing_metric
                            .and_then(|m| m.get("unit"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                            .unwrap_or_default(),
                    };
                    let stale_after_sec = item
                        .get("staleAfterSec")
                        .and_then(Value::as_i64)
                        .or_else(|| {
                            existing_metric
                                .and_then(|m| m.get("staleAfterSec"))
                                .and_then(Value::as_i64)
                        })
                        .unwrap_or(default_stale)
                        .clamp(1, MAX_STALE_AFTER_SEC);
                    let updated_at = match item.get("updatedAt") {
                        Some(Value::Null) => None,
                        Some(v) => Some(v.as_i64().ok_or_else(|| DbError::InvalidInput {
                            code: "invalid_metric_timestamp",
                            message: "updatedAt must be integer epoch millis or null".to_string(),
                        })?),
                        None => Some(now_ms),
                    };
                    if let Some(ts) = updated_at {
                        latest_updated_at = Some(latest_updated_at.map_or(ts, |prev| prev.max(ts)));
                    }

                    let next_value = if let Some(delta_val) = item.get("delta") {
                        if delta_val.is_null() {
                            None
                        } else {
                            let delta = delta_val.as_f64().filter(|n| n.is_finite()).ok_or_else(
                                || DbError::InvalidInput {
                                    code: "invalid_metric_value",
                                    message: "delta must be a finite number or null".to_string(),
                                },
                            )?;
                            match existing_metric {
                                Some(prev_metric) => prev_metric
                                    .get("value")
                                    .and_then(Value::as_f64)
                                    .map(|prev| prev + delta),
                                None => Some(delta),
                            }
                        }
                    } else if let Some(raw_val) = item.get("value") {
                        if raw_val.is_null() {
                            None
                        } else {
                            let n = raw_val.as_f64().filter(|v| v.is_finite()).ok_or_else(
                                || DbError::InvalidInput {
                                    code: "invalid_metric_value",
                                    message: "value must be a finite number or null".to_string(),
                                },
                            )?;
                            Some(n)
                        }
                    } else {
                        existing_metric
                            .and_then(|m| m.get("value"))
                            .and_then(Value::as_f64)
                    };

                    let diagnostic = match item.get("diagnostic") {
                        Some(Value::Null) => None,
                        Some(v) => v.as_str().map(|s| sanitize_text(s, 200)),
                        None => existing_metric
                            .and_then(|m| m.get("diagnostic"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string),
                    };

                    let mut rec = json!({
                        "metricId": metric_id,
                        "label": label,
                        "value": next_value,
                        "valueState": if next_value.is_some() { "known" } else { "unknown" },
                        "isZero": next_value.is_some_and(|v| v == 0.0),
                        "unit": unit,
                        "updatedAt": updated_at,
                        "staleAfterSec": stale_after_sec,
                    });
                    if let Some(diag) = diagnostic
                        && let Some(obj) = rec.as_object_mut()
                    {
                        obj.insert("diagnostic".to_string(), json!(diag));
                    }
                    metric_map.insert(metric_id, rec);
                }

                let metrics_vec: Vec<Value> = metric_map.into_values().collect();
                let metrics_str = serde_json::to_string(&metrics_vec)?;
                let keys_str = serde_json::to_string(&seen_keys)?;

                if existing.is_some() {
                    tx.execute(
                        "UPDATE bot_dashboards \
                         SET metrics_json = ?2, metric_event_keys_json = ?3, \
                             last_data_updated_at = ?4, updated_at = ?5 \
                         WHERE bot_id = ?1",
                        params![canonical_id, metrics_str, keys_str, latest_updated_at, now_ms],
                    )?;
                } else {
                    let starters_str = serde_json::to_string(&default_starter_questions_for_bot(&bot))?;
                    tx.execute(
                        "INSERT INTO bot_dashboards \
                         (bot_id, goal, milestones_json, starter_questions_json, layout_preview_json, \
                          confirmed_layout_json, confirmed_version, metrics_json, metric_event_keys_json, \
                          decision_items_json, stale_after_sec, last_data_updated_at, created_at, updated_at) \
                         VALUES (?1, '', '[]', ?2, NULL, NULL, 0, ?3, ?4, '[]', ?5, ?6, ?7, ?7)",
                        params![
                            canonical_id,
                            starters_str,
                            metrics_str,
                            keys_str,
                            DEFAULT_STALE_AFTER_SEC,
                            latest_updated_at,
                            now_ms
                        ],
                    )?;
                }

                let evaluated: Vec<Value> = metrics_vec
                    .iter()
                    .map(|m| evaluate_metric_freshness(m, default_stale, now_ms))
                    .collect();
                let (freshness, stale) =
                    compute_dashboard_freshness(&evaluated, latest_updated_at, default_stale, now_ms);

                Ok(json!({
                    "botId": canonical_id,
                    "metrics": evaluated,
                    "deduplicatedEvents": deduplicated_events,
                    "freshness": freshness,
                    "stale": stale,
                }))
            })
        })
    }

    pub fn upsert_bot_dashboard_decisions(
        &self,
        bot_id: &str,
        body: &Value,
        actor_kind: &str,
    ) -> Result<Value, DbError> {
        let items = body
            .get("decisionItems")
            .and_then(Value::as_array)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_decisions_payload",
                message: "Expected decisionItems array".to_string(),
            })?;
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (canonical_id, bot) = resolve_canonical_bot(tx, bot_id)?;
                let existing = load_dashboard_row_on_conn(tx, &canonical_id)?;
                check_not_revoked(existing.as_ref())?;
                check_not_deleted(existing.as_ref())?;

                let mut normalized = Vec::new();
                for (idx, item) in items.iter().take(MAX_DECISIONS).enumerate() {
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)
                        .map(|s| sanitize_text(s, 160))
                        .unwrap_or_default();
                    if title.is_empty() {
                        return Err(DbError::InvalidInput {
                            code: "invalid_decision_title",
                            message: format!("Decision item at index {idx} requires non-empty title"),
                        });
                    }
                    let item_id = item
                        .get("itemId")
                        .and_then(Value::as_str)
                        .map(|s| sanitize_text(s, 64))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("dec-{}", idx + 1));
                    let reason = item
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(|s| sanitize_text(s, 300))
                        .unwrap_or_default();
                    let status = item
                        .get("status")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "open".to_string());
                    if !matches!(status.as_str(), "open" | "resolved" | "dismissed") {
                        return Err(DbError::InvalidInput {
                            code: "invalid_decision_status",
                            message: format!("Unsupported decision status '{status}'"),
                        });
                    }
                    if status != "open" {
                        ensure_owner_actor(actor_kind)?;
                    }
                    let evidence_links =
                        parse_evidence_links(tx, &canonical_id, item.get("evidenceLinks"))?;
                    normalized.push(json!({
                        "itemId": item_id,
                        "title": title,
                        "reason": reason,
                        "status": status,
                        "evidenceLinks": evidence_links,
                        "updatedAt": now,
                    }));
                }

                let decisions_str = serde_json::to_string(&normalized)?;
                if existing.is_some() {
                    tx.execute(
                        "UPDATE bot_dashboards SET decision_items_json = ?2, updated_at = ?3 WHERE bot_id = ?1",
                        params![canonical_id, decisions_str, now],
                    )?;
                } else {
                    let starters_str =
                        serde_json::to_string(&default_starter_questions_for_bot(&bot))?;
                    tx.execute(
                        "INSERT INTO bot_dashboards \
                         (bot_id, goal, milestones_json, starter_questions_json, layout_preview_json, \
                          confirmed_layout_json, confirmed_version, metrics_json, metric_event_keys_json, \
                          decision_items_json, stale_after_sec, created_at, updated_at) \
                         VALUES (?1, '', '[]', ?2, NULL, NULL, 0, '[]', '[]', ?3, ?4, ?5, ?5)",
                        params![
                            canonical_id,
                            starters_str,
                            decisions_str,
                            DEFAULT_STALE_AFTER_SEC,
                            now
                        ],
                    )?;
                }
                Ok(json!({
                    "botId": canonical_id,
                    "decisionItems": normalized,
                }))
            })
        })
    }

    pub fn delete_bot_dashboard(&self, bot_id: &str) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (canonical_id, _) = resolve_canonical_bot(tx, bot_id)?;
                let existing = load_dashboard_row_on_conn(tx, &canonical_id)?;
                check_not_revoked(existing.as_ref())?;
                if existing.is_none() {
                    return Err(DbError::NotFound {
                        code: "dashboard_not_found",
                        message: format!("Dashboard for bot {canonical_id} not found"),
                    });
                }
                tx.execute(
                    "UPDATE bot_dashboards SET deleted_at = COALESCE(deleted_at, ?2), updated_at = ?2 WHERE bot_id = ?1",
                    params![canonical_id, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.dashboard.deleted",
                    &json!({ "botId": canonical_id, "deletedAt": now }),
                )?;
                Ok(json!({
                    "ok": true,
                    "botId": canonical_id,
                    "state": "deleted",
                    "deletedAt": now,
                    "canRestore": true,
                }))
            })
        })
    }

    pub fn restore_bot_dashboard(&self, bot_id: &str) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (canonical_id, _) = resolve_canonical_bot(tx, bot_id)?;
                let existing = load_dashboard_row_on_conn(tx, &canonical_id)?;
                check_not_revoked(existing.as_ref())?;
                let stored = existing.ok_or_else(|| DbError::NotFound {
                    code: "dashboard_not_found",
                    message: format!("Dashboard for bot {canonical_id} not found"),
                })?;
                if stored.deleted_at.is_none() {
                    return Err(DbError::Conflict {
                        code: "dashboard_not_deleted",
                        message: "Dashboard is not deleted".to_string(),
                    });
                }
                tx.execute(
                    "UPDATE bot_dashboards SET deleted_at = NULL, updated_at = ?2 WHERE bot_id = ?1",
                    params![canonical_id, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.dashboard.restored",
                    &json!({ "botId": canonical_id, "restoredAt": now }),
                )?;
                Ok(json!({
                    "ok": true,
                    "botId": canonical_id,
                    "restored": true,
                    "confirmedVersion": stored.confirmed_version,
                }))
            })
        })
    }

    pub fn revoke_bot_dashboard(&self, bot_id: &str) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (canonical_id, bot) = resolve_canonical_bot(tx, bot_id)?;
                let existing = load_dashboard_row_on_conn(tx, &canonical_id)?;
                if existing.is_some() {
                    tx.execute(
                        "UPDATE bot_dashboards \
                         SET layout_preview_json = NULL, revoked_at = COALESCE(revoked_at, ?2), updated_at = ?2 \
                         WHERE bot_id = ?1",
                        params![canonical_id, now],
                    )?;
                } else {
                    let starters_str =
                        serde_json::to_string(&default_starter_questions_for_bot(&bot))?;
                    tx.execute(
                        "INSERT INTO bot_dashboards \
                         (bot_id, goal, milestones_json, starter_questions_json, layout_preview_json, \
                          confirmed_layout_json, confirmed_version, metrics_json, metric_event_keys_json, \
                          decision_items_json, stale_after_sec, revoked_at, created_at, updated_at) \
                         VALUES (?1, '', '[]', ?2, NULL, NULL, 0, '[]', '[]', '[]', ?3, ?4, ?4, ?4)",
                        params![canonical_id, starters_str, DEFAULT_STALE_AFTER_SEC, now],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "bot.dashboard.revoked",
                    &json!({ "botId": canonical_id, "revokedAt": now }),
                )?;
                Ok(json!({
                    "ok": true,
                    "botId": canonical_id,
                    "revoked": true,
                    "revokedAt": now,
                }))
            })
        })
    }
}
