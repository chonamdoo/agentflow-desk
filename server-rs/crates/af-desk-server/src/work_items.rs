use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::rusqlite::{OptionalExtension, params};
use af_desk_db::validation::truncate_utf8_bytes;
use af_desk_db::{
    DbError, DeskDb, SessionRecord, SessionWorkItemRecord, TransitionSessionWorkItemInput,
    UpsertSessionWorkItemInput, WorkItemActor,
};
use af_redact::{RedactedText, sha256_hex};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::features::realtime::mcp_endpoint::McpCaller;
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
/// Deterministic error code returned when a scoped MCP token requests a different session's work items.
pub const ERR_MCP_SESSION_SCOPE_MISMATCH: &str = "mcp_session_scope_mismatch";

const COMPACT_PENDING_FLAG_PREFIX: &str = "work_items_compact_pending:";
const MAX_DELIVERY_CACHE_ENTRIES: usize = 512;

/// Turn-level signals determining whether Class B live work-item reinjection should run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkItemReinjectionContext {
    pub is_compacted_turn: bool,
    pub is_reseed_turn: bool,
    pub auto_compaction_detected: bool,
    pub digest_changed_or_unseen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeliveredWorkItemsEntry {
    resume_token: String,
    block_sha256: String,
    last_used_seq: u64,
}

#[derive(Debug, Default)]
struct WorkItemsDeliveryCache {
    next_seq: u64,
    entries: HashMap<String, DeliveredWorkItemsEntry>,
}

impl WorkItemsDeliveryCache {
    fn is_digest_changed_or_unseen(
        &self,
        session_id: &str,
        resume_token: Option<&str>,
        block_sha256: &str,
    ) -> bool {
        let Some(norm_resume) = normalize_resume_token(resume_token) else {
            return true;
        };
        let Some(entry) = self.entries.get(session_id) else {
            return true;
        };
        entry.resume_token != norm_resume || entry.block_sha256 != block_sha256
    }

    fn record_delivered(
        &mut self,
        session_id: &str,
        resume_token: Option<&str>,
        block_sha256: Option<&str>,
    ) {
        let (Some(norm_resume), Some(digest)) =
            (normalize_resume_token(resume_token), block_sha256)
        else {
            self.entries.remove(session_id);
            return;
        };
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        if !self.entries.contains_key(session_id) && self.entries.len() >= MAX_DELIVERY_CACHE_ENTRIES
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used_seq)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest_key);
        }
        self.entries.insert(
            session_id.to_string(),
            DeliveredWorkItemsEntry {
                resume_token: norm_resume,
                block_sha256: digest.to_string(),
                last_used_seq: seq,
            },
        );
    }

    fn invalidate(&mut self, session_id: &str) {
        self.entries.remove(session_id);
    }
}

fn delivery_cache() -> &'static Mutex<WorkItemsDeliveryCache> {
    static CACHE: OnceLock<Mutex<WorkItemsDeliveryCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(WorkItemsDeliveryCache::default()))
}

fn normalize_resume_token(token: Option<&str>) -> Option<String> {
    token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Deferred Class B delivery receipt committed only after a session turn completes cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingWorkItemsDelivery {
    session_id: String,
    block_sha256: Option<String>,
}

impl PendingWorkItemsDelivery {
    /// Commits the rendered `[Open Work Items]` digest for `(session_id, resume_token)` after turn success.
    pub fn commit_delivered(self, delivered_resume_token: Option<&str>) {
        if is_class_b_work_items_disabled() {
            return;
        }
        if let Ok(mut guard) = delivery_cache().lock() {
            guard.record_delivered(
                &self.session_id,
                delivered_resume_token,
                self.block_sha256.as_deref(),
            );
        }
    }
}

/// Clears any cached `[Open Work Items]` delivery digest for `session_id`.
pub fn invalidate_session_work_items_delivery(session_id: &str) {
    if let Ok(mut guard) = delivery_cache().lock() {
        guard.invalidate(session_id);
    }
}

/// Returns true when `raw` matches the canonical Class B disable toggle (`"1"`).
pub fn is_class_b_work_items_disabled_value(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| v.trim() == "1")
}

/// Returns true when `AFDESK_B_OFF=1` is active, disabling Class B automatic reinjection and `desk_flags` I/O.
pub fn is_class_b_work_items_disabled() -> bool {
    is_class_b_work_items_disabled_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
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
        || ctx.digest_changed_or_unseen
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

fn omitted_items_footer(omitted: usize) -> String {
    format!("\n... (+{omitted} more open work items)")
}

fn rendered_lines_total_bytes(lines: &[String]) -> usize {
    OPEN_WORK_ITEMS_HEADER.len() + lines.iter().map(|line| 1 + line.len()).sum::<usize>()
}

/// Renders a live, deterministic `[Open Work Items]` block strictly bounded to `<= 1,536` UTF-8 bytes.
pub fn render_open_work_items_block(items: &[SessionWorkItemRecord]) -> Option<String> {
    let refs = to_live_work_item_refs(items);
    if refs.is_empty() {
        return None;
    }
    let rendered_lines: Vec<String> = refs
        .iter()
        .map(|item| RedactedText::redact(&item.render_line()).into_inner())
        .collect();

    if rendered_lines_total_bytes(&rendered_lines) <= OPEN_WORK_ITEMS_MAX_BYTES {
        let mut out = String::from(OPEN_WORK_ITEMS_HEADER);
        for line in &rendered_lines {
            out.push('\n');
            out.push_str(line);
        }
        debug_assert!(out.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        return Some(out);
    }

    if rendered_lines.len() == 1 {
        let mut out = String::from(OPEN_WORK_ITEMS_HEADER);
        let budget = OPEN_WORK_ITEMS_MAX_BYTES.saturating_sub(out.len() + 1);
        if budget > 0 {
            out.push('\n');
            out.push_str(truncate_utf8_bytes(&rendered_lines[0], budget));
        }
        debug_assert!(out.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        return Some(out);
    }

    let total = rendered_lines.len();
    let mut kept: Vec<String> = Vec::new();
    let mut current_bytes = OPEN_WORK_ITEMS_HEADER.len();
    for line in &rendered_lines {
        let next_bytes = current_bytes + 1 + line.len();
        if next_bytes <= OPEN_WORK_ITEMS_MAX_BYTES {
            kept.push(line.clone());
            current_bytes = next_bytes;
        } else {
            break;
        }
    }

    while kept.len() > 1 {
        let footer = omitted_items_footer(total - kept.len());
        if rendered_lines_total_bytes(&kept) + footer.len() <= OPEN_WORK_ITEMS_MAX_BYTES {
            break;
        }
        kept.pop();
    }

    let footer_for_one = omitted_items_footer(total.saturating_sub(1));
    if kept.is_empty()
        || (kept.len() == 1
            && rendered_lines_total_bytes(&kept) + footer_for_one.len() > OPEN_WORK_ITEMS_MAX_BYTES)
    {
        let budget = OPEN_WORK_ITEMS_MAX_BYTES
            .saturating_sub(OPEN_WORK_ITEMS_HEADER.len() + 1 + footer_for_one.len());
        kept.clear();
        if budget > 0 {
            kept.push(truncate_utf8_bytes(&rendered_lines[0], budget).to_string());
        }
    }

    let omitted = total.saturating_sub(kept.len());
    let mut out = String::from(OPEN_WORK_ITEMS_HEADER);
    for line in &kept {
        out.push('\n');
        out.push_str(line);
    }
    if omitted > 0 {
        out.push_str(&omitted_items_footer(omitted));
    }
    debug_assert!(out.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
    Some(out)
}

fn compact_pending_flag_key(session_id: &str) -> String {
    format!("{COMPACT_PENDING_FLAG_PREFIX}{session_id}")
}

fn mark_session_compacted_with_flag(
    class_b_disabled: bool,
    db: &DeskDb,
    session_id: &str,
    reason: &str,
) {
    if class_b_disabled {
        return;
    }
    invalidate_session_work_items_delivery(session_id);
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

/// Persists a pending compaction/auto-compaction marker for `session_id` so the next turn reinjects live open items.
pub fn mark_session_compacted(db: &DeskDb, session_id: &str, reason: &str) {
    mark_session_compacted_with_flag(is_class_b_work_items_disabled(), db, session_id, reason);
}

/// Checks whether a manual `/compact` or CLI auto-compaction marker is pending for `session_id`.
pub fn has_session_compaction_pending(db: &DeskDb, session_id: &str) -> bool {
    if is_class_b_work_items_disabled() {
        return false;
    }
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
    if is_class_b_work_items_disabled() {
        return;
    }
    let key = compact_pending_flag_key(session_id);
    let _ = db.with_conn(|conn| {
        conn.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?;
        Ok(())
    });
}

fn observe_turn_compaction_signals_with_flag(
    class_b_disabled: bool,
    db: &DeskDb,
    session_id: &str,
    prev_last_context_tokens: Option<i64>,
    usage: Option<&CliUsageSnapshot>,
) -> Option<&'static str> {
    if class_b_disabled {
        return None;
    }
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
        mark_session_compacted_with_flag(false, db, session_id, reason);
    }
    detected_reason
}

/// Detects CLI auto-compaction from explicit `compact_boundary` stream events or sharp `last_context_tokens` drops.
pub fn observe_turn_compaction_signals(
    db: &DeskDb,
    session_id: &str,
    prev_last_context_tokens: Option<i64>,
    usage: Option<&CliUsageSnapshot>,
) -> Option<&'static str> {
    observe_turn_compaction_signals_with_flag(
        is_class_b_work_items_disabled(),
        db,
        session_id,
        prev_last_context_tokens,
        usage,
    )
}

fn observe_non_success_turn_compaction_with_flag(
    class_b_disabled: bool,
    db: &DeskDb,
    session_id: &str,
    usage: Option<&CliUsageSnapshot>,
) -> bool {
    if class_b_disabled {
        return false;
    }
    if usage.is_some_and(CliUsageSnapshot::compact_boundary_seen) {
        mark_session_compacted_with_flag(false, db, session_id, "compact_boundary");
        return true;
    }
    false
}

/// Persists a pending compaction marker when a failed or interrupted turn still observed `compact_boundary`.
pub fn observe_non_success_turn_compaction(
    db: &DeskDb,
    session_id: &str,
    usage: Option<&CliUsageSnapshot>,
) -> bool {
    observe_non_success_turn_compaction_with_flag(
        is_class_b_work_items_disabled(),
        db,
        session_id,
        usage,
    )
}

/// Single Class B entry point invoked by `session_runner` to build the live `[Open Work Items]` prompt prefix and deferred receipt.
pub async fn build_open_work_items_block(
    db: &Arc<DeskDb>,
    session: &SessionRecord,
    is_compacted_turn: bool,
    is_reseed_turn: bool,
) -> (Option<String>, Option<PendingWorkItemsDelivery>) {
    if is_class_b_work_items_disabled() {
        return (None, None);
    }
    let sid = session.id.clone();
    let Ok((open_items, auto_compaction_detected)) = run_db(db, move |d| {
        let items = d.list_open_session_work_items(&sid)?;
        let pending = has_session_compaction_pending(d, &sid);
        Ok((items, pending))
    })
    .await
    else {
        return (None, None);
    };

    let Some(block) = render_open_work_items_block(&open_items) else {
        return (
            None,
            Some(PendingWorkItemsDelivery {
                session_id: session.id.clone(),
                block_sha256: None,
            }),
        );
    };

    let block_sha256 = sha256_hex(block.as_bytes());
    let digest_changed_or_unseen = delivery_cache().lock().ok().is_none_or(|guard| {
        guard.is_digest_changed_or_unseen(
            &session.id,
            session.resume_token.as_deref(),
            &block_sha256,
        )
    });
    let ctx = WorkItemReinjectionContext {
        is_compacted_turn,
        is_reseed_turn,
        auto_compaction_detected,
        digest_changed_or_unseen,
    };
    let delivery = PendingWorkItemsDelivery {
        session_id: session.id.clone(),
        block_sha256: Some(block_sha256),
    };
    if !should_reinject_open_work_items(open_items.len(), ctx) {
        return (None, Some(delivery));
    }
    (Some(block), Some(delivery))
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

fn require_json_object(body: &Value) -> Result<(), DbError> {
    if body.is_object() {
        Ok(())
    } else {
        Err(DbError::InvalidInput {
            code: "invalid_work_item_payload",
            message: "Work item payload must be a JSON object".to_string(),
        })
    }
}

fn parse_optional_string_field(
    body: &Value,
    keys: &[&str],
    code: &'static str,
    field_label: &str,
) -> Result<Option<String>, DbError> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Ok(None),
                Value::String(s) => Ok(Some(s.clone())),
                _ => Err(DbError::InvalidInput {
                    code,
                    message: format!("{field_label} must be a string"),
                }),
            };
        }
    }
    Ok(None)
}

fn parse_nullable_string_field(
    body: &Value,
    keys: &[&str],
    code: &'static str,
    field_label: &str,
) -> Result<Option<Option<String>>, DbError> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Ok(Some(None)),
                Value::String(s) => Ok(Some(Some(s.clone()))),
                _ => Err(DbError::InvalidInput {
                    code,
                    message: format!("{field_label} must be a string or null"),
                }),
            };
        }
    }
    Ok(None)
}

/// Parses a JSON payload for REST or MCP work-item creation/upsert with strict type validation.
pub fn parse_upsert_work_item_input(body: &Value) -> Result<UpsertSessionWorkItemInput, DbError> {
    require_json_object(body)?;
    let title = parse_optional_string_field(body, &["title"], "invalid_work_item_title", "title")?
        .unwrap_or_default();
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
        id: parse_optional_string_field(
            body,
            &["id", "itemId", "item_id"],
            "invalid_work_item_id",
            "id",
        )?,
        project_id: parse_optional_string_field(
            body,
            &["projectId", "project_id"],
            "invalid_project_id",
            "projectId",
        )?,
        origin_turn_seq,
        title,
        verbatim_constraint: parse_optional_string_field(
            body,
            &["verbatimConstraint", "verbatim_constraint"],
            "invalid_work_item_constraint",
            "verbatimConstraint",
        )?,
        status: parse_optional_string_field(
            body,
            &["status"],
            "invalid_work_item_status",
            "status",
        )?,
        evidence_ref: parse_optional_string_field(
            body,
            &["evidenceRef", "evidence_ref"],
            "invalid_work_item_evidence",
            "evidenceRef",
        )?,
        actor: WorkItemActor::UserHost,
    })
}

/// Parses a JSON payload for REST or MCP work-item status transition with strict type validation.
pub fn parse_transition_work_item_input(
    body: &Value,
) -> Result<TransitionSessionWorkItemInput, DbError> {
    require_json_object(body)?;
    Ok(TransitionSessionWorkItemInput {
        status: parse_optional_string_field(
            body,
            &["status"],
            "invalid_work_item_status",
            "status",
        )?,
        evidence_ref: parse_nullable_string_field(
            body,
            &["evidenceRef", "evidence_ref"],
            "invalid_work_item_evidence",
            "evidenceRef",
        )?,
        title: parse_optional_string_field(body, &["title"], "invalid_work_item_title", "title")?,
        verbatim_constraint: parse_nullable_string_field(
            body,
            &["verbatimConstraint", "verbatim_constraint"],
            "invalid_work_item_constraint",
            "verbatimConstraint",
        )?,
        actor: WorkItemActor::UserHost,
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
            "description": "Create or update a persistent session work item (open, in_progress, or blocked)",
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
                        "enum": ["open", "in_progress", "blocked"]
                    }
                },
                "required": ["sessionId", "title"]
            }
        }),
        json!({
            "name": MCP_TOOL_WORK_ITEMS_TRANSITION,
            "description": "Transition a session work item among open, in_progress, and blocked (completion confirmation is user/host-only)",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "itemId": { "type": "string" },
                    "status": {
                        "type": "string",
                        "enum": ["open", "in_progress", "blocked"]
                    },
                    "title": { "type": "string" }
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

fn authorize_mcp_session_scope(caller: &McpCaller, requested_session_id: &str) -> Result<(), DbError> {
    match caller {
        McpCaller::HostInstallToken => Ok(()),
        McpCaller::ScopedToken { role, session_id } => {
            if role.eq_ignore_ascii_case("admin") || role.eq_ignore_ascii_case("host") {
                return Ok(());
            }
            let bound = session_id.trim();
            if bound.is_empty() || bound != requested_session_id {
                return Err(DbError::Forbidden {
                    code: ERR_MCP_SESSION_SCOPE_MISMATCH,
                    message: "MCP token is not authorized to access another session's work items"
                        .to_string(),
                });
            }
            Ok(())
        }
    }
}

/// Executes a `desk.session.work_items.*` MCP tool call with session scope and agent authority checks.
pub async fn execute_mcp_work_items_tool(
    tool: &str,
    args: &Value,
    caller: &McpCaller,
    db: &Arc<DeskDb>,
) -> Option<Result<(Value, bool), DbError>> {
    match tool {
        MCP_TOOL_WORK_ITEMS_LIST => {
            let sid = match require_mcp_string(args, "sessionId", "missing_session_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            if let Err(err) = authorize_mcp_session_scope(caller, &sid) {
                return Some(Err(err));
            }
            let sid_q = sid.clone();
            let res = run_db(db, move |d| d.list_session_work_items(&sid_q)).await;
            Some(res.map(|items| (json!({ "sessionId": sid, "workItems": items }), false)))
        }
        MCP_TOOL_WORK_ITEMS_UPSERT => {
            let sid = match require_mcp_string(args, "sessionId", "missing_session_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            if let Err(err) = authorize_mcp_session_scope(caller, &sid) {
                return Some(Err(err));
            }
            let mut input = match parse_upsert_work_item_input(args) {
                Ok(inp) => inp,
                Err(err) => return Some(Err(err)),
            };
            input.actor = WorkItemActor::AgentMcp;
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
            if let Err(err) = authorize_mcp_session_scope(caller, &sid) {
                return Some(Err(err));
            }
            let item_id = match require_mcp_string(args, "itemId", "missing_item_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            let mut input = match parse_transition_work_item_input(args) {
                Ok(inp) => inp,
                Err(err) => return Some(Err(err)),
            };
            input.actor = WorkItemActor::AgentMcp;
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
    use std::path::PathBuf;

    use af_desk_db::{DbError, DeskDb, SessionWorkItemRecord};
    use serde_json::json;

    use super::{
        OPEN_WORK_ITEMS_HEADER, OPEN_WORK_ITEMS_MAX_BYTES, WorkItemReinjectionContext,
        WorkItemsDeliveryCache, detect_context_token_drop, is_class_b_work_items_disabled_value,
        mark_session_compacted_with_flag, observe_non_success_turn_compaction_with_flag,
        observe_turn_compaction_signals_with_flag, parse_transition_work_item_input,
        parse_upsert_work_item_input, render_open_work_items_block,
        should_reinject_open_work_items_with_flag,
    };
    use crate::session_runner::CliUsageSnapshot;

    fn sample_item(
        id: &str,
        seq: i64,
        status: &str,
        title: &str,
        constraint: Option<&str>,
    ) -> SessionWorkItemRecord {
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

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
    }

    #[test]
    fn class_b_disable_flag_matches_exact_one_only() {
        assert!(is_class_b_work_items_disabled_value(Some("1")));
        assert!(is_class_b_work_items_disabled_value(Some(" 1 ")));
        for other in [Some("true"), Some("yes"), Some("on"), Some("0"), Some(""), None] {
            assert!(!is_class_b_work_items_disabled_value(other));
        }
    }

    #[test]
    fn render_open_work_items_block_normalizes_newlines_and_reserves_omitted_footer() {
        let multiline = vec![sample_item(
            "wi-nl",
            1,
            "open",
            "Line 1\r\nLine 2\n\nLine 3",
            Some("Keep\n\nsingle line\r\nconstraint"),
        )];
        let rendered = render_open_work_items_block(&multiline).expect("multiline block");
        assert!(!rendered.contains("\n\n"));
        assert!(!rendered.contains('\r'));
        assert_eq!(rendered.lines().count(), 2);
        assert!(rendered.contains("Line 1 Line 2 Line 3"));
        assert!(rendered.contains("Keep single line constraint"));

        let near_cap_items = vec![
            sample_item(
                "wi-tight-1",
                1,
                "open",
                &"A".repeat(1_470),
                None,
            ),
            sample_item("wi-tight-2", 2, "open", "Second item omitted", None),
        ];
        let tight_block = render_open_work_items_block(&near_cap_items).expect("tight block");
        assert!(tight_block.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        assert!(
            tight_block.contains("... (+1 more open work items)"),
            "omitted footer must never be silently dropped: {tight_block}"
        );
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
        assert!(bounded.contains("more open work items)"));
    }

    #[test]
    fn class_b_toggle_and_digest_gate_prevent_redundant_resumed_reinjection() {
        let unchanged = WorkItemReinjectionContext::default();
        assert!(!should_reinject_open_work_items_with_flag(false, 5, unchanged));

        let changed = WorkItemReinjectionContext {
            digest_changed_or_unseen: true,
            ..Default::default()
        };
        assert!(should_reinject_open_work_items_with_flag(false, 2, changed));
        assert!(!should_reinject_open_work_items_with_flag(true, 2, changed));
        assert!(!should_reinject_open_work_items_with_flag(false, 0, changed));

        let mut cache = WorkItemsDeliveryCache::default();
        assert!(cache.is_digest_changed_or_unseen("s1", None, "sha-a"));
        cache.record_delivered("s1", None, Some("sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", None, "sha-a"));
        cache.record_delivered("s1", Some("   "), Some("sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("   "), "sha-a"));
        cache.record_delivered("s1", Some("res-1"), Some("sha-a"));
        assert!(!cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-b"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-2"), "sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", None, "sha-a"));
        cache.record_delivered("s1", None, Some("sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-a"));
        cache.record_delivered("s1", Some("res-1"), Some("sha-a"));
        cache.invalidate("s1");
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-a"));
    }

    #[test]
    fn cold_turns_without_resume_token_never_suppress_open_work_items() {
        let mut cache = WorkItemsDeliveryCache::default();
        for token in [None, Some(""), Some("   ")] {
            let turn1_unseen = cache.is_digest_changed_or_unseen("s-cold", token, "sha-same");
            assert!(turn1_unseen);
            assert!(should_reinject_open_work_items_with_flag(
                false,
                2,
                WorkItemReinjectionContext {
                    digest_changed_or_unseen: turn1_unseen,
                    ..Default::default()
                },
            ));
            cache.record_delivered("s-cold", token, Some("sha-same"));

            let turn2_unseen = cache.is_digest_changed_or_unseen("s-cold", token, "sha-same");
            assert!(turn2_unseen);
            assert!(should_reinject_open_work_items_with_flag(
                false,
                2,
                WorkItemReinjectionContext {
                    digest_changed_or_unseen: turn2_unseen,
                    ..Default::default()
                },
            ));
        }

        cache.record_delivered("s-cold", Some("res-live"), Some("sha-same"));
        assert!(!cache.is_digest_changed_or_unseen("s-cold", Some("res-live"), "sha-same"));
        cache.record_delivered("s-cold", None, Some("sha-same"));
        assert!(cache.is_digest_changed_or_unseen("s-cold", Some("res-live"), "sha-same"));
    }

    #[test]
    fn mcp_work_item_tool_descriptors_restrict_status_to_non_terminal_values() {
        let descriptors = super::mcp_work_item_tool_descriptors();
        let expected = json!(["open", "in_progress", "blocked"]);
        for name in [
            super::MCP_TOOL_WORK_ITEMS_UPSERT,
            super::MCP_TOOL_WORK_ITEMS_TRANSITION,
        ] {
            let desc = descriptors
                .iter()
                .find(|d| d["name"] == name)
                .unwrap_or_else(|| panic!("missing descriptor for {name}"));
            assert_eq!(desc["inputSchema"]["properties"]["status"]["enum"], expected);
        }
    }

    #[test]
    fn class_b_disabled_performs_zero_desk_flags_io() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let count_flags = || -> i64 {
            db.with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM desk_flags WHERE key LIKE 'work_items_compact_pending:%'",
                    [],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("count flags")
        };

        let mut usage = CliUsageSnapshot::default();
        usage.cache_metrics_mut().compact_boundary_seen = true;
        usage.cache_metrics_mut().last_context_tokens = Some(20_000);

        mark_session_compacted_with_flag(true, &db, "sess-off", "manual_compact");
        assert_eq!(count_flags(), 0);
        assert_eq!(
            observe_turn_compaction_signals_with_flag(
                true,
                &db,
                "sess-off",
                Some(120_000),
                Some(&usage),
            ),
            None
        );
        assert_eq!(count_flags(), 0);
        assert!(!observe_non_success_turn_compaction_with_flag(
            true,
            &db,
            "sess-off",
            Some(&usage),
        ));
        assert_eq!(count_flags(), 0);

        mark_session_compacted_with_flag(false, &db, "sess-on", "manual_compact");
        assert_eq!(count_flags(), 1);
    }

    #[test]
    fn strict_json_parsing_rejects_non_string_fields_fail_fast() {
        for bad_upsert in [
            json!({ "title": true }),
            json!({ "title": "Valid", "status": 123 }),
            json!({ "title": "Valid", "id": 42 }),
            json!({ "title": "Valid", "verbatimConstraint": ["bad"] }),
            json!({ "title": "Valid", "evidenceRef": { "nested": true } }),
        ] {
            let err = parse_upsert_work_item_input(&bad_upsert)
                .expect_err("non-string field must fail fast");
            assert!(matches!(err, DbError::InvalidInput { .. }));
        }

        for bad_transition in [
            json!({ "status": 123 }),
            json!({ "title": false }),
            json!({ "evidenceRef": 99 }),
            json!({ "verbatimConstraint": 12 }),
        ] {
            let err = parse_transition_work_item_input(&bad_transition)
                .expect_err("non-string transition field must fail fast");
            assert!(matches!(err, DbError::InvalidInput { .. }));
        }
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
