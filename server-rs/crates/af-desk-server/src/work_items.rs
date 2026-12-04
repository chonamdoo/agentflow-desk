use std::sync::Arc;

use af_desk_db::rusqlite::{OptionalExtension, params};
use af_desk_db::validation::truncate_utf8_bytes;
use af_desk_db::{
    DbError, DeskDb, SessionRecord, SessionWorkItemRecord, TransitionSessionWorkItemInput,
    UpsertSessionWorkItemInput,
};
use af_redact::RedactedText;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::prompt_compaction::LiveOpenItemRef;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch4::sync_db_events_and_notify;
use crate::routes_wave0::json_response_opts;
use crate::session_runner::CliUsageSnapshot;

/// Environment variable disabling Class B work-item auto-reinjection while keeping Class A API/DB/UI active.
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
/// Header line rendered at the top of a live `[Open Work Items]` reinjection block.
pub const OPEN_WORK_ITEMS_HEADER: &str = "[Open Work Items]";
/// Strict upper bound in UTF-8 bytes for a rendered `[Open Work Items]` reinjection block.
pub const OPEN_WORK_ITEMS_MAX_BYTES: usize = 1_536;
/// Minimum prior context tokens required before treating a sharp drop as CLI auto-compaction.
pub const AUTO_COMPACT_MIN_PREV_TOKENS: i64 = 10_000;
/// Percentage ceiling (`current * 100 <= previous * 65`) used to detect a >= 35% context drop.
pub const AUTO_COMPACT_DROP_PERCENT_CEILING: i64 = 65;

/// MCP tool name for listing work items attached to a session.
pub const MCP_TOOL_WORK_ITEMS_LIST: &str = "desk.session.work_items.list";
/// MCP tool name for creating or updating a session work item.
pub const MCP_TOOL_WORK_ITEMS_UPSERT: &str = "desk.session.work_items.upsert";
/// MCP tool name for transitioning a session work item's status with completion evidence.
pub const MCP_TOOL_WORK_ITEMS_TRANSITION: &str = "desk.session.work_items.transition";

const COMPACT_PENDING_FLAG_PREFIX: &str = "work_items_compact_pending:";

/// Turn-level signals determining whether Class B live work-item reinjection should run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkItemReinjectionContext {
    pub is_resumed_turn: bool,
    pub is_compacted_turn: bool,
    pub is_reseed_turn: bool,
    pub auto_compaction_detected: bool,
}

/// Returns true when `AFDESK_B_OFF` is enabled, turning off Class B automatic reinjection cleanly.
pub fn is_class_b_work_items_disabled() -> bool {
    std::env::var(CLASS_B_OFF_ENV)
        .ok()
        .is_some_and(|raw| is_truthy_flag(&raw))
}

fn is_truthy_flag(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Returns true when `current_tokens` dropped by at least 35% from a non-trivial `previous_tokens` context.
pub fn detect_context_token_drop(previous_tokens: i64, current_tokens: i64) -> bool {
    previous_tokens >= AUTO_COMPACT_MIN_PREV_TOKENS
        && current_tokens > 0
        && current_tokens.saturating_mul(100)
            <= previous_tokens.saturating_mul(AUTO_COMPACT_DROP_PERCENT_CEILING)
}

/// Evaluates whether a turn should receive a live `[Open Work Items]` block under the Class B toggle.
pub fn should_reinject_open_work_items_with_flag(
    class_b_disabled: bool,
    open_item_count: usize,
    ctx: WorkItemReinjectionContext,
) -> bool {
    if class_b_disabled || open_item_count == 0 {
        return false;
    }
    ctx.is_compacted_turn
        || ctx.is_reseed_turn
        || ctx.auto_compaction_detected
        || ctx.is_resumed_turn
}

/// Evaluates whether a turn should receive a live `[Open Work Items]` block reading `AFDESK_B_OFF`.
pub fn should_reinject_open_work_items(
    open_item_count: usize,
    ctx: WorkItemReinjectionContext,
) -> bool {
    should_reinject_open_work_items_with_flag(is_class_b_work_items_disabled(), open_item_count, ctx)
}

/// Converts open `SessionWorkItemRecord` rows into live `LiveOpenItemRef::WorkItem` entries in deterministic order.
pub fn to_live_work_item_refs(items: &[SessionWorkItemRecord]) -> Vec<LiveOpenItemRef> {
    items
        .iter()
        .filter(|item| item.is_open_for_reinjection())
        .map(|item| LiveOpenItemRef::WorkItem {
            id: item.id.clone(),
            origin_turn_seq: item.origin_turn_seq,
            status: item.status.clone(),
            title: item.title.clone(),
            verbatim_constraint: item.verbatim_constraint.clone(),
        })
        .collect()
}

/// Renders a live, deterministic `[Open Work Items]` block strictly bounded to `<= 1,536` UTF-8 bytes.
pub fn render_open_work_items_block(items: &[SessionWorkItemRecord]) -> Option<String> {
    let refs = to_live_work_item_refs(items);
    if refs.is_empty() {
        return None;
    }
    let mut out = String::from(OPEN_WORK_ITEMS_HEADER);
    let mut omitted = 0usize;
    for (idx, item) in refs.iter().enumerate() {
        let safe_line = RedactedText::redact(&item.render_line()).into_inner();
        let needed = 1 + safe_line.len();
        if out.len() + needed <= OPEN_WORK_ITEMS_MAX_BYTES {
            out.push('\n');
            out.push_str(&safe_line);
        } else if idx == 0 {
            let budget = OPEN_WORK_ITEMS_MAX_BYTES.saturating_sub(out.len() + 1);
            if budget > 0 {
                out.push('\n');
                out.push_str(truncate_utf8_bytes(&safe_line, budget));
            }
            omitted = refs.len().saturating_sub(1);
            break;
        } else {
            omitted = refs.len().saturating_sub(idx);
            break;
        }
    }
    if omitted > 0 {
        let note = format!("\n... (+{omitted} more open work items)");
        if out.len() + note.len() <= OPEN_WORK_ITEMS_MAX_BYTES {
            out.push_str(&note);
        }
    }
    debug_assert!(out.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
    Some(out)
}

fn compact_pending_flag_key(session_id: &str) -> String {
    format!("{COMPACT_PENDING_FLAG_PREFIX}{session_id}")
}

/// Persists a pending compaction/auto-compaction marker for `session_id` so the next turn reinjects live open items.
pub fn mark_session_compacted(db: &DeskDb, session_id: &str, reason: &str) {
    let key = compact_pending_flag_key(session_id);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let _ = db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, reason, now_ms],
        )?;
        Ok(())
    });
}

/// Checks whether a manual `/compact` or CLI auto-compaction marker is pending for `session_id`.
pub fn has_session_compaction_pending(db: &DeskDb, session_id: &str) -> bool {
    let key = compact_pending_flag_key(session_id);
    db.with_conn(|conn| {
        let row: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                [&key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(row.is_some())
    })
    .unwrap_or(false)
}

/// Clears any pending compaction marker for `session_id` once a turn completes cleanly.
pub fn clear_session_compaction_pending(db: &DeskDb, session_id: &str) {
    let key = compact_pending_flag_key(session_id);
    let _ = db.with_conn(|conn| {
        conn.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?;
        Ok(())
    });
}

/// Detects CLI auto-compaction from explicit `compact_boundary` stream events or sharp `last_context_tokens` drops.
pub fn observe_turn_compaction_signals(
    db: &DeskDb,
    session_id: &str,
    prev_last_context_tokens: Option<i64>,
    usage: Option<&CliUsageSnapshot>,
) -> Option<&'static str> {
    clear_session_compaction_pending(db, session_id);
    let snapshot = usage?;
    let detected_reason = if snapshot.compact_boundary_seen() {
        Some("compact_boundary")
    } else if let (Some(prev), Some(cur)) = (prev_last_context_tokens, snapshot.last_context_tokens())
        && detect_context_token_drop(prev, cur)
    {
        Some("context_token_drop")
    } else if let (Some(peak), Some(cur)) = (
        snapshot.peak_context_tokens(),
        snapshot.last_context_tokens(),
    ) && detect_context_token_drop(peak, cur)
    {
        Some("intra_turn_context_drop")
    } else {
        None
    };

    if let Some(reason) = detected_reason {
        mark_session_compacted(db, session_id, reason);
    }
    detected_reason
}

/// Single Class B entry point invoked by `session_runner` to build the live `[Open Work Items]` prompt prefix.
pub async fn build_open_work_items_block(
    db: &Arc<DeskDb>,
    session: &SessionRecord,
    is_compacted_turn: bool,
    is_reseed_turn: bool,
) -> Option<String> {
    if is_class_b_work_items_disabled() {
        return None;
    }
    let has_resume = session
        .resume_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let sid = session.id.clone();
    let (open_items, auto_compaction_detected) = run_db(db, move |d| {
        let items = d.list_open_session_work_items(&sid)?;
        let pending = has_session_compaction_pending(d, &sid);
        Ok((items, pending))
    })
    .await
    .ok()?;

    let ctx = WorkItemReinjectionContext {
        is_resumed_turn: has_resume,
        is_compacted_turn,
        is_reseed_turn,
        auto_compaction_detected,
    };
    if !should_reinject_open_work_items(open_items.len(), ctx) {
        return None;
    }
    render_open_work_items_block(&open_items)
}

/// Prepends a rendered `[Open Work Items]` block to a user prompt without altering static system instructions.
pub fn prepend_open_work_items_block(prompt: &str, work_items_block: Option<&str>) -> String {
    match work_items_block
        .map(str::trim)
        .filter(|block| !block.is_empty())
    {
        Some(block) if prompt.trim().is_empty() => block.to_string(),
        Some(block) => format!("{block}\n\n{prompt}"),
        None => prompt.to_string(),
    }
}

fn parse_optional_string_field(body: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        body.get(*key)
            .and_then(Value::as_str)
            .map(ToString::to_string)
    })
}

fn parse_nullable_string_field(body: &Value, keys: &[&str]) -> Option<Option<String>> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Some(None),
                Value::String(s) => Some(Some(s.clone())),
                _ => None,
            };
        }
    }
    None
}

/// Parses a JSON payload for REST or MCP work-item creation/upsert.
pub fn parse_upsert_work_item_input(body: &Value) -> Result<UpsertSessionWorkItemInput, DbError> {
    let title = parse_optional_string_field(body, &["title"]).unwrap_or_default();
    let origin_turn_seq = match body
        .get("originTurnSeq")
        .or_else(|| body.get("origin_turn_seq"))
    {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_i64().ok_or_else(|| DbError::InvalidInput {
            code: "invalid_origin_turn_seq",
            message: "originTurnSeq must be an integer".to_string(),
        })?),
    };
    Ok(UpsertSessionWorkItemInput {
        id: parse_optional_string_field(body, &["id", "itemId", "item_id"]),
        project_id: parse_optional_string_field(body, &["projectId", "project_id"]),
        origin_turn_seq,
        title,
        verbatim_constraint: parse_optional_string_field(
            body,
            &["verbatimConstraint", "verbatim_constraint"],
        ),
        status: parse_optional_string_field(body, &["status"]),
        evidence_ref: parse_optional_string_field(body, &["evidenceRef", "evidence_ref"]),
    })
}

/// Parses a JSON payload for REST or MCP work-item status transition.
pub fn parse_transition_work_item_input(
    body: &Value,
) -> Result<TransitionSessionWorkItemInput, DbError> {
    Ok(TransitionSessionWorkItemInput {
        status: parse_optional_string_field(body, &["status"]),
        evidence_ref: parse_nullable_string_field(body, &["evidenceRef", "evidence_ref"]),
        title: parse_optional_string_field(body, &["title"]),
        verbatim_constraint: parse_nullable_string_field(
            body,
            &["verbatimConstraint", "verbatim_constraint"],
        ),
    })
}

/// Handles `GET/POST /api/sessions/:id/work-items` and `PATCH /api/sessions/:id/work-items/:item_id`.
pub async fn handle_session_work_items_route(
    method: &Method,
    sid: String,
    action: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if action == "work-items" {
        if *method == Method::GET {
            let sid_read = sid.clone();
            let res = run_db(ctx.db, move |db| db.list_session_work_items(&sid_read)).await;
            return Some(match res {
                Ok(items) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "sessionId": sid, "workItems": items }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let input = match parse_upsert_work_item_input(&body) {
                Ok(inp) => inp,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let sid_write = sid.clone();
            let res = run_db(ctx.db, move |db| {
                let outcome = db.upsert_session_work_item(&sid_write, input)?;
                let work_items = db.list_session_work_items(&sid_write)?;
                Ok((outcome, work_items))
            })
            .await;
            if res.is_ok() {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            return Some(match res {
                Ok((outcome, work_items)) => {
                    let status = if outcome.created {
                        StatusCode::CREATED
                    } else {
                        StatusCode::OK
                    };
                    json_response_opts(
                        status,
                        &json!({
                            "sessionId": sid,
                            "workItem": outcome.item,
                            "workItems": work_items,
                            "seq": outcome.seq,
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        return None;
    }

    if let Some(item_id) = action.strip_prefix("work-items/")
        && !item_id.is_empty()
        && !item_id.contains('/')
        && *method == Method::PATCH
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let input = match parse_transition_work_item_input(&body) {
            Ok(inp) => inp,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let sid_write = sid.clone();
        let iid = item_id.to_string();
        let res = run_db(ctx.db, move |db| {
            let (item, seq) = db.transition_session_work_item(&sid_write, &iid, input)?;
            let work_items = db.list_session_work_items(&sid_write)?;
            Ok((item, seq, work_items))
        })
        .await;
        if res.is_ok() {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        return Some(match res {
            Ok((item, seq, work_items)) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "sessionId": sid,
                    "workItem": item,
                    "workItems": work_items,
                    "seq": seq,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    None
}

/// Returns MCP tool descriptors for `desk.session.work_items.{list,upsert,transition}`.
pub fn mcp_work_item_tool_descriptors() -> Vec<Value> {
    vec![
        json!({
            "name": MCP_TOOL_WORK_ITEMS_LIST,
            "description": "List persistent work items for a session",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" }
                },
                "required": ["sessionId"]
            }
        }),
        json!({
            "name": MCP_TOOL_WORK_ITEMS_UPSERT,
            "description": "Create or update a persistent session work item",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "id": { "type": "string" },
                    "originTurnSeq": { "type": "integer", "minimum": 0 },
                    "title": { "type": "string" },
                    "verbatimConstraint": { "type": "string" },
                    "status": {
                        "type": "string",
                        "enum": ["open", "in_progress", "blocked", "verified_done", "dropped_by_user"]
                    },
                    "evidenceRef": { "type": "string" }
                },
                "required": ["sessionId", "title"]
            }
        }),
        json!({
            "name": MCP_TOOL_WORK_ITEMS_TRANSITION,
            "description": "Transition a session work item status; verified_done requires non-empty evidenceRef",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "itemId": { "type": "string" },
                    "status": {
                        "type": "string",
                        "enum": ["open", "in_progress", "blocked", "verified_done", "dropped_by_user"]
                    },
                    "evidenceRef": { "type": "string" },
                    "title": { "type": "string" },
                    "verbatimConstraint": { "type": "string" }
                },
                "required": ["sessionId", "itemId", "status"]
            }
        }),
    ]
}

fn require_mcp_string(args: &Value, key: &str, code: &'static str) -> Result<String, DbError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| DbError::InvalidInput {
            code,
            message: format!("{key} must be a non-empty string"),
        })
}

/// Executes a `desk.session.work_items.*` MCP tool call and reports `(structured_output, mutated)`.
pub async fn execute_mcp_work_items_tool(
    tool: &str,
    args: &Value,
    db: &Arc<DeskDb>,
) -> Option<Result<(Value, bool), DbError>> {
    match tool {
        MCP_TOOL_WORK_ITEMS_LIST => {
            let sid = match require_mcp_string(args, "sessionId", "missing_session_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            let sid_q = sid.clone();
            let res = run_db(db, move |d| d.list_session_work_items(&sid_q)).await;
            Some(res.map(|items| (json!({ "sessionId": sid, "workItems": items }), false)))
        }
        MCP_TOOL_WORK_ITEMS_UPSERT => {
            let sid = match require_mcp_string(args, "sessionId", "missing_session_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            let input = match parse_upsert_work_item_input(args) {
                Ok(inp) => inp,
                Err(err) => return Some(Err(err)),
            };
            let sid_w = sid.clone();
            let res = run_db(db, move |d| {
                let outcome = d.upsert_session_work_item(&sid_w, input)?;
                let work_items = d.list_session_work_items(&sid_w)?;
                Ok((outcome, work_items))
            })
            .await;
            Some(res.map(|(outcome, work_items)| {
                (
                    json!({
                        "sessionId": sid,
                        "created": outcome.created,
                        "workItem": outcome.item,
                        "workItems": work_items,
                        "seq": outcome.seq,
                    }),
                    true,
                )
            }))
        }
        MCP_TOOL_WORK_ITEMS_TRANSITION => {
            let sid = match require_mcp_string(args, "sessionId", "missing_session_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            let item_id = match require_mcp_string(args, "itemId", "missing_item_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            let input = match parse_transition_work_item_input(args) {
                Ok(inp) => inp,
                Err(err) => return Some(Err(err)),
            };
            let sid_w = sid.clone();
            let res = run_db(db, move |d| {
                let (item, seq) = d.transition_session_work_item(&sid_w, &item_id, input)?;
                let work_items = d.list_session_work_items(&sid_w)?;
                Ok((item, seq, work_items))
            })
            .await;
            Some(res.map(|(item, seq, work_items)| {
                (
                    json!({
                        "sessionId": sid,
                        "workItem": item,
                        "workItems": work_items,
                        "seq": seq,
                    }),
                    true,
                )
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use af_desk_db::SessionWorkItemRecord;

    use super::{
        OPEN_WORK_ITEMS_HEADER, OPEN_WORK_ITEMS_MAX_BYTES, WorkItemReinjectionContext,
        detect_context_token_drop, render_open_work_items_block,
        should_reinject_open_work_items_with_flag,
    };

    fn sample_item(id: &str, seq: i64, status: &str, title: &str, constraint: Option<&str>) -> SessionWorkItemRecord {
        SessionWorkItemRecord {
            id: id.to_string(),
            session_id: "sess-1".to_string(),
            project_id: None,
            origin_turn_seq: seq,
            title: title.to_string(),
            verbatim_constraint: constraint.map(ToString::to_string),
            status: status.to_string(),
            evidence_ref: None,
            created_at: "2026-12-04T00:00:00Z".to_string(),
            updated_at: "2026-12-04T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn render_open_work_items_block_excludes_done_and_enforces_1536_byte_cap() {
        let items = vec![
            sample_item("wi-1", 1, "open", "Build schema", Some("Keep CHECK constraint")),
            sample_item("wi-2", 2, "verified_done", "Already done", Some("Do not inject")),
            sample_item("wi-3", 3, "in_progress", "Wire REST API", Some("Return HTTP 400")),
            sample_item("wi-4", 4, "dropped_by_user", "User dropped", Some("Skip me")),
            sample_item("wi-5", 5, "blocked", "Verify GPUI bar", Some("0 raw hex")),
        ];
        let block = render_open_work_items_block(&items).expect("open block");
        assert!(block.starts_with(OPEN_WORK_ITEMS_HEADER));
        assert!(block.contains("wi-1"));
        assert!(block.contains("Keep CHECK constraint"));
        assert!(block.contains("wi-3"));
        assert!(block.contains("Return HTTP 400"));
        assert!(block.contains("wi-5"));
        assert!(block.contains("0 raw hex"));
        assert!(!block.contains("wi-2"));
        assert!(!block.contains("Already done"));
        assert!(!block.contains("wi-4"));
        assert!(!block.contains("User dropped"));
        assert!(block.len() <= OPEN_WORK_ITEMS_MAX_BYTES);

        let huge: Vec<SessionWorkItemRecord> = (1..=40)
            .map(|i| {
                sample_item(
                    &format!("wi-{i:02}"),
                    i,
                    "open",
                    &format!("한국어 작업 항목 번호 {i:02} 세부 구현"),
                    Some("제약 조건 원문을 그대로 유지하면서 1536 바이트 상한을 초과하지 않아야 합니다."),
                )
            })
            .collect();
        let bounded = render_open_work_items_block(&huge).expect("bounded block");
        assert!(bounded.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        assert!(bounded.contains("wi-01"));
    }

    #[test]
    fn class_b_toggle_and_zero_open_items_prevent_injection() {
        let active = WorkItemReinjectionContext {
            is_resumed_turn: true,
            is_compacted_turn: true,
            is_reseed_turn: true,
            auto_compaction_detected: true,
        };
        assert!(!should_reinject_open_work_items_with_flag(true, 5, active));
        assert!(!should_reinject_open_work_items_with_flag(false, 0, active));
        assert!(should_reinject_open_work_items_with_flag(false, 2, active));
        assert!(!should_reinject_open_work_items_with_flag(
            false,
            2,
            WorkItemReinjectionContext::default()
        ));
    }

    #[test]
    fn context_token_drop_detects_auto_compaction_deterministically() {
        assert!(detect_context_token_drop(120_000, 35_000));
        assert!(detect_context_token_drop(20_000, 12_000));
        assert!(!detect_context_token_drop(20_000, 18_000));
        assert!(!detect_context_token_drop(5_000, 1_000));
        assert!(!detect_context_token_drop(100_000, 0));
    }
}
