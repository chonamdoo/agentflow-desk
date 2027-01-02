pub mod conflicts;
pub mod mid_turn;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::limit_resume::{
    LimitFailure, LimitFailureAction, LimitFailurePlan, LimitResumeReason, LimitResumeTakeGuard,
    USAGE_LIMIT_CODE, clear_limit_resume_on_conn, close_limit_resume_on_conn,
    record_limit_failure_action_on_conn, take_limit_resume_on_conn,
};
use crate::migrate::{DbError, DeskDb};
use crate::models::{
    InboxItemRecord, QueuedMessageRecord, SessionRecord, SessionWireRole,
    TURN_STOP_REASON_POLICY_STOP, TURN_STOP_REASON_SERVER_RESTART,
    TURN_STOP_REASON_SYSTEM_INTERRUPTED, TURN_STOP_REASON_USER_STOP,
    serialize_session_record_value,
};
use crate::read::{
    extract_item_search_text, extract_item_search_text_from_raw, get_inbox_item_on_conn,
    get_session_on_conn,
};
use crate::restart_continue::RestartContinueReason;
use crate::role_sessions::open_role_session_ids_newest_first;
use crate::settings::{is_known_provider_id, is_registered_provider_id, normalize_provider_id};
use crate::team_budget::{
    TEAM_BUDGET_SPENT, TeamSlot, is_idle_and_spent_on_conn, is_running_on_conn,
    is_running_turn_on_conn, is_stopping_at_limit_on_conn, is_team_spent_on_conn,
    previous_turn_was_cut_by_restart_on_conn, refuse_spent_team_on_conn,
    renew_team_for_started_turn_on_conn, renew_team_to_continue_on_conn, require_team_slot_on_conn,
    team_slot_on_conn,
};
use crate::tool_call_items::cancel_open_tool_calls_on_conn;
use crate::worktree_claims::{
    CreatedWorktree, SessionWorktreeBinding, ensure_paths_not_retiring,
    ensure_session_worktree_available_on_conn, record_worktree_identity_on_conn,
    worktree_was_replaced_on_conn,
};
use crate::write::{append_event_on_conn, new_uuid, now_iso, sha256_lower_hex, with_write_tx};
use crate::write_usage::UsageInitiatorKind;

const MAX_RECORDED_PROVIDER_TURN_IDS: usize = 256;
pub const PM_DELEGATION_ISOLATED_FLAG_PREFIX: &str = "pm_delegation_isolated_v1:";
const PM_DELEGATION_RESEED_PENDING: &str = "reseed_pending";
const PM_DELEGATION_RESEED_OFFERED: &str = "reseed_offered";

pub(crate) fn pm_delegation_isolation_flag_key(session_id: &str) -> String {
    format!("{PM_DELEGATION_ISOLATED_FLAG_PREFIX}{session_id}")
}

fn clear_resume_bindings_on_tx(tx: &Connection, sid: &str) -> Result<(), DbError> {
    tx.execute(
        "DELETE FROM desk_flags WHERE key IN (?1, ?2, ?3) OR (key = ?4 AND value NOT IN (?5, ?6))",
        params![
            format!("session_resume_anchor:{sid}"),
            format!("session_resume_account:{sid}"),
            format!("agy_session_identity:{sid}"),
            pm_delegation_isolation_flag_key(sid),
            PM_DELEGATION_RESEED_PENDING,
            PM_DELEGATION_RESEED_OFFERED
        ],
    )?;
    Ok(())
}

fn pm_delegation_isolation_token_digest(token: &str) -> String {
    sha256_lower_hex(token.trim().as_bytes())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCompactionCounts {
    #[serde(default)]
    pub auto_compact_count: u64,
    #[serde(default)]
    pub manual_compact_count: u64,
    #[serde(default)]
    pub desk_compact_count: u64,
    #[serde(default)]
    pub provider_compact_count: u64,
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub idle_compact_count: u64,
    #[serde(default)]
    pub has_unrecorded_history: bool,
    #[serde(default)]
    pub last_through_seq: Option<i64>,
    #[serde(default)]
    pub recorded_provider_turn_ids: Vec<String>,
    #[serde(default)]
    pub last_reason: Option<String>,
    #[serde(default)]
    pub last_threshold_owner: Option<String>,
    #[serde(default)]
    pub last_threshold_tokens: Option<i64>,
    #[serde(default)]
    pub last_context_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_handoff_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_compact_focus: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub manual_compact_focus_gen: u64,
}

pub const COMPACT_FOCUS_MAX_BYTES: usize = 512;

pub fn extract_compact_slash_args(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix('/')?;
    let token_end = rest
        .find(|ch: char| ch.is_whitespace())
        .unwrap_or(rest.len());
    if !rest[..token_end].eq_ignore_ascii_case("compact") {
        return None;
    }
    Some(rest[token_end..].trim())
}

pub fn sanitize_compact_focus(raw: &str) -> Result<Option<String>, DbError> {
    let mut collapsed = String::with_capacity(raw.len().min(COMPACT_FOCUS_MAX_BYTES + 1));
    let mut pending_space = false;
    for ch in raw.chars() {
        if matches!(ch, '\u{2028}' | '\u{2029}') {
            pending_space = !collapsed.is_empty();
            continue;
        }
        if (ch.is_control() && !ch.is_whitespace()) || af_redact::is_bidi_or_invisible_control(ch) {
            continue;
        }
        if ch.is_whitespace() || ch.is_control() {
            pending_space = !collapsed.is_empty();
            continue;
        }
        if pending_space {
            if collapsed.len() + 1 > COMPACT_FOCUS_MAX_BYTES {
                return Err(DbError::InvalidInput {
                    code: "invalid_compact_focus",
                    message: format!("compact focus exceeds {COMPACT_FOCUS_MAX_BYTES} bytes"),
                });
            }
            collapsed.push(' ');
            pending_space = false;
        }
        let needed = ch.len_utf8();
        if collapsed.len() + needed > COMPACT_FOCUS_MAX_BYTES {
            return Err(DbError::InvalidInput {
                code: "invalid_compact_focus",
                message: format!("compact focus exceeds {COMPACT_FOCUS_MAX_BYTES} bytes"),
            });
        }
        collapsed.push(ch);
    }
    if collapsed.is_empty() {
        return Ok(None);
    }
    let redacted = af_redact::RedactedText::redact(&collapsed).into_inner();
    if redacted.len() > COMPACT_FOCUS_MAX_BYTES {
        return Err(DbError::InvalidInput {
            code: "invalid_compact_focus",
            message: format!("compact focus exceeds {COMPACT_FOCUS_MAX_BYTES} bytes"),
        });
    }
    Ok(Some(redacted))
}

pub fn extract_compact_focus(body: &Value) -> Result<Option<String>, DbError> {
    if let Some(raw_focus) = body.get("focus") {
        return match raw_focus {
            Value::String(s) => sanitize_compact_focus(s),
            _ => Err(DbError::InvalidInput {
                code: "invalid_compact_focus",
                message: "compact focus must be a string".to_string(),
            }),
        };
    }
    let text_field = body
        .get("text")
        .or_else(|| body.get("input").and_then(|v| v.get("text")));
    match text_field {
        Some(Value::String(s)) => match extract_compact_slash_args(s) {
            Some(args) => sanitize_compact_focus(args),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

const fn is_zero_count(count: &u64) -> bool {
    *count == 0
}

pub(crate) fn bot_conv_compact_counts_key(bot_id: &str, conversation_id: &str) -> String {
    format!(
        "bot_conv_compact_counts:{}:{}",
        bot_id.trim(),
        conversation_id.trim()
    )
}

pub(crate) fn bot_routine_compact_counts_key(bot_id: &str, conversation_id: &str) -> String {
    format!(
        "bot_routine_compact_counts:{}:{}",
        bot_id.trim(),
        conversation_id.trim()
    )
}

pub use af_desk_db_core::{
    BOT_TURN_LOGIN_PREFIX, normalize_started_by_value, table_exists_on_conn,
};

pub(crate) fn canonical_bot_id_on_conn(conn: &Connection, bot_id: &str) -> Result<String, DbError> {
    let trimmed = bot_id.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if !table_exists_on_conn(conn, "bots")? {
        return Ok(trimmed.to_string());
    }
    let found: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 ORDER BY bot_id = ?1 DESC LIMIT 1",
            [trimmed],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or_else(|| trimmed.to_string()))
}

pub(crate) fn read_compaction_counts_by_key_on_conn(
    conn: &Connection,
    key: &str,
) -> Result<SessionCompactionCounts, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| serde_json::from_str::<SessionCompactionCounts>(&s).ok())
        .unwrap_or_default())
}

pub(crate) fn write_compaction_counts_by_key_on_conn(
    tx: &Connection,
    key: &str,
    counts: &SessionCompactionCounts,
    now_ms: i64,
) -> Result<(), DbError> {
    let encoded = serde_json::to_string(counts)?;
    tx.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, encoded, now_ms],
    )?;
    Ok(())
}

pub(crate) fn read_session_compaction_counts_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<SessionCompactionCounts, DbError> {
    let key = format!("session_compact_counts:{}", session_id.trim());
    read_compaction_counts_by_key_on_conn(conn, &key)
}

fn is_manual_compact_noop_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    let row: Option<(Option<String>, String, Option<String>)> = conn
        .query_row(
            "SELECT resume_token, status, archived_at FROM sessions WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((resume_token, status, archived_at)) = row else {
        return Ok(false);
    };
    if is_session_archived_state(archived_at.as_deref(), &status) {
        return Ok(false);
    }
    if resume_token
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return Ok(false);
    }
    Ok(read_session_compaction_counts_on_conn(conn, session_id)?.manual_handoff_pending)
}

fn record_session_compaction_event_on_tx(
    tx: &Connection,
    session_id: &str,
    is_manual: bool,
    reason: &str,
    threshold_owner: &str,
    threshold_tokens: Option<i64>,
    context_tokens: Option<i64>,
) -> Result<SessionCompactionCounts, DbError> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let key = format!("session_compact_counts:{session_id}");
    let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
    if is_manual {
        counts.manual_compact_count = counts.manual_compact_count.saturating_add(1);
        counts.manual_handoff_pending = true;
    } else {
        counts.auto_compact_count = counts.auto_compact_count.saturating_add(1);
        let is_desk_reseed = reason.eq_ignore_ascii_case("threshold_exceeded")
            || reason.eq_ignore_ascii_case("desk_bot_window")
            || reason.eq_ignore_ascii_case("desk_bot_threshold")
            || reason.to_ascii_lowercase().starts_with("desk_");
        let is_provider_signal = matches!(
            reason.to_ascii_lowercase().as_str(),
            "compact_boundary" | "context_token_drop" | "intra_turn_context_drop"
        );
        if reason == crate::idle_compaction::IDLE_COMPACTION_REASON {
            counts.idle_compact_count = counts.idle_compact_count.saturating_add(1);
        }
        if is_desk_reseed {
            counts.desk_compact_count = counts.desk_compact_count.saturating_add(1);
        } else if is_provider_signal || threshold_owner.eq_ignore_ascii_case("provider") {
            counts.provider_compact_count = counts.provider_compact_count.saturating_add(1);
        } else {
            counts.desk_compact_count = counts.desk_compact_count.saturating_add(1);
        }
    }
    counts.last_reason = (!reason.is_empty()).then_some(reason.to_string());
    counts.last_threshold_owner =
        (!threshold_owner.is_empty()).then_some(threshold_owner.to_string());
    counts.last_threshold_tokens = threshold_tokens;
    counts.last_context_tokens = context_tokens;
    write_compaction_counts_by_key_on_conn(tx, &key, &counts, now_ms)?;
    Ok(counts)
}

fn clear_session_manual_compact_handoff_pending_on_tx(
    tx: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    let key = format!("session_compact_counts:{}", session_id.trim());
    let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
    if !counts.manual_handoff_pending && counts.manual_compact_focus.is_none() {
        return Ok(false);
    }
    counts.manual_handoff_pending = false;
    counts.manual_compact_focus = None;
    let encoded = serde_json::to_string(&counts)?;
    tx.execute(
        "UPDATE desk_flags SET value = ?2 WHERE key = ?1",
        params![key, encoded],
    )?;
    Ok(true)
}

fn push_recorded_provider_turn_id(counts: &mut SessionCompactionCounts, turn_id: &str) -> bool {
    let trimmed = turn_id.trim();
    if trimmed.is_empty() {
        return true;
    }
    if counts
        .recorded_provider_turn_ids
        .iter()
        .any(|existing| existing == trimmed)
    {
        return false;
    }
    counts.recorded_provider_turn_ids.push(trimmed.to_string());
    if counts.recorded_provider_turn_ids.len() > MAX_RECORDED_PROVIDER_TURN_IDS {
        let excess = counts.recorded_provider_turn_ids.len() - MAX_RECORDED_PROVIDER_TURN_IDS;
        counts.recorded_provider_turn_ids.drain(0..excess);
    }
    true
}

pub use af_desk_db_sessions::session_read::{EverydayLens, SessionModeKind};

fn raw_session_mode_value<'a>(
    input: &'a Value,
    raw_start_meta: Option<&'a Value>,
) -> Option<&'a Value> {
    input
        .get("sessionMode")
        .or_else(|| input.get("session_mode"))
        .or_else(|| {
            raw_start_meta.and_then(|m| {
                m.get("sessionMode")
                    .or_else(|| m.get("session_mode"))
                    .or_else(|| {
                        m.get("meta").and_then(|inner| {
                            inner
                                .get("sessionMode")
                                .or_else(|| inner.get("session_mode"))
                        })
                    })
            })
        })
}

fn validate_started_by_input(raw: &Value) -> Result<(), DbError> {
    match raw {
        Value::Null | Value::String(_) => Ok(()),
        Value::Object(obj) => {
            for key in ["kind", "type"] {
                if let Some(val) = obj.get(key)
                    && !val.is_null()
                    && !val.is_string()
                {
                    return Err(DbError::InvalidInput {
                        code: "invalid_started_by",
                        message: format!("startedBy.{key} must be a string or null"),
                    });
                }
            }
            Ok(())
        }
        _ => Err(DbError::InvalidInput {
            code: "invalid_started_by",
            message: "startedBy must be an object, string, or null".to_string(),
        }),
    }
}

fn raw_everyday_lens_value<'a>(
    input: &'a Value,
    raw_start_meta: Option<&'a Value>,
) -> Option<&'a Value> {
    input.get("lens").or_else(|| {
        raw_start_meta.and_then(|m| {
            m.get("lens")
                .or_else(|| m.get("meta").and_then(|inner| inner.get("lens")))
        })
    })
}

fn parse_create_session_mode(
    input: &Value,
    raw_start_meta: Option<&Value>,
) -> Result<Option<SessionModeKind>, DbError> {
    match raw_session_mode_value(input, raw_start_meta) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            SessionModeKind::from_wire_str(raw)
                .map(Some)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_session_mode",
                    message: format!("Unknown sessionMode: {}", raw.trim()),
                })
        }
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_session_mode",
            message: "Field 'sessionMode' must be a string".to_string(),
        }),
    }
}

fn parse_create_everyday_lens(
    input: &Value,
    raw_start_meta: Option<&Value>,
) -> Result<Option<EverydayLens>, DbError> {
    match raw_everyday_lens_value(input, raw_start_meta) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            EverydayLens::from_wire_str(raw)
                .map(Some)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_lens",
                    message: format!("Unknown everyday lens: {}", raw.trim()),
                })
        }
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_lens",
            message: "Field 'lens' must be a string or null".to_string(),
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenBusyMode {
    Queue,
    Reject,
    Steer,
    Interrupt,
}

impl WhenBusyMode {
    pub const ALL: [Self; 4] = [Self::Queue, Self::Reject, Self::Steer, Self::Interrupt];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw {
            "queue" => Some(Self::Queue),
            "reject" => Some(Self::Reject),
            "steer" => Some(Self::Steer),
            "interrupt" => Some(Self::Interrupt),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Reject => "reject",
            Self::Steer => "steer",
            Self::Interrupt => "interrupt",
        }
    }
}

pub fn upsert_item_search_text_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
    text: &str,
) -> Result<(), DbError> {
    let has_bigram = af_desk_db_core::has_bigram_index_on_conn(conn)?;
    let item_rowid: Option<i64> = conn
        .query_row(
            "SELECT rowid FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session_id, item_id],
            |r| r.get(0),
        )
        .optional()?;
    if text.is_empty() {
        conn.execute(
            "DELETE FROM item_search WHERE session_id = ?1 AND item_id = ?2",
            params![session_id, item_id],
        )?;
        if has_bigram && let Some(rowid) = item_rowid {
            af_desk_db_core::delete_bigram_row_on_conn(conn, rowid)?;
        }
        return Ok(());
    }
    let existing: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, text FROM item_search WHERE session_id = ?1 AND item_id = ?2 LIMIT 1",
            params![session_id, item_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, old_text)) = existing {
        if old_text == text {
            return Ok(());
        }
        conn.execute(
            "UPDATE item_search SET text = ?2 WHERE id = ?1 AND text IS NOT ?2",
            params![id, text],
        )?;
        if has_bigram && let Some(rowid) = item_rowid {
            let old_folded = af_desk_db_core::validation::fold_text_for_search(&old_text);
            let new_folded = af_desk_db_core::validation::fold_text_for_search(text);
            if old_folded != new_folded {
                af_desk_db_core::replace_bigram_row_on_conn(conn, rowid, &new_folded, true)?;
            }
        }
        return Ok(());
    }
    let Some(rowid) = item_rowid else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO item_search (id, session_id, item_id, text) \
         SELECT CASE WHEN EXISTS (SELECT 1 FROM item_search WHERE id = ?1) \
                     THEN (SELECT COALESCE(MAX(id), 0) + 1 FROM item_search) \
                     ELSE ?1 END, \
                ?2, ?3, ?4",
        params![rowid, session_id, item_id, text],
    )?;
    if has_bigram {
        let new_folded = af_desk_db_core::validation::fold_text_for_search(text);
        af_desk_db_core::replace_bigram_row_on_conn(conn, rowid, &new_folded, true)?;
    }
    Ok(())
}

pub(crate) fn upsert_item_search_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
    kind: &str,
    item: &Value,
) -> Result<(), DbError> {
    let text = extract_item_search_text(kind, item);
    upsert_item_search_text_on_conn(conn, session_id, item_id, &text)
}

pub fn sync_item_search_by_id_on_conn(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
) -> Result<(), DbError> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT kind, data FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![session_id, item_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((kind, raw_data)) = row else {
        conn.execute(
            "DELETE FROM item_search WHERE session_id = ?1 AND item_id = ?2",
            params![session_id, item_id],
        )?;
        return Ok(());
    };
    let text = extract_item_search_text_from_raw(&kind, &raw_data);
    upsert_item_search_text_on_conn(conn, session_id, item_id, &text)
}

pub struct RegisterArtifactParams<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub name: &'a str,
    pub media_type: &'a str,
    pub rel_path: &'a str,
    pub size_bytes: i64,
    pub sha256: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub thread_id: Option<&'a str>,
    pub item_id: Option<&'a str>,
}

pub fn register_artifact_tx(
    tx: &Connection,
    input: &RegisterArtifactParams<'_>,
) -> Result<(), DbError> {
    register_artifact_on_conn(tx, input)
}

pub(crate) fn register_artifact_on_conn(
    conn: &Connection,
    input: &RegisterArtifactParams<'_>,
) -> Result<(), DbError> {
    let thread_id = input.thread_id.map(str::trim).filter(|s| !s.is_empty());
    let item_id = input.item_id.map(str::trim).filter(|s| !s.is_empty());
    conn.execute(
        "INSERT OR IGNORE INTO artifacts \
         (id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            input.id, input.kind, input.name, input.media_type, input.rel_path,
            input.size_bytes, input.sha256, input.project_id, input.session_id,
            thread_id, item_id, now_iso(),
        ],
    )?;
    Ok(())
}

fn stamp_genui_block_ids(mut entry: Value, item_id: &str) -> Value {
    let fence_index = entry.get("fenceIndex").and_then(Value::as_u64).unwrap_or(0);
    let block_id = format!("{item_id}:{fence_index}");
    if let Some(surface) = entry.get_mut("a2ui").and_then(Value::as_object_mut) {
        surface.insert("surfaceId".to_string(), Value::String(block_id.clone()));
    }
    entry["blockId"] = Value::String(block_id);
    entry
}

pub type QueuedSessionTurnWithAttachments = (String, String, String, Vec<Value>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactFocusDelivery {
    NotDelivered,
    Delivered(u64),
}

fn is_manual_compact_resume_blocked_on_conn(
    conn: &Connection,
    session_id: &str,
    delivery: CompactFocusDelivery,
) -> Result<bool, DbError> {
    let counts = read_session_compaction_counts_on_conn(conn, session_id)?;
    if !counts.manual_handoff_pending {
        return Ok(false);
    }
    Ok(match delivery {
        CompactFocusDelivery::NotDelivered => true,
        CompactFocusDelivery::Delivered(expected_gen) => {
            counts.manual_compact_focus_gen != expected_gen
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingTeamUsage {
    Exact { total_tokens: Option<i64> },
    Approximate { total_tokens: Option<i64> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnTeamResults {
    Collected,
    Missing(MissingTeamUsage),
}

fn with_thousands_separators(value: i64) -> String {
    let digits = value.max(0).to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn record_missing_team_results_on_tx(
    tx: &Connection,
    session_id: &str,
    thread_id: &str,
    turn_id: &str,
    usage: MissingTeamUsage,
) -> Result<(), DbError> {
    let (message, data) = match usage {
        MissingTeamUsage::Exact { total_tokens } => (
            "팀 결과가 빠졌을 수 있어요".to_string(),
            json!({ "usageComplete": true, "totalTokens": total_tokens }),
        ),
        MissingTeamUsage::Approximate { total_tokens } => (
            total_tokens.map_or_else(
                || "팀 결과가 빠졌을 수 있어요".to_string(),
                |tokens| {
                    format!(
                        "팀 결과가 빠졌을 수 있어요. 사용량은 약 {}토큰이에요.",
                        with_thousands_separators(tokens)
                    )
                },
            ),
            json!({ "usageComplete": false, "totalTokens": total_tokens }),
        ),
    };
    crate::turn_results::record_turn_notice_on_tx(
        tx,
        &crate::turn_results::TurnNoticeInput {
            session_id,
            turn_id,
            thread_id: Some(thread_id),
            level: "warning",
            code: "team_result_missing",
            message: &message,
            data: Some(data),
        },
    )?;
    crate::pm_swarm::work::withdraw_requests_of_turn_on_conn(
        tx,
        session_id,
        turn_id,
        crate::read::get_inbox_item_on_conn,
    )
}

pub struct ResumeIdentity {
    pub subject: String,
    pub organization: Option<String>,
    pub source: &'static str,
}

pub enum ResumeUpdate {
    Clear,
    Bind {
        token: String,
        account_id: Option<String>,
        identity: Option<ResumeIdentity>,
        seen_turn_ids: Vec<String>,
        floor_position: i64,
    },
}

pub struct FailedTurnResume {
    pub update: ResumeUpdate,
    pub expected_provider: String,
    pub expected_account_id: Option<String>,
    pub focus: CompactFocusDelivery,
    pub pm_isolated: Option<bool>,
}

fn apply_resume_update_on_tx(
    tx: &Connection,
    sid: &str,
    update: &ResumeUpdate,
) -> Result<(), DbError> {
    match update {
        ResumeUpdate::Clear => {
            tx.execute(
                "UPDATE sessions SET resume_token = NULL WHERE id = ?1",
                [sid],
            )?;
            clear_resume_bindings_on_tx(tx, sid)
        }
        ResumeUpdate::Bind {
            token,
            account_id,
            identity,
            seen_turn_ids,
            floor_position,
        } => {
            let token = token.trim();
            if token.is_empty()
                || get_session_on_conn(tx, sid)?.resume_token.as_deref() != Some(token)
            {
                return Ok(());
            }
            DeskDb::set_session_resume_anchor_on_tx(
                tx,
                sid,
                token,
                seen_turn_ids,
                *floor_position,
            )?;
            DeskDb::set_session_resume_account_id_on_tx(tx, sid, token, account_id.as_deref())?;
            if let Some(id) = identity {
                DeskDb::set_agy_session_identity_on_tx(
                    tx,
                    sid,
                    token,
                    &id.subject,
                    id.organization.as_deref(),
                    id.source,
                )?;
            }
            Ok(())
        }
    }
}

pub struct CompleteSessionTurnParams<'a> {
    pub session_id: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub assistant_text: &'a str,
    pub resume_token: Option<&'a str>,
    pub file_evidence: Option<Value>,
    pub genui_blocks: Vec<Value>,
    pub expected_provider: Option<&'a str>,
    pub expected_account_id: Option<Option<&'a str>>,
}

const UNFINISHED_ANSWER_ITEM_PREFIX: &str = "unfinished-answer:";

pub fn is_unfinished_answer(item: &Value) -> bool {
    item["id"]
        .as_str()
        .is_some_and(|id| id.starts_with(UNFINISHED_ANSWER_ITEM_PREFIX))
}

fn reserve_position_for_turn_on_tx(
    tx: &Connection,
    session_id: &str,
    turn_id: &str,
    exclude_item_id: Option<&str>,
    fallback_created_at: &str,
) -> Result<(i64, String), DbError> {
    let same_turn_max: Option<i64> = tx.query_row(
        "SELECT MAX(position) FROM items \
         WHERE session_id = ?1 AND turn_id = ?2 \
         AND id NOT LIKE 'unfinished-answer:%' \
         AND id NOT LIKE 'interrupted-files:%'",
        params![session_id, turn_id],
        |r| r.get(0),
    )?;
    let exclude_current_pos: Option<i64> = match exclude_item_id {
        Some(excluded) => tx
            .query_row(
                "SELECT position FROM items WHERE session_id = ?1 AND id = ?2",
                params![session_id, excluded],
                |r| r.get(0),
            )
            .optional()?,
        None => None,
    };
    let anchor_pos = same_turn_max.or(exclude_current_pos);
    let next_other: Option<(i64, String)> = if let Some(anchor) = anchor_pos {
        tx.query_row(
            "SELECT i.position, i.created_at FROM items i \
             LEFT JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id \
             WHERE i.session_id = ?1 AND i.turn_id <> ?2 AND i.position > ?3 \
             AND COALESCE(t.status, '') <> 'queued' \
             ORDER BY i.position ASC LIMIT 1",
            params![session_id, turn_id, anchor],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
    } else {
        None
    };
    if let Some((target_pos, next_created_at)) = next_other {
        let insert_pos = same_turn_max.map_or(target_pos, |max_pos| (max_pos + 1).min(target_pos));
        let needs_shift = exclude_current_pos != Some(insert_pos);
        if needs_shift {
            tx.execute(
                "UPDATE items SET position = position + 1 WHERE session_id = ?1 AND position >= ?2",
                params![session_id, insert_pos],
            )?;
        }
        let created_at = if fallback_created_at <= next_created_at.as_str() {
            fallback_created_at.to_string()
        } else {
            next_created_at
        };
        Ok((insert_pos, created_at))
    } else {
        let next_pos: i64 = tx.query_row(NEXT_ITEM_POSITION_SQL, [session_id], |r| r.get(0))?;
        Ok((next_pos, fallback_created_at.to_string()))
    }
}

pub struct FailSessionTurnParams<'a> {
    pub session_id: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub error_code: &'a str,
    pub error_message: &'a str,
    pub file_evidence: Option<Value>,
    pub limit: LimitFailure,
}

pub struct FailSessionTurnWithLimitPlanParams<'a> {
    pub session_id: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub error_code: &'a str,
    pub error_message: &'a str,
    pub file_evidence: Option<Value>,
    pub limit: LimitFailurePlan,
}

/// Returns `true` when a turn failure code indicates the provider thread may be mid-loop, poisoned, or unresumable and its `resume_token` must be rotated.
pub fn is_resume_poisoning_failure_code(error_code: Option<&str>) -> bool {
    matches!(
        error_code.map(str::trim),
        Some(
            "turn_timeout"
                | "cli_missing_result"
                | "cli_wait_failed"
                | "cli_startup_timeout"
                | "session_not_found"
                | "context_full"
                | "inline_media_budget_exceeded"
        )
    )
}

pub fn is_history_excluded_failure_code(error_code: Option<&str>) -> bool {
    is_resume_poisoning_failure_code(error_code)
        && error_code.map(str::trim) != Some("inline_media_budget_exceeded")
}

pub fn is_retryable_failure_code(error_code: &str) -> bool {
    !matches!(
        error_code.trim(),
        "auth_required"
            | "usage_limit_reached"
            | "billing_inactive"
            | "subscription_suspended"
            | "aborted"
            | "endpoint_host_not_allowed"
            | "unsupported_model"
            | "unsupported_provider"
            | "provider_disabled"
            | "model_not_allowed"
            | "install_origin_unknown"
            | "protected_path"
            | "account_unavailable"
            | "credential_forwarding_forbidden"
            | "completion_spoofing_forbidden"
            | "permission_escalation_denied"
            | "provider_contract_unsupported"
            | "inline_media_budget_exceeded"
    )
}

pub(crate) fn finalize_aborted_subagents_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    now: &str,
) -> Result<(), DbError> {
    af_desk_db_sessions::tool_call_items::finalize_aborted_subagents_on_conn(
        conn,
        session_id,
        now,
        crate::read::get_inbox_item_on_conn,
    )
}
pub use af_desk_db_sessions::worktree_claims::worktree_path_covers_cwd;
pub(crate) use af_desk_db_sessions::worktree_claims::{
    has_parent_dir_component, normalize_worktree_path_key, project_path_covers_cwd,
};

fn worktree_path_matches_with_symlink_aliases(
    candidate: &str,
    norm_target: &str,
    target_canon: Option<&std::path::Path>,
    target_basename: Option<&std::ffi::OsStr>,
) -> bool {
    let Some(kc) = normalize_worktree_path_key(candidate) else {
        return false;
    };
    if kc == norm_target {
        return true;
    }
    let Some(canon_target) = target_canon else {
        return false;
    };
    let candidate_path = std::path::Path::new(&kc);
    if target_basename.is_some()
        && candidate_path.file_name() != target_basename
        && !candidate_path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    {
        return false;
    }
    std::fs::canonicalize(candidate_path).is_ok_and(|cc| cc == canon_target)
}

impl DeskDb {
    pub fn project_id_covering_path(&self, candidate: &str) -> Result<Option<String>, DbError> {
        let folders = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, path FROM projects \
                 UNION SELECT project_id, worktree_path FROM sessions \
                 WHERE project_id IS NOT NULL AND worktree_path IS NOT NULL",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        Ok(folders
            .into_iter()
            .filter(|(_, folder)| project_path_covers_cwd(folder, candidate))
            .max_by_key(|(_, folder)| Path::new(folder).components().count())
            .map(|(project_id, _)| project_id))
    }
}

fn resolve_subdir_within_worktree(wt: &str, candidate_cwd: &str) -> Option<String> {
    let cwd_path = std::path::Path::new(candidate_cwd);
    if !cwd_path.is_absolute() || has_parent_dir_component(cwd_path) {
        return None;
    }
    let canon_wt = std::fs::canonicalize(wt).ok()?;
    let canon_cwd = std::fs::canonicalize(cwd_path).ok()?;
    if !canon_cwd.is_dir() || canon_cwd == canon_wt {
        return None;
    }
    let rel = canon_cwd.strip_prefix(&canon_wt).ok()?;
    let rel_count = rel
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count();
    if rel_count == 0 {
        return None;
    }
    let norm_comps: Vec<std::path::Component<'_>> = cwd_path
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    if norm_comps.len() <= rel_count {
        return None;
    }
    let split_idx = norm_comps.len() - rel_count;
    let mut cwd_root = std::path::PathBuf::new();
    for comp in &norm_comps[..split_idx] {
        cwd_root.push(comp.as_os_str());
    }
    if std::fs::canonicalize(&cwd_root).ok().as_ref() != Some(&canon_wt) {
        return None;
    }
    let mut cur = cwd_root;
    for comp in &norm_comps[split_idx..] {
        let std::path::Component::Normal(seg) = comp else {
            return None;
        };
        cur.push(seg);
        let meta = std::fs::symlink_metadata(&cur).ok()?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return None;
        }
    }
    Some(
        std::path::Path::new(wt)
            .join(rel)
            .to_string_lossy()
            .to_string(),
    )
}

/// Returns `true` when a stored session `cwd` is blank or the relative `"."` placeholder that should defer to the session's project path.
pub fn is_placeholder_session_cwd(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty() || trimmed == "."
}

pub fn resolve_leader_project_workspace_path(data_dir: &Path, project_id: &str) -> PathBuf {
    crate::rooms::resolve_isolated_workspace_path(data_dir, "leaders", project_id)
}

pub fn resolve_session_cwd_from_project(
    worktree_path: Option<&str>,
    session_cwd: &str,
    project_path: Option<&str>,
) -> String {
    let trimmed_cwd = session_cwd.trim();
    if let Some(wt) = worktree_path.map(str::trim).filter(|s| !s.is_empty()) {
        if !is_placeholder_session_cwd(trimmed_cwd)
            && let Some(rebased) = resolve_subdir_within_worktree(wt, trimmed_cwd)
        {
            return rebased;
        }
        return wt.to_string();
    }
    if !is_placeholder_session_cwd(trimmed_cwd) {
        return trimmed_cwd.to_string();
    }
    if let Some(proj) = project_path.map(str::trim).filter(|s| !s.is_empty()) {
        return proj.to_string();
    }
    ".".to_string()
}

/// Normalizes a session provider ID or alias (`claude-code` -> `claude`, `antigravity` -> `agy`) when valid.
pub fn normalize_session_provider_id(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let normalized = normalize_provider_id(&lower);
    is_known_provider_id(normalized).then(|| normalized.to_string())
}

pub fn new_session_provider_id(raw: &str) -> Result<String, DbError> {
    normalize_session_provider_id(raw)
        .filter(|id| is_registered_provider_id(id))
        .ok_or_else(|| unknown_session_provider(raw))
}

pub fn patched_session_provider_id(raw: &str, stored: &str) -> Result<String, DbError> {
    match normalize_session_provider_id(raw) {
        Some(id) if normalize_session_provider_id(stored).as_ref() == Some(&id) => Ok(id),
        _ => new_session_provider_id(raw),
    }
}

fn unknown_session_provider(raw: &str) -> DbError {
    DbError::InvalidInput {
        code: "unknown_provider",
        message: format!("Unknown provider: {}", raw.trim()),
    }
}

fn patch_optional_nullable_text(
    patch: &Value,
    keys: &[&str],
    current: Option<String>,
    strict_code: Option<&'static str>,
) -> Result<Option<String>, DbError> {
    for key in keys {
        if let Some(val) = patch.get(*key) {
            return match val {
                Value::Null => Ok(None),
                Value::String(s) => {
                    let trimmed = s.trim();
                    Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
                }
                _ => {
                    if let Some(code) = strict_code {
                        Err(DbError::InvalidInput {
                            code,
                            message: format!("Field '{key}' must be a string or null"),
                        })
                    } else {
                        Ok(current)
                    }
                }
            };
        }
    }
    Ok(current)
}

fn json_text(value: Option<&Value>) -> Option<String> {
    value.and_then(|v| {
        if v.is_null() {
            None
        } else {
            serde_json::to_string(v).ok()
        }
    })
}

fn is_false(flag: &bool) -> bool {
    !*flag
}

fn default_true() -> bool {
    true
}

fn is_true(flag: &bool) -> bool {
    *flag
}

pub const NEXT_ITEM_POSITION_SQL: &str =
    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1";

pub struct PriorFlagNarrow<'a> {
    pub key: &'a str,
    pub narrow: &'a dyn Fn(&str) -> Option<String>,
}

pub struct QueuedTurnProvenanceMove<'a> {
    pub queued_key: &'a str,
    pub last_key: &'a str,
    pub resolve_last: &'a dyn Fn(Option<&str>) -> String,
}

pub struct LastTurnProvenanceWrite<'a> {
    pub key: &'a str,
    pub value: &'a str,
}

pub type SessionTurnPublishHook<'a> = &'a mut dyn FnMut() -> std::io::Result<()>;

pub type SessionTurnTxHook<'a> = &'a mut dyn FnMut(&Connection, &Value) -> Result<(), DbError>;

pub type SessionQueueTxHook<'a> = &'a mut dyn FnMut(&Connection) -> Result<(), DbError>;

pub struct SessionTurnHooks<'a, 'b> {
    pub on_tx: Option<SessionTurnTxHook<'a>>,
    pub publish: Option<SessionTurnPublishHook<'b>>,
}

pub struct SessionQueueHooks<'a, 'b> {
    pub on_tx: Option<SessionQueueTxHook<'a>>,
    pub publish: Option<SessionTurnPublishHook<'b>>,
}

pub type SessionTurnNarrowContext<'a, 'b, 'c, 'd> = (
    Option<&'a crate::pm_swarm::RoleTurnGuard>,
    &'b PriorFlagNarrow<'c>,
    Option<SessionTurnPublishHook<'d>>,
    bool,
);

pub struct InitialTurnConflict<'a> {
    pub force: Option<&'a conflicts::Force>,
    pub owner: Option<&'a str>,
}

impl InitialTurnConflict<'_> {
    pub(crate) fn check(&self, tx: &rusqlite::Connection, sid: &str) -> Result<(), DbError> {
        conflicts::check_initial_turn(tx, sid, self.owner, self.force)
    }

    pub(crate) fn finish(
        &self,
        tx: &rusqlite::Connection,
        session: &SessionRecord,
        payload: &Value,
        seq: i64,
    ) -> Result<i64, DbError> {
        if let Some(force) = self.force {
            return Ok(conflicts::finish_force(tx, force, &session.id)?.unwrap_or(seq));
        }
        conflicts::dismiss_replaced(tx, session.project_id.as_deref(), self.owner, payload)?;
        Ok(seq)
    }
}

pub enum TeamCommandSource<'a> {
    Initial(InitialTurnConflict<'a>),
    Message(Option<&'a crate::held_queue::VerifiedSenderDevice>),
}

type ClaimedQueuedMessage = (Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>);

enum LimitReservation<'a> {
    Replace,
    Take(LimitResumeTakeGuard<'a>),
    KeepPending,
}

type SessionTurnInnerContext<'a, 'b, 'c, 'd, 'e> = (
    Option<&'a crate::pm_swarm::RoleTurnGuard>,
    Option<&'b PriorFlagNarrow<'c>>,
    Option<SessionTurnPublishHook<'d>>,
    Option<SessionTurnTxHook<'e>>,
    Option<InitialTurnConflict<'a>>,
    LimitReservation<'a>,
    bool,
    Option<&'a str>,
);

type SessionTurnMeta<'a> = (
    (
        TurnOrigin,
        bool,
        Option<&'a crate::held_queue::VerifiedSenderDevice>,
    ),
    (Option<&'a LastTurnProvenanceWrite<'a>>, Option<&'a Value>),
);

fn narrow_prior_flag_on_tx(tx: &Connection, prior: &PriorFlagNarrow<'_>) -> Result<(), DbError> {
    let previous: Option<String> = tx
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1",
            [prior.key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(next) = previous.as_deref().and_then(prior.narrow) {
        crate::write::set_policy_flag_on_tx(
            tx,
            prior.key,
            &next,
            chrono::Utc::now().timestamp_millis(),
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnOrigin {
    Owner,
    Host,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum TurnEffortPatch {
    #[default]
    Unchanged,
    Clear,
    Set(String),
}

impl TurnEffortPatch {
    fn apply(&self, conn: &Connection, session_id: &str) -> Result<(), DbError> {
        match self {
            Self::Unchanged => Ok(()),
            Self::Clear => {
                conn.execute(
                    "UPDATE sessions SET effort = NULL WHERE id = ?1",
                    params![session_id],
                )?;
                Ok(())
            }
            Self::Set(effort) => {
                conn.execute(
                    "UPDATE sessions SET effort = ?2 WHERE id = ?1",
                    params![session_id, effort],
                )?;
                Ok(())
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum TurnServiceTierPatch {
    #[default]
    Unchanged,
    Clear,
    Set(String),
}

impl TurnServiceTierPatch {
    fn apply(&self, conn: &Connection, session_id: &str) -> Result<(), DbError> {
        match self {
            Self::Unchanged => Ok(()),
            Self::Clear => {
                conn.execute(
                    "UPDATE sessions SET service_tier = NULL WHERE id = ?1",
                    params![session_id],
                )?;
                Ok(())
            }
            Self::Set(service_tier) => {
                conn.execute(
                    "UPDATE sessions SET service_tier = ?2 WHERE id = ?1",
                    params![session_id, service_tier],
                )?;
                Ok(())
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionResumeAnchor {
    pub resume_token: String,
    pub floor_position: i64,
    pub seen_turn_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnModel {
    pub provider: String,
    pub model: String,
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub clear_effort: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub clear_service_tier: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub subscription_only: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub preserve_account_if_same_provider: bool,
}

impl ChatTurnModel {
    pub fn picks_host_login(&self) -> bool {
        self.account_id.is_none() && !self.preserve_account_if_same_provider
    }

    pub fn account_after<'a>(
        &'a self,
        provider: &str,
        account_id: Option<&'a str>,
    ) -> Option<&'a str> {
        let keeps = self.preserve_account_if_same_provider && self.provider == provider;
        self.account_id.as_deref().or(account_id.filter(|_| keeps))
    }

    fn apply(
        &self,
        conn: &Connection,
        session_id: &str,
        keeps_chat_account: bool,
    ) -> Result<(), DbError> {
        let clear_flag: i64 = if self.effort.is_none() && self.clear_effort {
            1
        } else {
            0
        };
        let clear_service_tier_flag: i64 = if self.service_tier.is_none() && self.clear_service_tier
        {
            1
        } else {
            0
        };
        let preserve_account_flag: i64 = i64::from(
            keeps_chat_account
                || (self.preserve_account_if_same_provider && self.account_id.is_none()),
        );
        let prev_identity: Option<(String, Option<String>)> = conn
            .query_row(
                "SELECT provider, account_id FROM sessions WHERE id = ?1 LIMIT 1",
                [session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let provider_changed = prev_identity
            .as_ref()
            .is_some_and(|(prev_provider, _)| *prev_provider != self.provider);
        let identity_changed = prev_identity.is_some_and(|(prev_provider, prev_account)| {
            if preserve_account_flag == 1 && prev_provider == self.provider {
                false
            } else {
                prev_provider != self.provider || prev_account != self.account_id
            }
        });
        conn.execute(
            "UPDATE sessions SET
                resume_token = CASE
                    WHEN ?7 = 1 AND provider = ?2 THEN resume_token
                    WHEN ?7 = 0 AND provider = ?2 AND account_id IS ?3 THEN resume_token
                    ELSE NULL
                END,
                effort = CASE
                    WHEN ?5 IS NOT NULL THEN ?5
                    WHEN ?6 = 1 THEN NULL
                    WHEN provider = ?2 AND model = ?4 THEN effort
                    ELSE NULL
                END,
                service_tier = CASE
                    WHEN ?8 IS NOT NULL THEN ?8
                    WHEN ?9 = 1 THEN NULL
                    WHEN provider = ?2 AND model = ?4 THEN service_tier
                    ELSE NULL
                END,
                account_id = CASE
                    WHEN ?7 = 1 AND provider = ?2 THEN account_id
                    ELSE ?3
                END,
                provider = ?2, model = ?4 WHERE id = ?1",
            params![
                session_id,
                self.provider,
                self.account_id,
                self.model,
                self.effort,
                clear_flag,
                preserve_account_flag,
                self.service_tier,
                clear_service_tier_flag
            ],
        )?;
        if identity_changed {
            let reseed_key = format!("session_account_reseed:{session_id}");
            let agy_identity_key = format!("agy_session_identity:{session_id}");
            let pm_iso_key = pm_delegation_isolation_flag_key(session_id);
            let now = now_iso();
            conn.execute(
                "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                params![agy_identity_key, pm_iso_key],
            )?;
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, 'pending', ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![reseed_key, now],
            )?;
            if !provider_changed {
                forget_session_login_on_conn(conn, session_id, &self.provider)?;
            }
        }
        Ok(())
    }
}

pub fn session_login_key(session_id: &str, provider: &str) -> String {
    let provider = crate::settings::normalize_provider_id(provider);
    format!("session_login:{session_id}:{provider}")
}

pub fn is_explicit_host_login_flag(raw: &str) -> bool {
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    obj.get("accountId") == Some(&Value::Null)
        && obj.get("answered").and_then(Value::as_bool).is_some()
}

const UNKNOWN_SESSION_LOGIN: &str = "null";

fn write_bot_turn_login_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
    provider: &str,
    account_id: Option<&str>,
) -> Result<(), DbError> {
    crate::write::set_policy_flag_on_tx(
        conn,
        &format!("{BOT_TURN_LOGIN_PREFIX}{session_id}:{turn_id}"),
        &json!({ "provider": provider, "accountId": account_id }).to_string(),
        chrono::Utc::now().timestamp_millis(),
    )
}

pub(crate) fn forget_session_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<(), DbError> {
    write_session_login_on_conn(
        conn,
        &session_login_key(session_id, provider),
        UNKNOWN_SESSION_LOGIN,
    )
}

fn write_session_login_on_conn(conn: &Connection, key: &str, login: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, login, now_iso()],
    )?;
    Ok(())
}

fn has_completed_turn_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status = 'completed')",
        [session_id],
        |row| row.get(0),
    )?)
}

fn remember_picked_host_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<(), DbError> {
    let kept = has_completed_turn_on_conn(conn, session_id)?;
    let login = json!({ "accountId": null, "answered": kept });
    let key = session_login_key(session_id, provider);
    write_session_login_on_conn(conn, &key, &login.to_string())
}

pub(crate) fn session_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<Option<Option<String>>, DbError> {
    match recorded_session_login_on_conn(conn, session_id, provider)? {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(account)) => {
            if !af_protocol::providers::is_host_login_account_id(&account) {
                return Ok(Some(Some(account)));
            }
            let exists = conn
                .query_row(
                    "SELECT 1 FROM provider_accounts WHERE id = ?1 LIMIT 1",
                    [&account],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            Ok(Some(exists.then_some(account)))
        }
    }
}

fn recorded_session_login_on_conn(
    conn: &Connection,
    session_id: &str,
    provider: &str,
) -> Result<Option<Option<String>>, DbError> {
    let parse = |raw: String| serde_json::from_str::<Value>(&raw).ok();
    let account_of = |login: Value| login["accountId"].as_str().map(ToString::to_string);
    let flag = |key: String| {
        conn.query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [key],
            |row| row.get::<_, String>(0),
        )
        .optional()
    };
    if let Some(raw) = flag(session_login_key(session_id, provider))? {
        if raw == UNKNOWN_SESSION_LOGIN {
            return Ok(None);
        }
        return Ok(parse(raw).map(account_of));
    }
    let current: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT provider, resume_token FROM sessions WHERE id = ?1",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((chat_provider, Some(token))) = current
        && crate::settings::normalize_provider_id(&chat_provider) == provider
        && let Some(issued) = flag(format!("session_resume_account:{session_id}"))?.and_then(parse)
        && issued["resumeToken"].as_str() == Some(token.as_str())
    {
        return Ok(Some(account_of(issued)));
    }
    let last_used: Option<Option<String>> = conn
        .query_row(
            "SELECT account_id FROM usage_ledger \
             WHERE session_id = ?1 AND provider = ?2 AND source != 'utility' \
             ORDER BY updated_at DESC, ts DESC, rowid DESC \
             LIMIT 1",
            params![session_id, provider],
            |row| row.get(0),
        )
        .optional()?;
    Ok(last_used)
}

pub(crate) fn turn_model_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<ChatTurnModel>, DbError> {
    let raw: Option<String> = conn.query_row(
        "SELECT json_extract(data, '$.subscriptionModel') FROM items
         WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' ORDER BY position LIMIT 1",
        params![session_id, turn_id], |row| row.get(0),
    ).optional()?.flatten();
    Ok(raw.as_deref().map(serde_json::from_str).transpose()?)
}

fn turn_effort_patch_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<TurnEffortPatch, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT json_extract(data, '$.turnEffortPatch') FROM items
             WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' ORDER BY position LIMIT 1",
            params![session_id, turn_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or(TurnEffortPatch::Unchanged))
}

fn turn_service_tier_patch_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<TurnServiceTierPatch, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT json_extract(data, '$.turnServiceTierPatch') FROM items
             WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' ORDER BY position LIMIT 1",
            params![session_id, turn_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or(TurnServiceTierPatch::Unchanged))
}

fn clear_turn_service_tier_patch_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE items SET data = json_set(data, '$.turnServiceTierPatch', json('{\"kind\":\"clear\"}'))
         WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message'",
        params![session_id, turn_id],
    )?;
    Ok(())
}

pub(crate) struct MutableSessionRow {
    pub(crate) role: String,
    root_thread_id: Option<String>,
    title: Option<String>,
    pub(crate) status: String,
    provider: String,
    account_id: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    service_tier: Option<String>,
    autonomy: String,
    progress: Option<String>,
    plan_mode: bool,
    pub(crate) archived_at: Option<String>,
    pinned_at: Option<String>,
    start_meta: Option<String>,
}

pub(crate) fn is_session_archived_state(archived_at: Option<&str>, status: &str) -> bool {
    archived_at.is_some() || status.eq_ignore_ascii_case("archived")
}

fn is_pinned_only_patch(patch: &Value, policy_meta: Option<&SessionPolicyMetaPatch>) -> bool {
    policy_meta.is_none()
        && patch
            .as_object()
            .is_some_and(|obj| obj.len() == 1 && obj.contains_key("pinned"))
}

pub(crate) fn ensure_session_mutable(
    conn: &Connection,
    session_id: &str,
) -> Result<MutableSessionRow, DbError> {
    ensure_session_mutable_inner(conn, session_id, false)
}

fn ensure_session_mutable_inner(
    conn: &Connection,
    session_id: &str,
    allow_archived_role: bool,
) -> Result<MutableSessionRow, DbError> {
    let mut stmt = conn.prepare(
        "SELECT role, root_thread_id, title, status, provider, account_id, model, effort, \
         autonomy, progress, plan_mode, archived_at, pinned_at, start_meta, service_tier FROM sessions \
         WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
    )?;
    let row = stmt
        .query_row([session_id], |r| {
            Ok(MutableSessionRow {
                role: r.get(0)?,
                root_thread_id: r.get(1)?,
                title: r.get(2)?,
                status: r.get(3)?,
                provider: r.get(4)?,
                account_id: r.get(5)?,
                model: r.get(6)?,
                effort: r.get(7)?,
                service_tier: r.get(14)?,
                autonomy: r.get(8)?,
                progress: r.get(9)?,
                plan_mode: r.get::<_, i64>(10)? != 0,
                archived_at: r.get(11)?,
                pinned_at: r.get(12)?,
                start_meta: r.get(13)?,
            })
        })
        .optional()?;
    let Some(session) = row else {
        return Err(DbError::NotFound {
            code: "session_not_found",
            message: format!("Session {session_id} not found"),
        });
    };
    crate::models::validate_session_role(&session.role)?;
    if !allow_archived_role
        && is_session_archived_state(session.archived_at.as_deref(), &session.status)
        && matches!(session.role.as_str(), "orchestrator" | "pm")
    {
        return Err(DbError::Conflict {
            code: "role_session_archived",
            message: format!("Role session {session_id} is archived"),
        });
    }
    Ok(session)
}

const TURN_QUEUE_PREFIX: &str = "turn-";
const HOME_BOUND_TURN_FLAG_PREFIX: &str = "home_bound_turn:";
const QUEUED_MSG_ARTIFACTS_FLAG_PREFIX: &str = "queued_msg_artifacts:";

pub(crate) fn home_bound_turn_flag_key(sid: &str, turn_id: &str) -> String {
    format!("{HOME_BOUND_TURN_FLAG_PREFIX}{sid}:{turn_id}")
}

fn queued_msg_artifacts_flag_key(sid: &str, message_id: &str) -> String {
    format!("{QUEUED_MSG_ARTIFACTS_FLAG_PREFIX}{sid}:{message_id}")
}

pub fn attachment_artifact_id(item: &Value) -> Option<&str> {
    match item.get("source") {
        Some(source) => (source.get("type").and_then(Value::as_str) == Some("artifact"))
            .then(|| {
                source
                    .get("artifactId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .flatten(),
        None => item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    }
}

fn collect_input_artifact_ids(input: &Value) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let list = input
        .get("attachments")
        .or_else(|| input.get("input").and_then(|v| v.get("attachments")))
        .and_then(Value::as_array);
    if let Some(items) = list {
        for item in items {
            if let Some(aid) = attachment_artifact_id(item) {
                out.insert(aid.to_string());
            }
        }
    }
    out
}

fn load_queued_msg_artifact_ids_on_conn(
    conn: &Connection,
    sid: &str,
    message_id: &str,
) -> Result<Vec<String>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [queued_msg_artifacts_flag_key(sid, message_id)],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    Ok(serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default())
}

fn store_queued_msg_artifact_ids_on_tx(
    tx: &Connection,
    sid: &str,
    message_id: &str,
    ids: &std::collections::BTreeSet<String>,
) -> Result<(), DbError> {
    let key = queued_msg_artifacts_flag_key(sid, message_id);
    if ids.is_empty() {
        tx.execute("DELETE FROM desk_flags WHERE key = ?1", [key])?;
    } else {
        let encoded = serde_json::to_string(ids)?;
        tx.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, encoded, crate::write::now_millis()],
        )?;
    }
    Ok(())
}

fn prompt_and_attachments_from_input(item: &Value) -> Option<(String, Vec<Value>)> {
    if let Some(text) = item.as_str().filter(|s| !s.trim().is_empty()) {
        return Some((text.to_string(), Vec::new()));
    }
    let attachments = item
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| item.get("attachments"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(text) = item
        .get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| item.get("text"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some((text.to_string(), attachments));
    }
    if attachments.is_empty() {
        return None;
    }
    let labels: Vec<String> = attachments
        .iter()
        .filter_map(|att| {
            att.get("name")
                .or_else(|| att.get("filename"))
                .or_else(|| att.get("path"))
                .or_else(|| att.get("url"))
                .or_else(|| att.get("kind"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .collect();
    let prompt = if labels.is_empty() {
        format!("User sent {} attachment(s).", attachments.len())
    } else {
        format!(
            "User sent {} attachment(s): {}",
            attachments.len(),
            labels.join(", ")
        )
    };
    Some((prompt, attachments))
}

fn has_earlier_or_tied_unheld_queued_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    created_at: &str,
) -> Result<bool, DbError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM turns
            WHERE session_id = ?1
              AND status = 'queued'
              AND held_state IS NULL
              AND COALESCE(kind, '') <> ?2
              AND started_at <= ?3
        )",
        params![
            session_id,
            crate::completion_checks::COMPLETION_CHECK_TURN_KIND,
            created_at
        ],
        |r| r.get(0),
    )?;
    Ok(exists)
}

pub struct QueuedMessageDrainSnapshot {
    pub record: QueuedMessageRecord,
    pub raw_input: String,
    pub sender_device_id: Option<String>,
    pub sender_device_name: Option<String>,
}

pub enum PeekQueuedMessageOutcome {
    Empty,
    Blocked,
    Ready(Box<QueuedMessageDrainSnapshot>),
}

pub enum PromoteQueuedOutcome {
    Empty,
    Stale,
    Blocked,
    Held,
    SkippedAdvance,
    Promoted(QueuedSessionTurnWithAttachments),
}

pub struct PromoteQueuedMessageParams<'a> {
    pub session_id: &'a str,
    pub snapshot: &'a QueuedMessageDrainSnapshot,
    pub connected_standard_device_ids: &'a std::collections::HashSet<String>,
    pub queued_prov_key_prefix: &'a str,
    pub queued_prov_value: &'a str,
    pub mark_owner_origin: bool,
    pub effort_patch: &'a TurnEffortPatch,
    pub service_tier_patch: &'a TurnServiceTierPatch,
}

type RawQueuedMessageRow = (
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
);

fn load_drainable_queued_message_row_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<PeekQueuedMessageOutcome, DbError> {
    let session = get_session_on_conn(conn, session_id)?;
    if crate::session_todos::is_session_or_project_archived_on_conn(conn, &session)?
        || session.status == "stopped"
        || mid_turn::has_unsure(conn, session_id)?
    {
        return Ok(PeekQueuedMessageOutcome::Blocked);
    }
    let has_running: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM turns
            WHERE session_id = ?1 AND status IN ('running', 'starting')
        )",
        [session_id],
        |r| r.get(0),
    )?;
    if has_running {
        return Ok(PeekQueuedMessageOutcome::Blocked);
    }
    let row: Option<RawQueuedMessageRow> = conn
        .query_row(
            "SELECT id, input, sender, created_at, held_state,
                    sender_device_id, sender_device_name, rowid
             FROM queued_messages
             WHERE session_id = ?1
               AND COALESCE(held_state, '') <> ?2
             ORDER BY created_at ASC, rowid ASC
             LIMIT 1",
            params![session_id, crate::held_queue::HELD_STATE_ARCHIVED_LEFTOVER],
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
                ))
            },
        )
        .optional()?;
    let Some((
        id,
        raw_input,
        sender,
        created_at,
        held_state,
        sender_device_id,
        sender_device_name,
        rowid,
    )) = row
    else {
        return Ok(PeekQueuedMessageOutcome::Empty);
    };
    if has_earlier_or_tied_unheld_queued_turn_on_conn(conn, session_id, &created_at)? {
        return Ok(PeekQueuedMessageOutcome::Empty);
    }
    if held_state.as_deref() == Some(crate::held_queue::HELD_STATE_HELD) {
        return Ok(PeekQueuedMessageOutcome::Blocked);
    }
    if crate::held_queue::has_earlier_held_item_for_queued_message_on_conn(
        conn,
        session_id,
        &created_at,
        rowid,
    )? {
        return Ok(PeekQueuedMessageOutcome::Blocked);
    }
    let input =
        serde_json::from_str(&raw_input).unwrap_or_else(|_| Value::String(raw_input.clone()));
    Ok(PeekQueuedMessageOutcome::Ready(Box::new(
        QueuedMessageDrainSnapshot {
            record: QueuedMessageRecord {
                id,
                session_id: session_id.to_string(),
                input,
                sender,
                created_at,
                editable: Some(true),
                state: None,
                held_reason: None,
                device_name: sender_device_name.clone(),
            },
            raw_input,
            sender_device_id,
            sender_device_name,
        },
    )))
}

fn rebind_queued_msg_artifacts_to_item_on_tx(
    tx: &Connection,
    sid: &str,
    tracked_ids: Vec<String>,
    thread_id: &str,
    item_id: &str,
) -> Result<(), DbError> {
    if tracked_ids.is_empty() {
        return Ok(());
    }
    let item_raw: Option<String> = tx
        .query_row(
            "SELECT data FROM items
             WHERE session_id = ?1
               AND thread_id = ?2
               AND id = ?3
               AND kind = 'user_message'
             LIMIT 1",
            params![sid, thread_id, item_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(raw) = item_raw
        && let Ok(item_val) = serde_json::from_str::<Value>(&raw)
    {
        let item_artifact_ids = collect_input_artifact_ids(&item_val);
        let project_id: Option<String> = tx
            .query_row(
                "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                [sid],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        for artifact_id in tracked_ids {
            if !item_artifact_ids.contains(&artifact_id) {
                continue;
            }
            tx.execute(
                "UPDATE artifacts
                 SET thread_id = ?1, item_id = ?2
                 WHERE id = ?3
                   AND session_id = ?4
                   AND project_id IS ?5
                   AND thread_id IS NULL
                   AND item_id IS NULL",
                params![thread_id, item_id, artifact_id, sid, project_id],
            )?;
        }
    }
    Ok(())
}

fn finish_send_now_queued_message_on_tx(
    tx: &Connection,
    sid: &str,
    mid: &str,
    bind_target: Option<(&str, &str)>,
    is_owner: bool,
) -> Result<(Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
    let target = bind_target.and_then(|(tid, iid)| {
        let tid = tid.trim();
        let iid = iid.trim();
        (!tid.is_empty() && !iid.is_empty()).then(|| (tid.to_string(), iid.to_string()))
    });
    let tracked_ids = load_queued_msg_artifact_ids_on_conn(tx, sid, mid)?;
    let result = delete_or_send_queued_message_on_tx(tx, sid, mid, true, is_owner)?;
    if let Some((thread_id, item_id)) = &target {
        rebind_queued_msg_artifacts_to_item_on_tx(tx, sid, tracked_ids, thread_id, item_id)?;
    }
    Ok(result)
}

fn delete_or_send_queued_message_on_tx(
    tx: &Connection,
    sid: &str,
    mid: &str,
    send_now: bool,
    is_owner: bool,
) -> Result<(Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
    if send_now {
        ensure_session_not_archived_on_conn(tx, sid)?;
    }
    let existing = load_queued_messages_on_conn(tx, sid)?
        .into_iter()
        .find(|m| m.id == mid);
    let popped = crate::held_queue::guard_queued_message_action_on_tx(
        tx, sid, mid, existing, send_now, is_owner,
    )?;
    let now = now_iso();
    tx.execute(
        "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
        params![mid, sid],
    )?;
    tx.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [queued_msg_artifacts_flag_key(sid, mid)],
    )?;
    crate::held_queue::resolve_held_inbox_if_empty_on_tx(tx, sid, &now)?;
    if !mid_turn::release(tx, sid, mid, true)? && !send_now {
        crate::held_queue::recompute_session_status_after_remove_on_tx(tx, sid, &now)?;
    }
    append_event_on_conn(
        tx,
        Some(sid),
        if send_now {
            "session.queue.sent_now"
        } else {
            "session.queue.deleted"
        },
        &json!({ "sessionId": sid, "messageId": mid }),
    )?;
    let remaining = load_queued_messages_on_conn(tx, sid)?;
    Ok((Some(popped), remaining))
}

pub(crate) fn clear_home_bound_turn_flag_on_tx(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
) -> Result<(), DbError> {
    tx.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [home_bound_turn_flag_key(sid, turn_id)],
    )?;
    Ok(())
}

pub fn queued_owner_turn_id(id: &str) -> Option<&str> {
    id.strip_prefix(TURN_QUEUE_PREFIX)
}

pub(crate) fn queued_owner_message_id(turn_id: &str) -> String {
    format!("{TURN_QUEUE_PREFIX}{turn_id}")
}

pub(crate) fn load_queued_messages_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<QueuedMessageRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, session_id, input, sender, created_at, 1 AS source, rowid AS ordinal, 0 AS immutable,
                held_state, held_reason, sender_device_name, delivery_state
         FROM queued_messages WHERE session_id = ?1
         UNION ALL
         SELECT t.id, t.session_id, json_extract(i.data, '$.input'), 'user', t.started_at, 0, t.rowid,
                EXISTS(SELECT 1 FROM desk_flags df WHERE df.key = 'home_bound_turn:' || t.session_id || ':' || t.id),
                t.held_state, t.held_reason, t.sender_device_name, t.delivery_state
         FROM turns t JOIN items i ON i.rowid = (
             SELECT u.rowid FROM items u WHERE u.session_id = t.session_id AND u.turn_id = t.id
             AND u.kind = 'user_message' ORDER BY u.position, u.rowid LIMIT 1)
         WHERE t.session_id = ?1 AND t.status = 'queued' AND t.kind = 'messages'
         AND json_extract(i.data, '$.input.origin') = 'owner'
         ORDER BY created_at, source, ordinal",
    )?;
    let rows = stmt
        .query_map([session_id], |r| {
            let raw_input: String = r.get(2)?;
            let input = serde_json::from_str(&raw_input).unwrap_or(Value::String(raw_input));
            let state: Option<String> = r.get(8)?;
            let is_held = state.as_deref() == Some(crate::held_queue::HELD_STATE_HELD);
            let held_reason: Option<String> = if is_held { r.get(9)? } else { None };
            let device_name: Option<String> = if is_held { r.get(10)? } else { None };
            Ok(QueuedMessageRecord {
                id: if r.get::<_, i64>(5)? == 0 {
                    queued_owner_message_id(&r.get::<_, String>(0)?)
                } else {
                    r.get(0)?
                },
                session_id: r.get(1)?,
                input,
                sender: r.get(3)?,
                created_at: r.get(4)?,
                editable: (r.get::<_, i64>(7)? != 0).then_some(false),
                state: if is_held { state } else { r.get(11)? },
                held_reason,
                device_name,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn record_delivered_input(
    tx: &Connection,
    sid: &str,
    thread_id: &str,
    turn_id: &str,
    item: &Value,
) -> Result<(), DbError> {
    append_event_on_conn(
        tx,
        Some(sid),
        "agent.item.completed",
        &json!({
            "type": "item.completed",
            "sessionId": sid,
            "threadId": thread_id,
            "turnId": turn_id,
            "item": item,
        }),
    )?;
    Ok(())
}

fn record_turn_dequeue(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
    reason: &str,
) -> Result<(), DbError> {
    append_event_on_conn(
        tx,
        Some(sid),
        "message.dequeued",
        &json!({"sessionId": sid, "messageId": queued_owner_message_id(turn_id), "reason": reason}),
    )?;
    Ok(())
}

fn record_dropped_turns(tx: &Connection, sid: &str, now: &str) -> Result<(), DbError> {
    tx.execute(
        "DELETE FROM desk_flags
         WHERE key = ?1 AND json_extract(value, '$.turnId') IN (
             SELECT id FROM turns WHERE session_id = ?2 AND status = 'queued'
               AND kind = 'resume_recovery' AND held_state IS NULL
         )",
        params![format!("queued_recovery:{sid}"), sid],
    )?;
    let mut stmt = tx.prepare(
        "SELECT t.id FROM turns t
         JOIN items i ON i.rowid = (
             SELECT u.rowid FROM items u
             WHERE u.session_id = t.session_id AND u.turn_id = t.id
               AND u.kind = 'user_message'
             ORDER BY u.position, u.rowid LIMIT 1
         )
         WHERE t.session_id = ?1
           AND t.status = 'queued'
           AND t.kind = 'messages'
           AND t.held_state IS NULL AND t.delivery_state IS NULL
           AND json_extract(i.data, '$.input.origin') = 'owner'
         ORDER BY t.started_at, t.rowid",
    )?;
    let turn_ids: Vec<String> = stmt
        .query_map([sid], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for turn_id in turn_ids {
        tx.execute(
            "UPDATE items SET status = 'cancelled', updated_at = ?3,
             data = json_set(data, '$.status', 'cancelled')
             WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message'
             AND json_extract(data, '$.input.origin') = 'owner'
             AND EXISTS (SELECT 1 FROM turns WHERE session_id = ?1 AND id = ?2
                          AND status = 'queued' AND kind = 'messages' AND held_state IS NULL)",
            params![sid, turn_id, now],
        )?;
        record_turn_dequeue(tx, sid, &turn_id, "dropped")?;
        clear_home_bound_turn_flag_on_tx(tx, sid, &turn_id)?;
    }
    tx.execute(
        "DELETE FROM desk_flags WHERE key IN (
             SELECT 'home_bound_turn:' || session_id || ':' || id
             FROM turns WHERE session_id = ?1 AND status = 'queued' AND held_state IS NULL)",
        [sid],
    )?;
    Ok(())
}

fn ensure_session_not_archived_on_conn(conn: &Connection, sid: &str) -> Result<(), DbError> {
    let session = ensure_session_mutable(conn, sid)?;
    if is_session_archived_state(session.archived_at.as_deref(), &session.status) {
        return Err(DbError::Conflict {
            code: "session_archived",
            message: format!("Session {sid} is archived"),
        });
    }
    Ok(())
}

fn queued_owner_item_on_tx(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
    allow_archived_role: bool,
) -> Result<(String, Value), DbError> {
    let session = ensure_session_mutable_inner(tx, sid, allow_archived_role)?;
    let is_archived = is_session_archived_state(session.archived_at.as_deref(), &session.status);
    if is_archived
        && !(allow_archived_role && matches!(session.role.as_str(), "orchestrator" | "pm"))
    {
        return Err(DbError::Conflict {
            code: "session_archived",
            message: format!("Session {sid} is archived"),
        });
    }
    let row: Option<(String, String, String)> = tx
        .query_row(
            "SELECT t.status, i.id, i.data FROM turns t JOIN items i
             ON i.session_id = t.session_id AND i.turn_id = t.id
             WHERE t.session_id = ?1 AND t.id = ?2 AND t.kind = 'messages'
             AND i.kind = 'user_message' ORDER BY i.position, i.rowid LIMIT 1",
            params![sid, turn_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let missing = || DbError::NotFound {
        code: "queue_item_not_found",
        message: "Queued message not found".to_string(),
    };
    let (status, item_id, data) = row.ok_or_else(missing)?;
    let item: Value = serde_json::from_str(&data)?;
    if item.pointer("/input/origin").and_then(Value::as_str) != Some("owner") {
        return Err(missing());
    }
    if status != "queued" {
        return Err(DbError::Conflict {
            code: "already_sent",
            message: "Message is no longer queued".to_string(),
        });
    }
    Ok((item_id, item))
}

fn interrupt_running_turn_on_tx(
    tx: &Connection,
    sid: &str,
    now: &str,
    stop_reason: &str,
) -> Result<Option<(String, String)>, DbError> {
    let running: Option<(String, String)> = tx
        .query_row(
            "SELECT id, thread_id FROM turns \
             WHERE session_id = ?1 AND status IN ('running', 'starting') \
             ORDER BY started_at DESC, rowid DESC LIMIT 1",
            [sid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    tx.execute(
        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2), stop_reason = ?3 \
         WHERE session_id = ?1 AND status IN ('running', 'starting')",
        params![sid, now, stop_reason],
    )?;
    af_desk_db_sessions::pm_swarm::work::revoke_session_work_task_tokens_on_conn(tx, sid)?;
    af_desk_db_sessions::pm_swarm::work::clear_session_work_request_turn_flags_on_conn(tx, sid)?;
    finalize_aborted_subagents_on_conn(tx, Some(sid), now)?;
    if let Some((turn_id, thread_id)) = &running {
        append_event_on_conn(
            tx,
            Some(sid),
            "agent.turn.completed",
            &json!({
                "type": "turn.completed",
                "sessionId": sid,
                "threadId": thread_id,
                "turnId": turn_id,
                "stopReason": stop_reason,
                "turn": {
                    "id": turn_id,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "status": "interrupted",
                    "stopReason": stop_reason,
                    "completedAt": now
                },
                "interrupted": true
            }),
        )?;
    }
    Ok(running)
}

fn queued_session_turn_with_attachments_on_conn(
    conn: &Connection,
    session_id: &str,
    only: Option<&str>,
) -> Result<Option<QueuedSessionTurnWithAttachments>, DbError> {
    fn prompt_and_attachments_from_item_json(raw: &str) -> Option<(String, Vec<Value>)> {
        let item: Value = serde_json::from_str(raw).ok()?;
        prompt_and_attachments_from_input(&item)
    }

    if only.is_none() {
        let session = get_session_on_conn(conn, session_id)?;
        if crate::session_todos::is_session_or_project_archived_on_conn(conn, &session)?
            || mid_turn::has_unsure(conn, session_id)?
        {
            return Ok(None);
        }
    }
    let queued: Option<(String, String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT t.thread_id, t.id, \
             (SELECT i.data FROM items i \
              WHERE i.session_id = t.session_id AND i.turn_id = t.id AND i.kind = 'user_message' \
              ORDER BY i.position ASC, i.rowid ASC LIMIT 1), \
             t.held_state \
             FROM turns t \
             WHERE t.session_id = ?1 AND t.status = 'queued' \
             AND (?2 IS NULL OR t.id = ?2) \
             AND (?2 IS NOT NULL OR COALESCE(t.held_state, '') <> ?4) \
             AND COALESCE(t.kind, '') <> ?3 \
             ORDER BY t.started_at ASC, t.rowid ASC \
             LIMIT 1",
            params![
                session_id,
                only,
                crate::completion_checks::COMPLETION_CHECK_TURN_KIND,
                crate::held_queue::HELD_STATE_ARCHIVED_LEFTOVER
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((thread_id, turn_id, turn_item_raw, held_state)) = queued else {
        return Ok(None);
    };
    if only.is_none() && held_state.as_deref() == Some(crate::held_queue::HELD_STATE_HELD) {
        return Ok(None);
    }
    if turn_item_raw.is_none()
        && let Some(prompt) = conn
            .query_row(
                "SELECT json_extract(value, '$.prompt') FROM desk_flags
                 WHERE key = ?1 AND json_extract(value, '$.turnId') = ?2",
                params![format!("queued_recovery:{session_id}"), turn_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
    {
        let source = crate::material_refs::load_recovery_source(conn, session_id, &turn_id)?;
        let attachments = conn
            .query_row(
                "SELECT data FROM items
                 WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message'
                 ORDER BY position LIMIT 1",
                params![session_id, source],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .as_deref()
            .and_then(prompt_and_attachments_from_item_json)
            .map(|(_, attachments)| attachments)
            .unwrap_or_default();
        return Ok(Some((thread_id, turn_id, prompt, attachments)));
    }
    let (prompt, attachments) = turn_item_raw
        .as_deref()
        .and_then(prompt_and_attachments_from_item_json)
        .or_else(|| {
            let mut stmt = conn
                .prepare(
                    "SELECT data FROM items \
                     WHERE session_id = ?1 AND kind = 'user_message' \
                       AND NOT EXISTS ( \
                           SELECT 1 FROM turns t \
                           WHERE t.session_id = items.session_id \
                             AND t.id = items.turn_id \
                             AND t.held_state = ?2 \
                       ) \
                     ORDER BY position DESC, rowid DESC",
                )
                .ok()?;
            let mut rows = stmt
                .query(params![
                    session_id,
                    crate::held_queue::HELD_STATE_ARCHIVED_LEFTOVER
                ])
                .ok()?;
            while let Ok(Some(row)) = rows.next() {
                if let Ok(raw) = row.get::<_, String>(0)
                    && let Some(found) = prompt_and_attachments_from_item_json(&raw)
                {
                    return Some(found);
                }
            }
            None
        })
        .unwrap_or_else(|| ("Continue the previous task.".to_string(), Vec::new()));
    Ok(Some((thread_id, turn_id, prompt, attachments)))
}

impl DeskDb {
    pub fn queued_owner_input(&self, sid: &str, turn_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let (_, mut item) = queued_owner_item_on_tx(conn, sid, turn_id, false)?;
            Ok(item["input"].take())
        })
    }

    pub fn put_queued_owner_turn_first_checked(
        &self,
        sid: &str,
        turn_id: &str,
        is_owner: bool,
    ) -> Result<QueuedSessionTurnWithAttachments, DbError> {
        self.put_queued_owner_turn_first_checked_inner(sid, turn_id, is_owner, None)
    }

    pub fn put_queued_owner_turn_first_checked_with_provenance(
        &self,
        sid: &str,
        turn_id: &str,
        is_owner: bool,
        last_turn_prov: &LastTurnProvenanceWrite<'_>,
    ) -> Result<QueuedSessionTurnWithAttachments, DbError> {
        self.put_queued_owner_turn_first_checked_inner(sid, turn_id, is_owner, Some(last_turn_prov))
    }

    fn put_queued_owner_turn_first_checked_inner(
        &self,
        sid: &str,
        turn_id: &str,
        is_owner: bool,
        last_turn_prov: Option<&LastTurnProvenanceWrite<'_>>,
    ) -> Result<QueuedSessionTurnWithAttachments, DbError> {
        self.with_write_tx(|tx| {
            let is_held =
                crate::held_queue::guard_send_now_owner_turn_on_tx(tx, sid, turn_id, is_owner)?;
            mid_turn::release(tx, sid, &queued_owner_message_id(turn_id), false)?;
            ensure_session_worktree_available_on_conn(tx, sid)?;
            crate::session_cli_processes::ensure_no_unverified_cli_process_on_conn(tx, sid)?;
            let now = now_iso();
            if is_owner && is_held {
                crate::held_queue::release_held_turn_for_send_now_on_tx(tx, sid, turn_id, &now)?;
            }
            interrupt_running_turn_on_tx(tx, sid, &now, TURN_STOP_REASON_SYSTEM_INTERRUPTED)?;
            if let Some(prov) = last_turn_prov {
                crate::write::set_policy_flag_on_tx(
                    tx,
                    prov.key,
                    prov.value,
                    chrono::Utc::now().timestamp_millis(),
                )?;
            }
            queued_session_turn_with_attachments_on_conn(tx, sid, Some(turn_id))?.ok_or_else(|| {
                DbError::Conflict {
                    code: "already_sent",
                    message: "Message is no longer queued".to_string(),
                }
            })
        })
    }

    pub fn change_queued_owner_turn_checked(
        &self,
        sid: &str,
        turn_id: &str,
        replacement: Option<&str>,
        is_owner: bool,
    ) -> Result<(Vec<QueuedMessageRecord>, bool), DbError> {
        self.with_write_tx(|tx| {
            if !is_owner && replacement.is_some() {
                return Err(DbError::Forbidden {
                    code: "owner_required",
                    message: crate::held_queue::OWNER_REQUIRED_EDIT_MESSAGE.to_string(),
                });
            }
            let (item_id, mut item, is_held) = crate::held_queue::queued_owner_item_checked_on_tx(
                tx,
                sid,
                turn_id,
                is_owner,
                replacement.is_none(),
            )?;
            let mid = queued_owner_message_id(turn_id);
            let mut removed_barrier = false;
            let now = now_iso();
            if let Some(text) = replacement {
                mid_turn::ensure_editable(tx, sid, &mid)?;
                let bound: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM desk_flags WHERE key = ?1",
                        [home_bound_turn_flag_key(sid, turn_id)],
                        |row| row.get(0),
                    )
                    .optional()?;
                if bound.is_some() {
                    return Err(DbError::Conflict {
                        code: "bound_turn_immutable",
                        message: "Bound queued turn text cannot be edited".to_string(),
                    });
                }
                let has_attachments = item.pointer("/input/attachments").and_then(Value::as_array)
                    .is_some_and(|files| !files.is_empty());
                if (text.trim().is_empty() && !has_attachments) || text.encode_utf16().count() > 200_000 {
                    return Err(DbError::InvalidInput {
                        code: "invalid_message",
                        message: "Provide valid queued message text".to_string(),
                    });
                }
                item["input"]["text"] = json!(text);
                append_event_on_conn(tx, Some(sid), "message.edited",
                    &json!({"sessionId":sid,"messageId":queued_owner_message_id(turn_id),"text":text,"at":now}))?;
            } else {
                tx.execute(
                    "UPDATE turns SET status = 'interrupted', completed_at = ?3, stop_reason = ?4,
                     held_state = NULL, held_reason = NULL, delivery_state = NULL
                     WHERE session_id = ?1 AND id = ?2 AND status = 'queued'",
                    params![sid, turn_id, now, TURN_STOP_REASON_USER_STOP],
                )?;
                let was_unsure = mid_turn::release(tx, sid, &mid, true)?;
                if !was_unsure {
                    crate::held_queue::recompute_session_status_after_remove_on_tx(tx, sid, &now)?;
                }
                removed_barrier = is_held || was_unsure;
                crate::held_queue::resolve_held_inbox_if_empty_on_tx(tx, sid, &now)?;
                item["input"] = json!({"text":"","attachments":[],"origin":"owner"});
                if let Some(fields) = item.as_object_mut() {
                    fields.remove(crate::material_refs::MATERIAL_REF_KEY);
                }
                item["status"] = json!("cancelled");
                tx.execute(
                    "UPDATE artifacts SET thread_id = NULL, item_id = NULL
                     WHERE session_id = ?1 AND item_id = ?2",
                    params![sid, item_id],
                )?;
                record_turn_dequeue(tx, sid, turn_id, "deleted")?;
                clear_home_bound_turn_flag_on_tx(tx, sid, turn_id)?;
            }
            tx.execute(
                "UPDATE items SET data = ?4, updated_at = ?5, status = json_extract(?4, '$.status')
                 WHERE session_id = ?1 AND turn_id = ?2 AND id = ?3",
                params![sid, turn_id, item_id, serde_json::to_string(&item)?, now],
            )?;
            sync_item_search_by_id_on_conn(tx, sid, &item_id)?;
            Ok((load_queued_messages_on_conn(tx, sid)?, removed_barrier))
        })
    }
}

const SESSION_OPEN_INBOX_EXISTS_SQL: &str = "\
    EXISTS ( \
        SELECT 1 FROM inbox_items \
        WHERE inbox_items.session_id = sessions.id \
          AND (inbox_items.status = 'open' \
               OR (inbox_items.resolved_at IS NULL \
                   AND inbox_items.status NOT IN ('resolved', 'dismissed'))) \
    )";

const SESSION_NO_OPEN_WORK_BASE_SQL: &str = "\
    archived_at IS NULL \
    AND NOT EXISTS (SELECT 1 FROM turns WHERE turns.session_id = sessions.id) \
    AND NOT EXISTS (SELECT 1 FROM items WHERE items.session_id = sessions.id) \
    AND NOT EXISTS ( \
        SELECT 1 FROM inbox_items \
        WHERE inbox_items.session_id = sessions.id \
          AND (inbox_items.status = 'open' \
               OR (inbox_items.resolved_at IS NULL \
                   AND inbox_items.status NOT IN ('resolved', 'dismissed'))) \
    )";

const SESSION_NO_HELD_QUEUED_MESSAGE_SQL: &str = "\
    AND NOT EXISTS ( \
        SELECT 1 FROM queued_messages \
        WHERE queued_messages.session_id = sessions.id \
          AND queued_messages.held_state = 'held' \
    )";

/// Repairs non-archived sessions stuck in `"waiting"` without active turns or open inbox items.
pub fn repair_empty_waiting_sessions_on_conn(conn: &Connection) -> Result<usize, rusqlite::Error> {
    let sql = format!(
        "UPDATE sessions SET status = 'idle' \
         WHERE status = 'waiting' \
           AND archived_at IS NULL \
           AND NOT EXISTS ( \
               SELECT 1 FROM turns \
               WHERE turns.session_id = sessions.id \
                 AND turns.status IN ('running', 'starting', 'queued') \
           ) \
           AND NOT {SESSION_OPEN_INBOX_EXISTS_SQL}"
    );
    conn.execute(&sql, [])
}

pub(crate) const SERVER_RESTARTED_ERROR: &str =
    r#"{"code":"server_restarted","message":"The server stopped before this turn finished."}"#;

/// Transitions orphaned `'running'`/`'starting'` turns to `'interrupted'` and active sessions to `'idle'` on startup.
pub fn repair_orphaned_running_turns_on_conn(conn: &Connection) -> Result<usize, DbError> {
    let (has_stop_reason, has_held_state, has_delivery_state) = {
        let mut stmt = conn.prepare("PRAGMA table_info(turns)")?;
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        (
            cols.iter().any(|col| col == "stop_reason"),
            cols.iter().any(|col| col == "held_state"),
            cols.iter().any(|col| col == "delivery_state")
                && conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('queued_messages') WHERE name = 'delivery_state')",
                    [], |row| row.get::<_, bool>(0),
                )?,
        )
    };
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let now = now_iso();
    let cut_turns = crate::restart_continue::cut_turns_on_conn(&tx);
    let turns_changed =
        if has_stop_reason {
            tx.execute(
            "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?1), \
             error = CASE WHEN stop_reason IS NULL THEN COALESCE(error, ?2) ELSE error END, \
             stop_reason = COALESCE(stop_reason, ?3) \
             WHERE status IN ('running', 'starting')",
            params![&now, SERVER_RESTARTED_ERROR, TURN_STOP_REASON_SERVER_RESTART],
        )?
        } else {
            tx.execute(
            "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?1), \
             error = COALESCE(error, ?2) \
             WHERE status IN ('running', 'starting')",
            params![&now, SERVER_RESTARTED_ERROR],
        )?
        };
    let sessions_changed = if has_held_state && has_delivery_state {
        let mut stmt = tx.prepare(
            "SELECT id FROM sessions WHERE archived_at IS NULL AND status IN ('running', 'starting')"
        )?;
        let ids = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for sid in &ids {
            crate::held_queue::recompute_session_status_after_remove_on_tx(&tx, sid, &now)?;
        }
        ids.len()
    } else {
        tx.execute(
            "UPDATE sessions SET \
             status = CASE \
                 WHEN EXISTS ( \
                     SELECT 1 FROM turns \
                     WHERE turns.session_id = sessions.id AND turns.status = 'queued' \
                 ) THEN 'queued' \
                 ELSE 'idle' \
             END, \
             updated_at = ?1 \
             WHERE archived_at IS NULL AND status IN ('running', 'starting')",
            [&now],
        )?
    };
    finalize_aborted_subagents_on_conn(&tx, None, &now)?;
    af_desk_db_sessions::pm_swarm::work::clear_all_work_request_turn_flags_on_conn(&tx)?;
    crate::restart_continue::reserve_cut_turns_on_tx(&tx, &cut_turns, &now);
    tx.commit()?;
    Ok(turns_changed + sessions_changed)
}

/// Archives duplicate empty non-archived `pm`/`orchestrator` sessions, keeping the newest active one per scope.
pub fn repair_duplicate_empty_role_sessions_on_conn(
    conn: &Connection,
) -> Result<usize, rusqlite::Error> {
    let mut group_stmt = conn.prepare(
        "SELECT role, project_id FROM sessions \
         WHERE role IN ('pm', 'orchestrator') AND archived_at IS NULL \
         GROUP BY role, project_id HAVING COUNT(*) > 1",
    )?;
    let groups: Vec<(String, Option<String>)> = group_stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(group_stmt);

    let has_qm_held_state = {
        let mut stmt = conn.prepare("PRAGMA table_info(queued_messages)")?;
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        cols.iter().any(|col| col == "held_state")
    };
    let held_guard = if has_qm_held_state {
        SESSION_NO_HELD_QUEUED_MESSAGE_SQL
    } else {
        ""
    };
    let has_sessions_pinned_at = {
        let mut stmt = conn.prepare("PRAGMA table_info(sessions)")?;
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        cols.iter().any(|col| col == "pinned_at")
    };
    let clear_pinned_sql = if has_sessions_pinned_at {
        ", pinned_at = NULL"
    } else {
        ""
    };
    let now = now_iso();
    let mut archived_count = 0usize;
    let update_sql = format!(
        "UPDATE sessions SET archived_at = ?2, ended_at = COALESCE(ended_at, ?2), \
         status = 'archived'{clear_pinned_sql}, updated_at = ?2 WHERE id = ?1 AND {SESSION_NO_OPEN_WORK_BASE_SQL} {held_guard}"
    );
    let mut update_stmt = conn.prepare(&update_sql)?;
    let member_held_guard = if has_qm_held_state {
        "OR EXISTS (SELECT 1 FROM queued_messages WHERE queued_messages.session_id = sessions.id AND queued_messages.held_state = 'held')"
    } else {
        ""
    };
    let member_sql = format!(
        "SELECT id FROM sessions \
         WHERE role = ?1 AND ((?2 IS NULL AND project_id IS NULL) OR project_id = ?2) \
           AND archived_at IS NULL \
         ORDER BY \
           (CASE WHEN EXISTS (SELECT 1 FROM turns WHERE turns.session_id = sessions.id) \
                      OR EXISTS (SELECT 1 FROM items WHERE items.session_id = sessions.id) \
                      {member_held_guard} \
                      OR EXISTS (SELECT 1 FROM inbox_items WHERE inbox_items.session_id = sessions.id AND inbox_items.status = 'open') \
                 THEN 1 ELSE 0 END) DESC, \
           created_at DESC, id DESC"
    );
    let mut member_stmt = conn.prepare(&member_sql)?;
    for (role, project_id) in groups {
        let ids: Vec<String> = member_stmt
            .query_map(params![role, project_id], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for dup_id in ids.into_iter().skip(1) {
            let changed = update_stmt.execute(params![dup_id, now])?;
            if changed > 0 {
                archived_count += changed;
                if let Ok(updated) = get_session_on_conn(conn, &dup_id)
                    && let Ok(updated_val) = serialize_session_record_value(&updated)
                {
                    let _ = append_event_on_conn(
                        conn,
                        Some(&dup_id),
                        "session.updated",
                        &json!({ "session": updated_val, "archived": true }),
                    );
                }
            }
        }
    }
    Ok(archived_count)
}

fn active_role_session_id_on_conn(
    conn: &Connection,
    role: &str,
    project_id: Option<&str>,
) -> Result<Option<String>, rusqlite::Error> {
    Ok(open_role_session_ids_newest_first(conn, role, project_id)?
        .into_iter()
        .next())
}

fn extract_initial_prompt_text(input: &Value) -> Option<&str> {
    input
        .get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| input.get("text"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn derive_first_line_title(text: &str) -> Option<String> {
    let first_line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let truncated = crate::validation::truncate_utf8_chars(first_line, 72).trim_end();
    (!truncated.is_empty()).then(|| truncated.to_string())
}

pub fn extract_message_text(body: &Value) -> String {
    body.get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| body.get("text"))
        .or_else(|| body.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn retain_queued_files(patch: &mut Value, existing: &Value) {
    if let Some(fields) = patch.as_object_mut() {
        for key in ["attachments", crate::material_refs::MATERIAL_REF_KEY] {
            if let Some(kept) = existing.get(key) {
                fields.entry(key).or_insert_with(|| kept.clone());
            }
        }
    }
}

pub fn extract_message_attachments(body: &Value) -> Vec<Value> {
    body.get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub const RESERVED_PR_FEEDBACK_FIX_PREFIX: &str = "pr-feedback-fix:";
pub const RESERVED_SIDE_CHAT_DELIVER_PREFIX: &str = "side-chat-deliver:";

pub fn is_reserved_side_chat_deliver_id(raw: &str) -> bool {
    raw.trim()
        .to_ascii_lowercase()
        .starts_with(RESERVED_SIDE_CHAT_DELIVER_PREFIX)
}

pub fn is_reserved_client_message_id(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with(RESERVED_PR_FEEDBACK_FIX_PREFIX)
        || lower.starts_with(RESERVED_SIDE_CHAT_DELIVER_PREFIX)
}

pub fn reject_reserved_client_message_id(body: &Value) -> Result<(), DbError> {
    for raw in [
        body.get("clientMessageId"),
        body.get("client_message_id"),
        body.get("input").and_then(|v| v.get("clientMessageId")),
        body.get("input").and_then(|v| v.get("client_message_id")),
    ]
    .into_iter()
    .flatten()
    {
        if let Value::String(s) = raw
            && is_reserved_client_message_id(s)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_client_message_id",
                message: "clientMessageId uses a reserved server prefix".to_string(),
            });
        }
    }
    Ok(())
}

pub(crate) fn extract_client_message_id(body: &Value) -> Result<Option<String>, DbError> {
    let Some(raw) = body
        .get("clientMessageId")
        .or_else(|| body.get("client_message_id"))
        .or_else(|| body.get("input").and_then(|v| v.get("clientMessageId")))
        .or_else(|| body.get("input").and_then(|v| v.get("client_message_id")))
    else {
        return Ok(None);
    };
    match raw {
        Value::Null => Ok(None),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.len() > 256 {
                return Err(DbError::InvalidInput {
                    code: "invalid_client_message_id",
                    message: "clientMessageId must be at most 256 characters".to_string(),
                });
            }
            Ok(Some(trimmed.to_string()))
        }
        _ => Err(DbError::InvalidInput {
            code: "invalid_client_message_id",
            message: "clientMessageId must be a string".to_string(),
        }),
    }
}

pub(crate) struct ExistingClientMessageTurn {
    pub(crate) item_id: String,
    pub(crate) thread_id: String,
    pub(crate) turn_id: String,
    pub(crate) status: String,
    pub(crate) data_raw: String,
}

pub(crate) fn find_turn_by_client_message_id_on_conn(
    tx: &Connection,
    session_id: &str,
    client_message_id: &str,
) -> Result<Option<ExistingClientMessageTurn>, DbError> {
    tx.query_row(
        "SELECT i.id, i.thread_id, i.turn_id, COALESCE(t.status, 'completed'), i.data \
         FROM items i \
         LEFT JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id \
         WHERE i.session_id = ?1 \
           AND i.kind = 'user_message' \
           AND json_extract(i.data, '$.clientMessageId') = ?2 \
         ORDER BY i.position ASC, i.rowid ASC \
         LIMIT 1",
        params![session_id, client_message_id],
        |r| {
            Ok(ExistingClientMessageTurn {
                item_id: r.get(0)?,
                thread_id: r.get(1)?,
                turn_id: r.get(2)?,
                status: r.get(3)?,
                data_raw: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

pub use af_desk_db_sessions::session_read::normalize_forked_from_value;

fn apply_session_compaction_fields(
    map: &mut serde_json::Map<String, Value>,
    input: &Value,
) -> Result<(), DbError> {
    let raw_threshold = input
        .get("autoCompactThresholdPercent")
        .or_else(|| input.get("compactionThresholdPercent"));
    let raw_mode = input.get("autoCompactMode");
    let validated_threshold: Option<Option<u8>> = if let Some(val) = raw_threshold {
        if val.is_null() {
            Some(None)
        } else {
            let Some(pct) = val.as_i64().filter(|v| (1..=100).contains(v)) else {
                return Err(DbError::InvalidInput {
                    code: "invalid_compaction_threshold",
                    message:
                        "autoCompactThresholdPercent must be an integer between 1 and 100 or null"
                            .to_string(),
                });
            };
            Some(Some(pct as u8))
        }
    } else {
        None
    };
    let validated_mode: Option<Option<&'static str>> = if let Some(val) = raw_mode {
        if val.is_null() {
            Some(None)
        } else {
            match val.as_str().map(str::trim) {
                Some("inherit") => Some(Some("inherit")),
                Some("provider") => Some(Some("provider")),
                Some("custom") => Some(Some("custom")),
                _ => {
                    return Err(DbError::InvalidInput {
                        code: "invalid_compaction_threshold",
                        message:
                            "autoCompactMode must be one of inherit, provider, custom, or null"
                                .to_string(),
                    });
                }
            }
        }
    } else {
        None
    };
    if matches!(
        validated_mode,
        Some(Some("provider") | Some("inherit") | None)
    ) && matches!(validated_threshold, Some(Some(_)))
    {
        return Err(DbError::InvalidInput {
            code: "invalid_compaction_threshold",
            message: "autoCompactThresholdPercent cannot be set unless autoCompactMode is custom or omitted".to_string(),
        });
    }
    if matches!(validated_mode, Some(Some("custom"))) && matches!(validated_threshold, Some(None)) {
        return Err(DbError::InvalidInput {
            code: "invalid_compaction_threshold",
            message:
                "autoCompactMode \"custom\" requires autoCompactThresholdPercent between 1 and 100"
                    .to_string(),
        });
    }
    if let Some(mode_opt) = validated_mode {
        match mode_opt {
            Some("provider") => {
                map.insert(
                    "autoCompactMode".to_string(),
                    Value::String("provider".to_string()),
                );
                map.remove("autoCompactThresholdPercent");
            }
            Some("inherit") | None => {
                map.remove("autoCompactMode");
                map.remove("autoCompactThresholdPercent");
            }
            Some("custom") => {
                map.insert(
                    "autoCompactMode".to_string(),
                    Value::String("custom".to_string()),
                );
            }
            _ => {}
        }
    }
    if let Some(pct_opt) = validated_threshold {
        match pct_opt {
            Some(pct) => {
                map.insert(
                    "autoCompactMode".to_string(),
                    Value::String("custom".to_string()),
                );
                map.insert("autoCompactThresholdPercent".to_string(), json!(pct));
            }
            None => {
                map.remove("autoCompactThresholdPercent");
                if map.get("autoCompactMode").and_then(Value::as_str) != Some("provider") {
                    map.remove("autoCompactMode");
                }
            }
        }
    }
    if map.get("autoCompactMode").and_then(Value::as_str) == Some("custom") {
        let has_valid_pct = map
            .get("autoCompactThresholdPercent")
            .and_then(Value::as_i64)
            .is_some_and(|v| (1..=100).contains(&v));
        if !has_valid_pct {
            return Err(DbError::InvalidInput {
                code: "invalid_compaction_threshold",
                message:
                    "autoCompactMode \"custom\" requires autoCompactThresholdPercent between 1 and 100"
                        .to_string(),
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct SessionGitRefs<'a> {
    pub branch: Option<&'a str>,
    pub base_branch: Option<&'a str>,
}

fn normalize_git_ref_field(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn has_git_dir_ancestor(dir: &Path) -> bool {
    dir.ancestors()
        .any(|ancestor| ancestor.join(".git").exists())
}

const GIT_ENV_STRIP_KEYS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
];

fn run_isolated_git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(dir)
        .stdin(std::process::Stdio::null())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    for key in GIT_ENV_STRIP_KEYS {
        cmd.env_remove(key);
    }
    let out = cmd
        .arg("-c")
        .arg("core.fsmonitor=false")
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn inspect_git_branch_or_head(dir: &Path) -> Option<String> {
    if !dir.is_dir() || !has_git_dir_ancestor(dir) {
        return None;
    }
    if let Some(branch) = run_isolated_git_stdout(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        && branch != "HEAD"
    {
        return Some(branch);
    }
    run_isolated_git_stdout(dir, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
}

pub(crate) fn create_session_on_conn(
    tx: &Connection,
    input: &Value,
    initiator: UsageInitiatorKind,
) -> Result<(SessionRecord, i64), DbError> {
    create_session_on_conn_with_data_dir(tx, input, None, initiator)
}

pub(crate) fn create_session_on_conn_with_data_dir(
    tx: &Connection,
    input: &Value,
    data_dir: Option<&Path>,
    initiator: UsageInitiatorKind,
) -> Result<(SessionRecord, i64), DbError> {
    create_session_on_conn_with_git_refs(
        tx,
        input,
        data_dir,
        &SessionGitRefs::default(),
        initiator,
        None,
    )
}

fn create_session_on_conn_with_git_refs(
    tx: &Connection,
    input: &Value,
    data_dir: Option<&Path>,
    git_refs: &SessionGitRefs<'_>,
    initiator: UsageInitiatorKind,
    created: Option<&CreatedWorktree>,
) -> Result<(SessionRecord, i64), DbError> {
    let id = match input
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(raw) if raw.encode_utf16().count() > 200 => {
            return Err(DbError::InvalidInput {
                code: "invalid_session_id",
                message: "Session id must be 200 UTF-16 code units or fewer".to_string(),
            });
        }
        Some(raw) => raw.to_string(),
        None => new_uuid(),
    };
    let raw_start_meta = input.get("startMeta").or_else(|| input.get("start_meta"));
    let parsed_session_mode = parse_create_session_mode(input, raw_start_meta)?;
    let parsed_lens = parse_create_everyday_lens(input, raw_start_meta)?;
    let is_everyday = parsed_session_mode.is_some_and(SessionModeKind::is_everyday);
    if !is_everyday && parsed_lens.is_some() {
        return Err(DbError::InvalidInput {
            code: "invalid_session_mode",
            message: "lens is only supported for everyday session modes (general, ideation, doc)"
                .to_string(),
        });
    }

    let project_id = input
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if is_everyday && project_id.is_some() {
        return Err(DbError::InvalidInput {
            code: "invalid_session_mode",
            message: "Everyday sessions must not bind a repository project (set projectId to null)"
                .to_string(),
        });
    }
    let default_role = if is_everyday {
        "agent"
    } else if project_id.is_some() {
        "pm"
    } else {
        "worker"
    };
    let role = match input.get("role") {
        None | Some(Value::Null) => default_role.to_string(),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                default_role.to_string()
            } else if is_everyday && !trimmed.eq_ignore_ascii_case("agent") {
                return Err(DbError::InvalidInput {
                    code: "invalid_session_mode",
                    message: "Everyday session modes are only supported for agent sessions"
                        .to_string(),
                });
            } else if is_everyday {
                "agent".to_string()
            } else {
                let wire = crate::models::validate_session_role(trimmed)?;
                wire.as_str().to_string()
            }
        }
        Some(_) if is_everyday => {
            return Err(DbError::InvalidInput {
                code: "invalid_session_mode",
                message: "Everyday session modes are only supported for agent sessions".to_string(),
            });
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_session_role",
                message: "Unsupported session role".to_string(),
            });
        }
    };
    let parent_session_id = input
        .get("parentSessionId")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let raw_started_by = input.get("startedBy").unwrap_or(&Value::Null);
    validate_started_by_input(raw_started_by)?;
    let started_by = serde_json::to_string(&normalize_started_by_value(raw_started_by))?;
    let purpose = input
        .get("purpose")
        .or_else(|| input.get("prompt"))
        .or_else(|| input.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("Session")
        .to_string();
    let work_key = input
        .get("workKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("session:{id}"));
    let scope = match input.get("scope") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => serde_json::to_string(v)?,
        _ => serde_json::to_string(&json!({ "projectId": project_id }))?,
    };
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| extract_initial_prompt_text(input).and_then(derive_first_line_title));
    let provider = input
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || {
                Ok(crate::settings::resolve_default_provider_for_kind(
                    crate::settings::DefaultProviderKind::Bot,
                    &crate::settings::default_settings_json(),
                ))
            },
            new_session_provider_id,
        )?;
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let effort = input
        .get("effort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let service_tier = input
        .get("serviceTier")
        .or_else(|| input.get("service_tier"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && !matches!(s.as_str(), "standard" | "default"));
    let is_pm_role = role.trim().eq_ignore_ascii_case("pm");
    let unattended = crate::settings::is_unattended_session_input(input);
    let explicit_autonomy =
        crate::settings::normalize_autonomy_level(input.get("autonomy").and_then(Value::as_str));
    let fallback_autonomy = if is_pm_role {
        "read_only"
    } else if unattended {
        "supervised"
    } else {
        "auto"
    };
    let autonomy = explicit_autonomy.unwrap_or(fallback_autonomy).to_string();
    let incoming_explicit = raw_start_meta
        .and_then(|m| m.get("autonomyExplicit"))
        .and_then(Value::as_bool);
    let mut start_meta_val = if incoming_explicit.is_none() && explicit_autonomy.is_some() {
        Some(crate::settings::with_autonomy_explicit_meta(
            raw_start_meta,
            true,
        ))
    } else {
        raw_start_meta.filter(|v| !v.is_null()).cloned()
    };
    let has_top_mode = input.get("sessionMode").is_some() || input.get("session_mode").is_some();
    let has_top_lens = input.get("lens").is_some();
    let raw_mode_present = raw_session_mode_value(input, raw_start_meta).is_some();
    let raw_lens_present = raw_everyday_lens_value(input, raw_start_meta).is_some();
    if parsed_session_mode.is_some()
        || parsed_lens.is_some()
        || has_top_mode
        || has_top_lens
        || raw_mode_present
        || raw_lens_present
    {
        let mut map = start_meta_val
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        for key in ["sessionMode", "session_mode", "lens"] {
            map.remove(key);
        }
        if let Some(Value::Object(inner)) = map.get_mut("meta") {
            for key in ["sessionMode", "session_mode", "lens"] {
                inner.remove(key);
            }
        }
        if let Some(mode) = parsed_session_mode {
            map.insert(
                "sessionMode".to_string(),
                Value::String(mode.as_wire_str().to_string()),
            );
        }
        if let Some(lens) = parsed_lens {
            map.insert(
                "lens".to_string(),
                Value::String(lens.as_wire_str().to_string()),
            );
        }
        start_meta_val = (!map.is_empty()).then_some(Value::Object(map));
    }
    let start_meta_has_compaction = start_meta_val
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|m| {
            m.contains_key("autoCompactThresholdPercent")
                || m.contains_key("compactionThresholdPercent")
                || m.contains_key("autoCompactMode")
        });
    let input_has_compaction = input.get("autoCompactThresholdPercent").is_some()
        || input.get("compactionThresholdPercent").is_some()
        || input.get("autoCompactMode").is_some();
    if start_meta_has_compaction || input_has_compaction {
        let mut map = start_meta_val
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        if start_meta_has_compaction {
            let meta_snapshot = Value::Object(map.clone());
            map.remove("autoCompactThresholdPercent");
            map.remove("compactionThresholdPercent");
            map.remove("autoCompactMode");
            apply_session_compaction_fields(&mut map, &meta_snapshot)?;
        }
        if input_has_compaction {
            apply_session_compaction_fields(&mut map, input)?;
        }
        start_meta_val = (!map.is_empty()).then_some(Value::Object(map));
    }
    let start_meta_json = start_meta_val
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let initiator_kind = initiator;
    let status = input
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("idle")
        .to_string();
    let requested_worktree = if is_pm_role {
        None
    } else {
        input
            .get("worktreePath")
            .or_else(|| input.get("worktree_path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };
    if is_everyday {
        if requested_worktree.is_some() {
            return Err(DbError::InvalidInput {
                code: "invalid_session_mode",
                message: "Git worktrees are not supported in everyday session mode".to_string(),
            });
        }
        if let Some(ws) = input.get("workspace").and_then(Value::as_object) {
            let ws_mode_invalid = ws
                .get("mode")
                .filter(|v| !v.is_null())
                .is_some_and(|v| v.as_str().map(str::trim) != Some("none"));
            let ws_path_present = ws.get("path").is_some_and(|v| !v.is_null());
            if ws_mode_invalid || ws_path_present {
                return Err(DbError::InvalidInput {
                    code: "invalid_session_mode",
                    message:
                        "Custom workspace paths or modes are not supported in everyday session mode"
                            .to_string(),
                });
            }
        }
        if input.get("untilChecksPass") == Some(&Value::Bool(true)) {
            return Err(DbError::InvalidInput {
                code: "invalid_session_mode",
                message: "Project checks are not supported in everyday session mode".to_string(),
            });
        }
    }
    let requested_cwd = input.get("cwd").and_then(Value::as_str).unwrap_or("");
    let needs_project_path_lookup =
        requested_worktree.is_none() && (is_placeholder_session_cwd(requested_cwd) || is_pm_role);
    let project_path = match (needs_project_path_lookup, project_id.as_deref()) {
        (true, Some(pid)) => tx
            .query_row(
                "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                params![pid],
                |r| r.get::<_, String>(0),
            )
            .optional()?,
        _ => None,
    };
    let cwd = if is_pm_role {
        let points_to_placeholder_or_project = is_placeholder_session_cwd(requested_cwd)
            || project_path
                .as_deref()
                .is_some_and(|pp| project_path_covers_cwd(pp, requested_cwd));
        if points_to_placeholder_or_project {
            match (data_dir, project_id.as_deref()) {
                (Some(dir), Some(pid)) => resolve_leader_project_workspace_path(dir, pid)
                    .display()
                    .to_string(),
                _ => ".".to_string(),
            }
        } else {
            resolve_session_cwd_from_project(None, requested_cwd, None)
        }
    } else {
        resolve_session_cwd_from_project(
            requested_worktree.as_deref(),
            requested_cwd,
            project_path.as_deref(),
        )
    };
    let plan_mode = input
        .get("planMode")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let forked_from = input
        .get("forkedFrom")
        .and_then(normalize_forked_from_value)
        .and_then(|v| json_text(Some(&v)));
    let account_id = input
        .get("accountId")
        .or_else(|| input.get("account_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let issue_json = json_text(input.get("issue"));

    let root_thread_id = input
        .get("rootThreadId")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    let branch = if is_everyday || is_pm_role || role.eq_ignore_ascii_case("orchestrator") {
        None
    } else {
        normalize_git_ref_field(git_refs.branch)
    };
    let base_branch = if is_everyday || is_pm_role || role.eq_ignore_ascii_case("orchestrator") {
        None
    } else {
        normalize_git_ref_field(git_refs.base_branch)
    };
    let now = now_iso();
    let workspace = requested_worktree.as_deref().unwrap_or(&cwd);
    ensure_paths_not_retiring(&[workspace, &cwd])?;
    let (worktree_origin, _recorded_fp) = record_worktree_identity_on_conn(
        tx,
        &SessionWorktreeBinding {
            session_id: &id,
            project_id: project_id.as_deref(),
            requested_worktree: requested_worktree.as_deref(),
            path: workspace,
        },
        forked_from.as_deref(),
        &now,
        created,
    )?;

    tx.execute(
        "INSERT INTO sessions (id, project_id, role, parent_session_id, started_by, \
         purpose, work_key, scope, title, provider, model, effort, autonomy, status, \
         cwd, worktree_path, branch, base_branch, root_thread_id, created_at, updated_at, plan_mode, forked_from, account_id, issue, start_meta, initiator_kind, worktree_origin, service_tier) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)",
        params![
            id,
            project_id,
            role,
            parent_session_id,
            started_by,
            purpose,
            work_key,
            scope,
            title,
            provider,
            model,
            effort,
            autonomy,
            status,
            cwd,
            requested_worktree,
            branch,
            base_branch,
            root_thread_id,
            now,
            i64::from(plan_mode),
            forked_from,
            account_id,
            issue_json,
            start_meta_json,
            initiator_kind.as_str(),
            worktree_origin.as_str(),
            service_tier
        ],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
        params![id, root_thread_id, now],
    )?;
    let created = crate::completion_checks::start_session_checks_on_conn(
        tx,
        get_session_on_conn(tx, &id)?,
        input,
    )?;
    let created_val = serialize_session_record_value(&created)?;
    let seq = append_event_on_conn(
        tx,
        Some(&id),
        "session.created",
        &json!({ "session": created_val }),
    )?;
    Ok((created, seq))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkSourceCutoff {
    pub source_session_id: String,
    pub max_item_position: i64,
    #[serde(default)]
    pub turn_ids: Vec<String>,
}

pub struct ForkWorktreeCreateRequest<'a> {
    pub input: &'a Value,
    pub source_session_id: &'a str,
    pub record_source_cutoff: bool,
    pub branch: Option<&'a str>,
    pub base_branch: Option<&'a str>,
    pub initiator: UsageInitiatorKind,
    pub created: &'a CreatedWorktree,
}

fn record_fork_cutoff_on_tx(
    tx: &Connection,
    source_session_id: &str,
    child_session_id: &str,
) -> Result<(), DbError> {
    let max_pos: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position), 0) FROM items WHERE session_id = ?1",
        [source_session_id],
        |row| row.get(0),
    )?;
    let mut stmt = tx.prepare("SELECT id FROM turns WHERE session_id = ?1 ORDER BY rowid")?;
    let turn_ids: Vec<String> = stmt
        .query_map([source_session_id], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let key = format!("session_fork_cutoff:{child_session_id}");
    let value = json!({
        "sourceSessionId": source_session_id,
        "maxItemPosition": max_pos,
        "turnIds": turn_ids,
    })
    .to_string();
    let now = now_iso();
    tx.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now],
    )?;
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn mark_session_worktree_removed_on_conn(
    tx: &Connection,
    session_id: &str,
    now: &str,
) -> Result<SessionRecord, DbError> {
    let current = get_session_on_conn(tx, session_id)?;
    current.validate_wire_role()?;
    tx.execute(
        "UPDATE sessions SET worktree_removed_at = COALESCE(worktree_removed_at, ?2), \
         updated_at = ?2 WHERE id = ?1",
        params![session_id, now],
    )?;
    let updated = get_session_on_conn(tx, session_id)?;
    let updated_val = serialize_session_record_value(&updated)?;
    append_event_on_conn(
        tx,
        Some(session_id),
        "session.updated",
        &json!({ "session": updated_val }),
    )?;
    Ok(updated)
}

fn append_session_archived_on_conn(
    tx: &Connection,
    session: &SessionRecord,
) -> Result<i64, DbError> {
    let session_val = serialize_session_record_value(session)?;
    append_event_on_conn(
        tx,
        Some(&session.id),
        "session.archived",
        &json!({
            "sessionId": session.id,
            "projectId": session.project_id,
            "session": session_val,
        }),
    )
}

#[derive(Debug, Clone, Default)]
pub struct SessionPolicyMetaPatch {
    pub elevation_grant: Option<String>,
    pub blackbox: Option<bool>,
}

pub struct SessionTargetPatch<'a> {
    pub provider: &'a str,
    pub model: Option<&'a str>,
    pub account_id: Option<&'a str>,
}

impl DeskDb {
    fn resolve_public_session_git_branch(&self, input: &Value) -> Result<Option<String>, DbError> {
        let raw_start_meta = input.get("startMeta").or_else(|| input.get("start_meta"));
        let is_everyday = parse_create_session_mode(input, raw_start_meta)?
            .is_some_and(SessionModeKind::is_everyday);
        if is_everyday {
            return Ok(None);
        }
        let project_id = input
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let raw_role = input
            .get("role")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let effective_role = match raw_role {
            Some(r) => r,
            None if project_id.is_some() => "pm",
            None => "worker",
        };
        if effective_role.eq_ignore_ascii_case("pm")
            || effective_role.eq_ignore_ascii_case("orchestrator")
        {
            return Ok(None);
        }
        let requested_worktree = input
            .get("worktreePath")
            .or_else(|| input.get("worktree_path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let requested_cwd = input.get("cwd").and_then(Value::as_str).unwrap_or("");
        let project_path = if requested_worktree.is_none()
            && is_placeholder_session_cwd(requested_cwd)
            && let Some(pid) = project_id
        {
            let pid_owned = pid.to_string();
            self.with_conn(|conn| {
                conn.query_row(
                    "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                    params![pid_owned],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(DbError::from)
            })?
        } else {
            None
        };
        let effective_cwd = resolve_session_cwd_from_project(
            requested_worktree,
            requested_cwd,
            project_path.as_deref(),
        );
        if is_placeholder_session_cwd(&effective_cwd) {
            return Ok(None);
        }
        Ok(inspect_git_branch_or_head(Path::new(&effective_cwd)))
    }

    pub fn create_session(
        &self,
        input: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let detected_branch = self.resolve_public_session_git_branch(input)?;
        let git_refs = SessionGitRefs {
            branch: detected_branch.as_deref(),
            base_branch: None,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                create_session_on_conn_with_git_refs(
                    tx,
                    input,
                    data_dir.as_deref(),
                    &git_refs,
                    initiator,
                    None,
                )
            })
        })
    }

    pub fn create_derived_session(
        &self,
        input: &Value,
        branch: Option<&str>,
        base_branch: Option<&str>,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let git_refs = SessionGitRefs {
            branch,
            base_branch,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                create_session_on_conn_with_git_refs(
                    tx,
                    input,
                    data_dir.as_deref(),
                    &git_refs,
                    initiator,
                    None,
                )
            })
        })
    }

    pub fn create_derived_session_with_worktree(
        &self,
        input: &Value,
        branch: Option<&str>,
        base_branch: Option<&str>,
        initiator: UsageInitiatorKind,
        created: &CreatedWorktree,
    ) -> Result<(SessionRecord, i64), DbError> {
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let git_refs = SessionGitRefs {
            branch,
            base_branch,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                create_session_on_conn_with_git_refs(
                    tx,
                    input,
                    data_dir.as_deref(),
                    &git_refs,
                    initiator,
                    Some(created),
                )
            })
        })
    }

    pub fn create_fork_session_with_worktree(
        &self,
        req: &ForkWorktreeCreateRequest<'_>,
    ) -> Result<(SessionRecord, i64), DbError> {
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let git_refs = SessionGitRefs {
            branch: req.branch,
            base_branch: req.base_branch,
        };
        let src_id = req.source_session_id.to_string();
        let record_cutoff = req.record_source_cutoff;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (session, seq) = create_session_on_conn_with_git_refs(
                    tx,
                    req.input,
                    data_dir.as_deref(),
                    &git_refs,
                    req.initiator,
                    Some(req.created),
                )?;
                if record_cutoff {
                    record_fork_cutoff_on_tx(tx, &src_id, &session.id)?;
                }
                Ok((session, seq))
            })
        })
    }

    pub fn get_session_fork_cutoff(
        &self,
        child_session_id: &str,
    ) -> Result<Option<ForkSourceCutoff>, DbError> {
        let key = format!("session_fork_cutoff:{child_session_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1",
                    [key.as_str()],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(raw) = raw else {
                return Ok(None);
            };
            let parsed = serde_json::from_str::<ForkSourceCutoff>(&raw)?;
            Ok(Some(parsed))
        })
    }

    pub fn sync_session_branch(&self, id: &str, branch: &str) -> Result<(), DbError> {
        let Some(clean) = normalize_git_ref_field(Some(branch)) else {
            return Ok(());
        };
        let sid = id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE sessions SET branch = ?2, updated_at = ?3 WHERE id = ?1",
                    params![sid, clean, now],
                )?;
                Ok(())
            })
        })
    }

    pub fn update_session(&self, id: &str, patch: &Value) -> Result<(SessionRecord, i64), DbError> {
        self.update_session_with_policy_meta(id, patch, None)
    }

    pub fn update_session_with_policy_meta(
        &self,
        id: &str,
        patch: &Value,
        policy_meta: Option<&SessionPolicyMetaPatch>,
    ) -> Result<(SessionRecord, i64), DbError> {
        self.update_session_with_target_check(id, patch, policy_meta, |_| Ok(()))
    }

    pub fn update_session_with_target_check(
        &self,
        id: &str,
        patch: &Value,
        policy_meta: Option<&SessionPolicyMetaPatch>,
        check_target: impl FnOnce(&SessionTargetPatch<'_>) -> Result<(), DbError>,
    ) -> Result<(SessionRecord, i64), DbError> {
        let sid = id.to_string();
        let patch_clone = patch.clone();
        let policy_meta_owned = policy_meta.cloned();
        let now = now_iso();
        let seq = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = ensure_session_mutable(tx, &sid)?;
                match patch_clone.get("role") {
                    None | Some(Value::Null) => {}
                    Some(Value::String(raw)) if !raw.trim().is_empty() => {
                        crate::models::validate_session_role(raw)?;
                    }
                    Some(_) => {
                        return Err(DbError::InvalidInput {
                            code: "invalid_session_role",
                            message: "Unsupported session role".to_string(),
                        });
                    }
                }
                let title = patch_clone
                    .get("title")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.title);
                let status = patch_clone
                    .get("status")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or(current.status);
                let current_norm_provider = normalize_session_provider_id(&current.provider)
                    .unwrap_or_else(|| current.provider.clone());
                let (provider, provider_changed) = match patch_clone.get("provider") {
                    None | Some(Value::Null) => (current.provider, false),
                    Some(Value::String(raw)) => {
                        let norm = patched_session_provider_id(raw, &current.provider)?;
                        let changed = norm != current_norm_provider;
                        (norm, changed)
                    }
                    Some(_) => {
                        return Err(DbError::InvalidInput {
                            code: "unknown_provider",
                            message: "Field 'provider' must be a known provider ID string"
                                .to_string(),
                        });
                    }
                };
                let prev_account_id = current.account_id.clone();
                let account_id = patch_optional_nullable_text(
                    &patch_clone,
                    &["accountId", "account_id"],
                    current.account_id,
                    Some("invalid_account_id"),
                )?;
                let model =
                    patch_optional_nullable_text(&patch_clone, &["model"], current.model, None)?;
                check_target(&SessionTargetPatch {
                    provider: &provider,
                    model: model.as_deref(),
                    account_id: account_id.as_deref(),
                })?;
                let effort =
                    patch_optional_nullable_text(&patch_clone, &["effort"], current.effort, None)?;
                let service_tier = patch_optional_nullable_text(
                    &patch_clone,
                    &["serviceTier", "service_tier"],
                    current.service_tier,
                    Some("invalid_service_tier"),
                )?
                .map(|s| s.to_ascii_lowercase())
                .filter(|s| !matches!(s.as_str(), "standard" | "default"));
                let patched_autonomy = crate::settings::requested_autonomy(&patch_clone);
                let autonomy = patched_autonomy
                    .map(ToString::to_string)
                    .unwrap_or(current.autonomy);
                let patched_model_selection =
                    patch_clone.get("provider").is_some() || patch_clone.get("model").is_some();
                let patch_start_meta_grant = policy_meta_owned
                    .as_ref()
                    .and_then(|pm| pm.elevation_grant.as_deref());
                let patch_start_meta_blackbox = policy_meta_owned
                    .as_ref()
                    .and_then(|pm| pm.blackbox)
                    .filter(|bb| *bb);
                let compact_patch_present = patch_clone.get("autoCompactThresholdPercent").is_some()
                    || patch_clone.get("compactionThresholdPercent").is_some()
                    || patch_clone.get("autoCompactMode").is_some();
                let start_meta = if patched_autonomy.is_some()
                    || patched_model_selection
                    || patch_start_meta_grant.is_some()
                    || patch_start_meta_blackbox.is_some()
                    || compact_patch_present
                {
                    let mut meta = current
                        .start_meta
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
                    if patched_autonomy.is_some() {
                        meta = Some(crate::settings::with_autonomy_explicit_meta(
                            meta.as_ref(),
                            true,
                        ));
                    }
                    if patched_model_selection {
                        meta = Some(crate::settings::with_model_selection_explicit_meta(
                            meta.as_ref(),
                            true,
                        ));
                    }
                    if patch_start_meta_grant.is_some()
                        || patch_start_meta_blackbox.is_some()
                        || compact_patch_present
                    {
                        let mut map = meta
                            .and_then(|v| v.as_object().cloned())
                            .unwrap_or_default();
                        if let Some(grant) = patch_start_meta_grant {
                            map.insert(
                                "elevationGrant".to_string(),
                                Value::String(grant.to_string()),
                            );
                        }
                        if patch_start_meta_blackbox == Some(true) {
                            map.insert("blackbox".to_string(), Value::Bool(true));
                        }
                        if compact_patch_present {
                            apply_session_compaction_fields(&mut map, &patch_clone)?;
                        }
                        meta = Some(Value::Object(map));
                    }
                    meta.map(|val| serde_json::to_string(&val)).transpose()?
                } else {
                    current.start_meta
                };
                let progress = patch_clone
                    .get("progress")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(current.progress);
                let pinned_patch = match patch_clone.get("pinned") {
                    None => None,
                    Some(Value::Bool(val)) => Some(*val),
                    Some(_) => {
                        return Err(DbError::InvalidInput {
                            code: "invalid_pinned",
                            message: "Field 'pinned' must be a boolean".to_string(),
                        });
                    }
                };
                let resulting_is_archived =
                    is_session_archived_state(current.archived_at.as_deref(), &status);
                let pinned_at = if resulting_is_archived {
                    if pinned_patch == Some(true) {
                        return Err(DbError::Conflict {
                            code: "session_archived",
                            message: format!("Session {sid} is archived"),
                        });
                    }
                    None
                } else {
                    match pinned_patch {
                        Some(true) => current.pinned_at.or_else(|| Some(now.clone())),
                        Some(false) => None,
                        None => current.pinned_at,
                    }
                };
                let plan_mode = patch_clone
                    .get("planMode")
                    .and_then(Value::as_bool)
                    .unwrap_or(current.plan_mode);
                let account_changed = account_id != prev_account_id;
                let clear_resume = provider_changed || account_changed;
                let bump_updated_at = !is_pinned_only_patch(
                    &patch_clone,
                    policy_meta_owned.as_ref(),
                );
                tx.execute(
                    "UPDATE sessions SET title = ?2, status = ?3, provider = ?4, account_id = ?5, \
                     model = ?6, effort = ?7, autonomy = ?8, progress = ?9, plan_mode = ?10, \
                     resume_token = CASE WHEN ?11 != 0 THEN NULL ELSE resume_token END, \
                     start_meta = ?12, \
                     updated_at = CASE WHEN ?16 != 0 THEN ?13 ELSE updated_at END, \
                     pinned_at = ?14, service_tier = ?15 WHERE id = ?1",
                    params![
                        sid,
                        title,
                        status,
                        provider,
                        account_id,
                        model,
                        effort,
                        autonomy,
                        progress,
                        i64::from(plan_mode),
                        i64::from(clear_resume),
                        start_meta,
                        now,
                        pinned_at,
                        service_tier,
                        i64::from(bump_updated_at)
                    ],
                )?;
                if clear_resume {
                    let anchor_key = format!("session_resume_anchor:{sid}");
                    let account_key = format!("session_resume_account:{sid}");
                    let agy_identity_key = format!("agy_session_identity:{sid}");
                    let pm_iso_key = pm_delegation_isolation_flag_key(&sid);
                    let reseed_key = format!("session_account_reseed:{sid}");
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2, ?3, ?4)",
                        params![anchor_key, account_key, agy_identity_key, pm_iso_key],
                    )?;
                    if !provider_changed {
                        forget_session_login_on_conn(tx, &sid, &provider)?;
                    }
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, 'pending', ?2) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![reseed_key, now],
                    )?;
                }
                let updated = crate::completion_checks::store_session_checks_input_on_conn(
                    tx,
                    get_session_on_conn(tx, &sid)?,
                    &patch_clone,
                )?;
                let updated_val = serialize_session_record_value(&updated)?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )
            })
        })?;
        Ok((self.get_session(id)?, seq))
    }

    pub fn record_turn_compaction(
        &self,
        notice: &crate::turn_results::TurnNoticeInput<'_>,
        native: bool,
        context_tokens: Option<i64>,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let registration = crate::turn_results::record_turn_notice_on_tx(tx, notice)?;
                if registration.inserted && native {
                    record_session_compaction_event_on_tx(
                        tx,
                        notice.session_id,
                        false,
                        "compact_boundary",
                        "provider",
                        None,
                        context_tokens,
                    )?;
                }
                Ok(registration.inserted)
            })
        })
    }

    pub fn record_session_compaction_event(
        &self,
        session_id: &str,
        is_manual: bool,
        reason: &str,
        threshold_owner: &str,
        threshold_tokens: Option<i64>,
        context_tokens: Option<i64>,
    ) -> Result<SessionCompactionCounts, DbError> {
        let sid = session_id.trim().to_string();
        let reason_str = reason.trim().to_string();
        let owner_str = threshold_owner.trim().to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                record_session_compaction_event_on_tx(
                    tx,
                    &sid,
                    is_manual,
                    &reason_str,
                    &owner_str,
                    threshold_tokens,
                    context_tokens,
                )
            })
        })
    }

    pub fn has_session_manual_compact_handoff_pending(
        &self,
        session_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(read_session_compaction_counts_on_conn(conn, session_id)?.manual_handoff_pending)
        })
    }

    pub fn get_session_manual_compact_focus(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        Ok(self.get_session_manual_compact_focus_state(session_id)?.0)
    }

    pub fn get_session_manual_compact_focus_state(
        &self,
        session_id: &str,
    ) -> Result<(Option<String>, Option<u64>), DbError> {
        self.with_conn(|conn| {
            let counts = read_session_compaction_counts_on_conn(conn, session_id)?;
            if !counts.manual_handoff_pending {
                return Ok((None, None));
            }
            Ok((
                counts.manual_compact_focus,
                Some(counts.manual_compact_focus_gen),
            ))
        })
    }

    pub fn precheck_compact_focus(&self, session_id: &str, body: &Value) -> Result<(), DbError> {
        let sid = session_id.trim();
        self.with_conn(|conn| {
            let session = ensure_session_mutable_inner(conn, sid, false)?;
            if is_session_archived_state(session.archived_at.as_deref(), &session.status) {
                return Err(DbError::Conflict {
                    code: "session_archived",
                    message: format!("Session {sid} is archived"),
                });
            }
            let _ = extract_compact_focus(body)?;
            Ok(())
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn clear_session_manual_compact_handoff_pending(
        &self,
        session_id: &str,
    ) -> Result<bool, DbError> {
        let sid = session_id.trim().to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                clear_session_manual_compact_handoff_pending_on_tx(tx, &sid)
            })
        })
    }

    pub fn is_session_manual_compact_noop(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| is_manual_compact_noop_on_conn(conn, session_id))
    }

    pub fn record_bot_provider_compaction_event(
        &self,
        bot_id: &str,
        conversation_id: &str,
        turn_id: &str,
        is_routine: bool,
        reason: &str,
        context_tokens: Option<i64>,
    ) -> Result<(SessionCompactionCounts, bool), DbError> {
        let raw_bot_id = bot_id.trim().to_string();
        let conv_id = conversation_id.trim().to_string();
        let tid = turn_id.trim().to_string();
        let reason_str = reason.trim().to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let canonical_bot = canonical_bot_id_on_conn(tx, &raw_bot_id)?;
                let effective_conv = if conv_id.is_empty() {
                    crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                        tx,
                        &canonical_bot,
                    )?
                } else {
                    conv_id.clone()
                };
                let key = if is_routine {
                    bot_routine_compact_counts_key(&canonical_bot, &effective_conv)
                } else {
                    bot_conv_compact_counts_key(&canonical_bot, &effective_conv)
                };
                let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
                if !push_recorded_provider_turn_id(&mut counts, &tid) {
                    return Ok((counts, false));
                }
                counts.auto_compact_count = counts.auto_compact_count.saturating_add(1);
                counts.provider_compact_count = counts.provider_compact_count.saturating_add(1);
                counts.last_reason = (!reason_str.is_empty()).then_some(reason_str.clone());
                counts.last_threshold_owner = Some("provider".to_string());
                counts.last_context_tokens = context_tokens;
                write_compaction_counts_by_key_on_conn(tx, &key, &counts, now_ms)?;
                Ok((counts, true))
            })
        })
    }

    pub fn record_session_provider_compaction_event_dedup(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        context_tokens: Option<i64>,
    ) -> Result<(SessionCompactionCounts, bool), DbError> {
        let sid = session_id.trim().to_string();
        let tid = turn_id.trim().to_string();
        let reason_str = reason.trim().to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let key = format!("session_compact_counts:{sid}");
                let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
                if !push_recorded_provider_turn_id(&mut counts, &tid) {
                    return Ok((counts, false));
                }
                counts.auto_compact_count = counts.auto_compact_count.saturating_add(1);
                counts.provider_compact_count = counts.provider_compact_count.saturating_add(1);
                counts.last_reason = (!reason_str.is_empty()).then_some(reason_str.clone());
                counts.last_threshold_owner = Some("provider".to_string());
                counts.last_context_tokens = context_tokens;
                write_compaction_counts_by_key_on_conn(tx, &key, &counts, now_ms)?;
                Ok((counts, true))
            })
        })
    }

    pub fn set_session_archived(
        &self,
        id: &str,
        archived: bool,
    ) -> Result<(SessionRecord, i64), DbError> {
        let sid = id.to_string();
        let now = now_iso();
        let seq = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = get_session_on_conn(tx, &sid)?;
                let wire_role = current.validate_wire_role()?;
                let was_archived = current.archived_at.is_some() || current.status == "archived";
                let archived_val = archived.then(|| now.clone());
                let ended_val = archived.then(|| now.clone());
                let status = if archived { "archived" } else { "idle" };
                if !archived {
                    if matches!(wire_role, SessionWireRole::Pm | SessionWireRole::Orchestrator) {
                        return Err(DbError::Conflict {
                            code: "role_session_archived",
                            message: format!("Role session {sid} cannot be unarchived"),
                        });
                    }
                    if let Some(pid) = current
                        .project_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let project_archived = tx
                            .query_row(
                                "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                                [pid],
                                |r| r.get::<_, Option<String>>(0),
                            )
                            .optional()?
                            .flatten()
                            .is_some();
                        if project_archived {
                            return Err(DbError::Conflict {
                                code: "project_archived",
                                message: format!("Project {pid} is archived"),
                            });
                        }
                    }
                    ensure_session_worktree_available_on_conn(tx, &sid)?;
                    if worktree_was_replaced_on_conn(tx, &current)? {
                        return Err(DbError::Conflict {
                            code: "worktree_identity_mismatch",
                            message: "The worktree directory was replaced; refusing to reattach session".to_string(),
                        });
                    }
                }
                if archived {
                    crate::held_queue::ensure_session_archivable_no_held_on_tx(tx, &sid)?;
                }
                if !archived
                    && is_session_archived_state(current.archived_at.as_deref(), &current.status)
                {
                    crate::held_queue::park_queued_for_archive_on_tx(tx, &sid, &now)?;
                }
                tx.execute(
                    "UPDATE sessions SET archived_at = ?2, ended_at = COALESCE(ended_at, ?3), \
                     status = ?4, pinned_at = CASE WHEN ?6 = 1 THEN NULL ELSE pinned_at END, \
                     updated_at = CASE WHEN ?6 = 1 THEN ?5 ELSE updated_at END, \
                     worktree_retire_state = CASE WHEN ?6 = 0 AND worktree_retire_state = 'pending' THEN 'idle' ELSE worktree_retire_state END \
                     WHERE id = ?1",
                    params![sid, archived_val, ended_val, status, now, i64::from(archived)],
                )?;
                if archived {
                    crate::archived_turns::end_running_turns_on_conn(tx, &sid, &now, crate::read::get_inbox_item_on_conn)?;
                    crate::pm_wake::retire_session_wakes_on_tx(tx, &sid)?;
                    crate::held_queue::park_queued_for_archive_on_tx(tx, &sid, &now)?;
                    close_limit_resume_on_conn(tx, &sid, LimitResumeReason::Stopped)?;
                    if !was_archived {
                        let board_json = if af_desk_db_sessions::pm_swarm::work::has_unfinished_checks_for_parent_on_conn(tx, &sid)? {
                            self.data_dir()
                                .and_then(|dir| crate::ProjectionReader::for_data_dir(dir).work_board_snapshot_json())
                        } else {
                            None
                        };
                        af_desk_db_sessions::pm_swarm::work::mark_archived_parent_failures_seen_on_conn(
                            tx,
                            &sid,
                            board_json.as_ref(),
                        )?;
                    }
                }
                let updated = get_session_on_conn(tx, &sid)?;
                let updated_val = serialize_session_record_value(&updated)?;
                let seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val, "archived": archived }),
                )?;
                if archived {
                    crate::completion_checks::record_stop_for_session_on_conn(
                        tx,
                        &sid,
                        crate::completion_checks::STOP_CANCEL,
                        Some(crate::completion_checks::STOP_CANCEL),
                        true,
                        &now,
                    )?;
                    return append_session_archived_on_conn(tx, &updated);
                }
                Ok(seq)
            })
        })?;
        Ok((self.get_session(id)?, seq))
    }

    /// Marks a session's linked worktree as removed on disk.
    #[cfg(any(test, feature = "test-support"))]
    pub fn mark_session_worktree_removed(&self, id: &str) -> Result<SessionRecord, DbError> {
        let now = now_iso();
        self.with_write_tx(|tx| mark_session_worktree_removed_on_conn(tx, id, &now))
    }

    /// Finds other sessions with `worktree_removed_at IS NULL` referencing `worktree_path` (including symlink aliases while the directory still exists on disk).
    pub fn find_sessions_referencing_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<Vec<String>, DbError> {
        let sid = session_id.to_string();
        let Some(target) = normalize_worktree_path_key(worktree_path) else {
            return Ok(Vec::new());
        };
        let target_canon = std::fs::canonicalize(&target).ok();
        let target_basename = target_canon
            .as_deref()
            .and_then(std::path::Path::file_name)
            .or_else(|| std::path::Path::new(&target).file_name())
            .map(ToOwned::to_owned);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, worktree_path, cwd FROM sessions \
                 WHERE id != ?1 \
                   AND worktree_removed_at IS NULL \
                   AND (TRIM(COALESCE(worktree_path, '')) != '' OR TRIM(COALESCE(cwd, '')) != '')",
            )?;
            let mut rows = stmt.query([&sid])?;
            let mut peer_ids = Vec::new();
            while let Some(row) = rows.next()? {
                let peer_id: String = row.get(0)?;
                let wt_col: Option<String> = row.get(1)?;
                let cwd_col: String = row.get(2)?;
                let matched = wt_col.as_deref().is_some_and(|p| {
                    worktree_path_matches_with_symlink_aliases(
                        p,
                        &target,
                        target_canon.as_deref(),
                        target_basename.as_deref(),
                    )
                }) || worktree_path_matches_with_symlink_aliases(
                    &cwd_col,
                    &target,
                    target_canon.as_deref(),
                    target_basename.as_deref(),
                );
                if matched {
                    peer_ids.push(peer_id);
                }
            }
            Ok(peer_ids)
        })
    }

    /// Returns `true` when another live (`archived_at IS NULL`) session with `worktree_removed_at IS NULL` still references `worktree_path` via `worktree_path` or `cwd`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn has_other_live_session_in_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        let Some(target) = normalize_worktree_path_key(worktree_path) else {
            return Ok(false);
        };
        let target_canon = std::fs::canonicalize(&target).ok();
        let target_basename = target_canon
            .as_deref()
            .and_then(std::path::Path::file_name)
            .or_else(|| std::path::Path::new(&target).file_name())
            .map(ToOwned::to_owned);
        self.with_conn(|conn| {
            let direct_match: bool = conn.query_row(
                "SELECT EXISTS( \
                 SELECT 1 FROM sessions \
                 WHERE id != ?1 \
                   AND archived_at IS NULL \
                   AND worktree_removed_at IS NULL \
                   AND (RTRIM(TRIM(COALESCE(worktree_path, '')), '/\\') = ?2 \
                        OR RTRIM(TRIM(COALESCE(cwd, '')), '/\\') = ?2) \
                 )",
                params![sid, target],
                |r| r.get(0),
            )?;
            if direct_match {
                return Ok(true);
            }
            let Some(ref canon_target) = target_canon else {
                return Ok(false);
            };
            let mut stmt = conn.prepare(
                "SELECT worktree_path, cwd FROM sessions \
                 WHERE id != ?1 \
                   AND archived_at IS NULL \
                   AND worktree_removed_at IS NULL \
                   AND (TRIM(COALESCE(worktree_path, '')) != '' OR TRIM(COALESCE(cwd, '')) != '')",
            )?;
            let mut rows = stmt.query([&sid])?;
            while let Some(row) = rows.next()? {
                let wt_col: Option<String> = row.get(0)?;
                let cwd_col: String = row.get(1)?;
                if wt_col.as_deref().is_some_and(|p| {
                    worktree_path_matches_with_symlink_aliases(
                        p,
                        &target,
                        Some(canon_target.as_path()),
                        target_basename.as_deref(),
                    )
                }) || worktree_path_matches_with_symlink_aliases(
                    &cwd_col,
                    &target,
                    Some(canon_target.as_path()),
                    target_basename.as_deref(),
                ) {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn append_session_turn_message(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_with_model(
            session_id,
            action,
            body,
            None,
            &TurnEffortPatch::Unchanged,
            origin,
        )
    }

    pub fn append_session_turn_message_with_provenance(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        origin: TurnOrigin,
        last_turn_prov: &LastTurnProvenanceWrite<'_>,
    ) -> Result<Value, DbError> {
        self.append_session_turn_with_model_and_provenance(
            session_id,
            action,
            body,
            (None, &TurnEffortPatch::Unchanged),
            origin,
            last_turn_prov,
        )
    }

    pub fn turn_subscription_model(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<ChatTurnModel>, DbError> {
        self.with_conn(|conn| turn_model_on_conn(conn, session_id, turn_id))
    }

    pub fn turn_effort_patch(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<TurnEffortPatch, DbError> {
        self.with_conn(|conn| turn_effort_patch_on_conn(conn, session_id, turn_id))
    }

    pub fn turn_service_tier_patch(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<TurnServiceTierPatch, DbError> {
        self.with_conn(|conn| turn_service_tier_patch_on_conn(conn, session_id, turn_id))
    }

    fn validate_session_turn_action(action: &str) -> Result<(), DbError> {
        match action {
            "messages" | "message" | "send" | "steer" | "respond" | "interrupt" | "stop"
            | "compact" => Ok(()),
            _ => Err(DbError::InvalidInput {
                code: "unsupported_turn_action",
                message: format!("Unsupported session turn action: {action}"),
            }),
        }
    }

    pub fn append_session_turn_with_model(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        selection: Option<&ChatTurnModel>,
        effort_patch: &TurnEffortPatch,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_guarded(
            session_id,
            action,
            body,
            (selection, effort_patch),
            None,
            origin,
        )
    }

    pub fn append_session_turn_with_model_and_provenance(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (Option<&ChatTurnModel>, &TurnEffortPatch),
        origin: TurnOrigin,
        last_turn_prov: &LastTurnProvenanceWrite<'_>,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            action,
            body,
            (models.0, models.1, &TurnServiceTierPatch::Unchanged),
            (
                None,
                None,
                None,
                None,
                None,
                LimitReservation::Replace,
                false,
                None,
            ),
            (
                (origin, origin == TurnOrigin::Owner, None),
                (Some(last_turn_prov), None),
            ),
        )
        .map(|(val, _)| val)
    }

    pub fn append_host_turn_if_idle(
        &self,
        session_id: &str,
        body: &Value,
        last_turn_prov: &LastTurnProvenanceWrite<'_>,
        on_tx: SessionTurnTxHook<'_>,
    ) -> Result<Value, DbError> {
        let mut payload = body.clone();
        payload["whenBusy"] = json!("reject");
        let mut started_only = |tx: &Connection, turn: &Value| {
            if turn["status"] != "running" {
                return Err(DbError::Conflict {
                    code: "turn_running",
                    message: "The conversation has messages that go first".to_string(),
                });
            }
            on_tx(tx, turn)
        };
        self.append_session_turn_inner(
            session_id,
            "messages",
            &payload,
            (
                None,
                &TurnEffortPatch::Unchanged,
                &TurnServiceTierPatch::Unchanged,
            ),
            (
                None,
                None,
                None,
                Some(&mut started_only),
                None,
                LimitReservation::KeepPending,
                false,
                None,
            ),
            (
                (TurnOrigin::Host, false, None),
                (Some(last_turn_prov), None),
            ),
        )
        .map(|(turn, _)| turn)
    }

    pub fn append_session_turn_guarded(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (Option<&ChatTurnModel>, &TurnEffortPatch),
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_guarded_with_tier(
            session_id,
            action,
            body,
            (models.0, models.1, &TurnServiceTierPatch::Unchanged),
            role_guard,
            origin,
        )
    }

    pub fn append_session_turn_guarded_with_tier(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (
            Option<&ChatTurnModel>,
            &TurnEffortPatch,
            &TurnServiceTierPatch,
        ),
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            action,
            body,
            models,
            (
                role_guard,
                None,
                None,
                None,
                None,
                LimitReservation::Replace,
                false,
                None,
            ),
            ((origin, origin == TurnOrigin::Owner, None), (None, None)),
        )
        .map(|(val, _)| val)
    }

    pub fn append_initial_session_turn_publishing(
        &self,
        session_id: &str,
        body: &Value,
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        force: Option<&conflicts::Force>,
        owner: Option<&str>,
        publish: Option<&mut dyn FnMut() -> std::io::Result<()>>,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            "messages",
            body,
            (
                None,
                &TurnEffortPatch::Unchanged,
                &TurnServiceTierPatch::Unchanged,
            ),
            (
                role_guard,
                None,
                publish,
                None,
                Some(InitialTurnConflict { force, owner }),
                LimitReservation::Replace,
                false,
                None,
            ),
            ((TurnOrigin::Owner, true, None), (None, None)),
        )
        .map(|(val, _)| val)
    }

    pub fn append_initial_session_turn_publishing_with_provenance(
        &self,
        session_id: &str,
        body: &Value,
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        (force, owner): (Option<&conflicts::Force>, Option<&str>),
        publish: Option<&mut dyn FnMut() -> std::io::Result<()>>,
        last_turn_prov: &LastTurnProvenanceWrite<'_>,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            "messages",
            body,
            (
                None,
                &TurnEffortPatch::Unchanged,
                &TurnServiceTierPatch::Unchanged,
            ),
            (
                role_guard,
                None,
                publish,
                None,
                Some(InitialTurnConflict { force, owner }),
                LimitReservation::Replace,
                false,
                None,
            ),
            (
                (TurnOrigin::Owner, true, None),
                (Some(last_turn_prov), None),
            ),
        )
        .map(|(val, _)| val)
    }

    pub fn append_initial_session_turn_publishing_with_provenance_on_tx(
        &self,
        session_id: &str,
        body: &Value,
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        (force, owner): (Option<&conflicts::Force>, Option<&str>),
        hooks: SessionTurnHooks<'_, '_>,
        last_turn_prov: &LastTurnProvenanceWrite<'_>,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            "messages",
            body,
            (
                None,
                &TurnEffortPatch::Unchanged,
                &TurnServiceTierPatch::Unchanged,
            ),
            (
                role_guard,
                None,
                hooks.publish,
                hooks.on_tx,
                Some(InitialTurnConflict { force, owner }),
                LimitReservation::Replace,
                false,
                None,
            ),
            (
                (TurnOrigin::Owner, true, None),
                (Some(last_turn_prov), None),
            ),
        )
        .map(|(val, _)| val)
    }

    pub fn append_session_turn_with_sender(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (Option<&ChatTurnModel>, &TurnEffortPatch),
        context: SessionTurnNarrowContext<'_, '_, '_, '_>,
        sender: (
            TurnOrigin,
            bool,
            Option<&crate::held_queue::VerifiedSenderDevice>,
        ),
    ) -> Result<Value, DbError> {
        self.append_session_turn_with_sender_and_tier(
            session_id,
            action,
            body,
            (models.0, models.1, &TurnServiceTierPatch::Unchanged),
            context,
            sender,
        )
    }

    pub fn append_session_turn_with_sender_and_tier_on_tx(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (
            Option<&ChatTurnModel>,
            &TurnEffortPatch,
            &TurnServiceTierPatch,
        ),
        (role_guard, prior, calls_bot): (
            Option<&crate::pm_swarm::RoleTurnGuard>,
            &PriorFlagNarrow<'_>,
            bool,
        ),
        hooks: SessionTurnHooks<'_, '_>,
        sender: (
            TurnOrigin,
            bool,
            Option<&crate::held_queue::VerifiedSenderDevice>,
        ),
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            action,
            body,
            models,
            (
                role_guard,
                Some(prior),
                hooks.publish,
                hooks.on_tx,
                None,
                LimitReservation::Replace,
                calls_bot,
                None,
            ),
            (sender, (None, None)),
        )
        .map(|(val, _)| val)
    }

    pub fn append_session_turn_with_sender_and_tier(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        models: (
            Option<&ChatTurnModel>,
            &TurnEffortPatch,
            &TurnServiceTierPatch,
        ),
        (role_guard, prior, publish, calls_bot): SessionTurnNarrowContext<'_, '_, '_, '_>,
        sender: (
            TurnOrigin,
            bool,
            Option<&crate::held_queue::VerifiedSenderDevice>,
        ),
    ) -> Result<Value, DbError> {
        self.append_session_turn_with_sender_and_tier_on_tx(
            session_id,
            action,
            body,
            models,
            (role_guard, prior, calls_bot),
            SessionTurnHooks {
                on_tx: None,
                publish,
            },
            sender,
        )
    }

    pub fn append_session_turn_from_side_chat(
        &self,
        session_id: &str,
        body: &Value,
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        prior: &PriorFlagNarrow<'_>,
        side_chat_delivery: &Value,
    ) -> Result<Value, DbError> {
        self.append_session_turn_from_side_chat_on_tx(
            session_id,
            body,
            role_guard,
            prior,
            side_chat_delivery,
            SessionTurnHooks {
                on_tx: None,
                publish: None,
            },
        )
    }

    pub fn append_session_turn_from_side_chat_on_tx(
        &self,
        session_id: &str,
        body: &Value,
        role_guard: Option<&crate::pm_swarm::RoleTurnGuard>,
        prior: &PriorFlagNarrow<'_>,
        side_chat_delivery: &Value,
        hooks: SessionTurnHooks<'_, '_>,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            "messages",
            body,
            (
                None,
                &TurnEffortPatch::Unchanged,
                &TurnServiceTierPatch::Unchanged,
            ),
            (
                role_guard,
                Some(prior),
                hooks.publish,
                hooks.on_tx,
                None,
                LimitReservation::Replace,
                false,
                None,
            ),
            (
                (TurnOrigin::Host, false, None),
                (None, Some(side_chat_delivery)),
            ),
        )
        .map(|(val, _)| val)
    }

    pub fn append_session_turn_sending_queued_message(
        &self,
        session_id: &str,
        target: (&str, &str),
        body: &Value,
        models: (Option<&ChatTurnModel>, &TurnEffortPatch),
        context: SessionTurnNarrowContext<'_, '_, '_, '_>,
        sender: (
            TurnOrigin,
            bool,
            Option<&crate::held_queue::VerifiedSenderDevice>,
        ),
    ) -> Result<(Value, Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
        self.append_session_turn_sending_queued_message_with_tier(
            session_id,
            target,
            body,
            (models.0, models.1, &TurnServiceTierPatch::Unchanged),
            context,
            sender,
        )
    }

    pub fn append_session_turn_sending_queued_message_with_tier_on_tx(
        &self,
        session_id: &str,
        (action, message_id): (&str, &str),
        body: &Value,
        models: (
            Option<&ChatTurnModel>,
            &TurnEffortPatch,
            &TurnServiceTierPatch,
        ),
        (role_guard, prior, calls_bot): (
            Option<&crate::pm_swarm::RoleTurnGuard>,
            &PriorFlagNarrow<'_>,
            bool,
        ),
        hooks: SessionTurnHooks<'_, '_>,
        sender: (
            TurnOrigin,
            bool,
            Option<&crate::held_queue::VerifiedSenderDevice>,
        ),
    ) -> Result<(Value, Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
        if queued_owner_turn_id(message_id).is_some() {
            return Err(DbError::Conflict {
                code: "unsupported",
                message: "A scheduled turn cannot be sent as a second message".to_string(),
            });
        }
        let (val, claimed) = self.append_session_turn_inner(
            session_id,
            action,
            body,
            models,
            (
                role_guard,
                Some(prior),
                hooks.publish,
                hooks.on_tx,
                None,
                LimitReservation::Replace,
                calls_bot,
                Some(message_id),
            ),
            (sender, (None, None)),
        )?;
        let (popped, remaining) = claimed.unwrap_or_default();
        Ok((val, popped, remaining))
    }

    pub fn append_session_turn_sending_queued_message_with_tier(
        &self,
        session_id: &str,
        target: (&str, &str),
        body: &Value,
        models: (
            Option<&ChatTurnModel>,
            &TurnEffortPatch,
            &TurnServiceTierPatch,
        ),
        (role_guard, prior, publish, calls_bot): SessionTurnNarrowContext<'_, '_, '_, '_>,
        sender: (
            TurnOrigin,
            bool,
            Option<&crate::held_queue::VerifiedSenderDevice>,
        ),
    ) -> Result<(Value, Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
        self.append_session_turn_sending_queued_message_with_tier_on_tx(
            session_id,
            target,
            body,
            models,
            (role_guard, prior, calls_bot),
            SessionTurnHooks {
                on_tx: None,
                publish,
            },
            sender,
        )
    }

    pub(crate) fn append_session_turn_resuming(
        &self,
        session_id: &str,
        body: &Value,
        guard: LimitResumeTakeGuard<'_>,
        origin: TurnOrigin,
    ) -> Result<Value, DbError> {
        self.append_session_turn_inner(
            session_id,
            "messages",
            body,
            (
                None,
                &TurnEffortPatch::Unchanged,
                &TurnServiceTierPatch::Unchanged,
            ),
            (
                None,
                None,
                None,
                None,
                None,
                LimitReservation::Take(guard),
                false,
                None,
            ),
            ((origin, origin == TurnOrigin::Owner, None), (None, None)),
        )
        .map(|(val, _)| val)
    }

    fn append_session_turn_inner(
        &self,
        session_id: &str,
        action: &str,
        body: &Value,
        (selection, effort_patch, service_tier_patch): (
            Option<&ChatTurnModel>,
            &TurnEffortPatch,
            &TurnServiceTierPatch,
        ),
        context: SessionTurnInnerContext<'_, '_, '_, '_, '_>,
        ((origin, is_owner, sender_device), (last_turn_prov, side_chat_delivery)): SessionTurnMeta<
            '_,
        >,
    ) -> Result<(Value, Option<ClaimedQueuedMessage>), DbError> {
        let (
            role_guard,
            prior,
            publish,
            on_tx,
            initial_conflict,
            limit_reservation,
            calls_bot,
            send_now_queued_msg,
        ) = context;
        Self::validate_session_turn_action(action)?;
        let is_pm_wake = !matches!(limit_reservation, LimitReservation::Take(_))
            && role_guard.is_some_and(|g| g.pm_wake);
        let continues_work = !is_pm_wake
            && (matches!(limit_reservation, LimitReservation::Take(_))
                || body.get("whenBusy").and_then(Value::as_str)
                    == Some(WhenBusyMode::Reject.as_wire_str()));
        let team_turn_limit = self.team_turn_limit();
        let sid = session_id.to_string();
        let act = action.to_string();
        let payload = body.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let is_stop = matches!(act.as_str(), "interrupt" | "stop");
                let session = ensure_session_mutable_inner(tx, &sid, is_stop)?;
                crate::held_queue::ensure_sender_device_active_on_tx(
                    tx,
                    sender_device.map(|dev| dev.device_id.as_str()),
                )?;
                if let Some(mid) = send_now_queued_msg {
                    crate::held_queue::guard_queued_message_for_send_now_on_tx(
                        tx, &sid, mid, is_owner,
                    )?;
                }
                let is_archived =
                    is_session_archived_state(session.archived_at.as_deref(), &session.status);
                if !is_stop && is_archived {
                    let code = if side_chat_delivery.is_some()
                        && matches!(session.role.as_str(), "pm" | "orchestrator")
                    {
                        "role_session_archived"
                    } else {
                        "session_archived"
                    };
                    return Err(DbError::Conflict {
                        code,
                        message: format!("Session {sid} is archived"),
                    });
                }
                if side_chat_delivery.is_some() {
                    let project_id: Option<String> = tx
                        .query_row(
                            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                            [&sid],
                            |r| r.get(0),
                        )
                        .optional()?
                        .flatten();
                    if let Some(pid) = project_id.as_deref() {
                        let archived_at: Option<Option<String>> = tx
                            .query_row(
                                "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                                [pid],
                                |r| r.get(0),
                            )
                            .optional()?;
                        match archived_at {
                            None => {
                                return Err(DbError::NotFound {
                                    code: "project_not_found",
                                    message: "Parent project was deleted or does not exist"
                                        .to_string(),
                                });
                            }
                            Some(Some(_)) => {
                                return Err(DbError::Conflict {
                                    code: "project_archived",
                                    message:
                                        "Cannot deliver to a parent conversation in an archived project"
                                            .to_string(),
                                });
                            }
                            Some(None) => {}
                        }
                    }
                }
                if !matches!(act.as_str(), "interrupt" | "stop" | "compact") {
                    ensure_session_worktree_available_on_conn(tx, &sid)?;
                    crate::session_cli_processes::ensure_no_unverified_cli_process_on_conn(
                        tx, &sid,
                    )?;
                    crate::pm_swarm::guard_role_turn_on_conn(tx, &sid, &session.role, role_guard)?;
                    if is_pm_wake {
                        crate::pm_wake::require_ready_on_conn(
                            tx,
                            &sid,
                            role_guard.is_some_and(|g| g.pm_wake_only_failures),
                        )?;
                    }
                }
                let thread_id = payload
                    .get("threadId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .or(session.root_thread_id.clone())
                    .unwrap_or_else(|| sid.clone());
                let spent_turn = (act == "interrupt"
                    && origin == TurnOrigin::Host
                    && body.get("reason").and_then(Value::as_str) == Some(TEAM_BUDGET_SPENT))
                .then(|| body.get("turnId").and_then(Value::as_str))
                .flatten();
                if let Some(spent_turn) = spent_turn
                    && !is_running_turn_on_conn(tx, &sid, spent_turn)?
                {
                    return Ok((
                        json!({
                            "ok": true,
                            "sessionId": sid,
                            "threadId": thread_id,
                            "turnId": Value::Null,
                            "itemId": Value::Null,
                            "status": session.status,
                        }),
                        None,
                    ));
                }
                if act == "compact" && is_manual_compact_noop_on_conn(tx, &sid)? {
                    let compact_focus = extract_compact_focus(&payload)?;
                    let mut counts = read_session_compaction_counts_on_conn(tx, &sid)?;
                    if counts.manual_compact_focus != compact_focus {
                        counts.manual_compact_focus = compact_focus;
                        counts.manual_compact_focus_gen =
                            counts.manual_compact_focus_gen.saturating_add(1);
                        let key = format!("session_compact_counts:{sid}");
                        write_compaction_counts_by_key_on_conn(
                            tx,
                            &key,
                            &counts,
                            chrono::Utc::now().timestamp_millis(),
                        )?;
                    }
                    let last_seq: i64 = tx.query_row(
                        "SELECT MAX(seq) FROM (
                             SELECT COALESCE(MAX(seq), 0) AS seq FROM events WHERE session_id = ?1
                             UNION ALL
                             SELECT COALESCE(seq, 0) AS seq FROM session_event_head WHERE session_id = ?1
                         )",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    let has_queued: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('queued', 'running', 'starting'))",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    let compact_status = if session.status != "idle" && has_queued {
                        "queued"
                    } else {
                        "idle"
                    };
                    return Ok((
                        json!({
                            "ok": true,
                            "seq": last_seq,
                            "sessionId": sid,
                            "threadId": thread_id,
                            "turnId": Value::Null,
                            "itemId": Value::Null,
                            "status": compact_status,
                            "duplicate": true
                        }),
                        None,
                    ));
                }
                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, thread_id, now],
                )?;

                let another_turn_runs = match spent_turn {
                    Some(spent_turn) => tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND id <> ?2 \
                         AND status IN ('running', 'starting'))",
                        params![sid, spent_turn],
                        |r| r.get(0),
                    )?,
                    None => false,
                };
                if matches!(act.as_str(), "interrupt" | "stop" | "compact") && !another_turn_runs {
                    close_limit_resume_on_conn(tx, &sid, LimitResumeReason::Stopped)?;
                }
                if matches!(act.as_str(), "interrupt" | "stop") {
                    let interrupt_reason = (origin == TurnOrigin::Host)
                        .then(|| {
                            body.get("reason")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        })
                        .flatten();
                    let keeps_queue = interrupt_reason == Some(TEAM_BUDGET_SPENT);
                    if !keeps_queue {
                        record_dropped_turns(tx, &sid, &now)?;
                    }
                    let interrupt_error = interrupt_reason.map(|code| {
                        let msg = body
                            .get("message")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Turn interrupted by policy stop");
                        json!({ "code": code, "message": msg })
                    });
                    let interrupt_error_json = interrupt_error
                        .as_ref()
                        .and_then(|v| serde_json::to_string(v).ok());
                    let was_stopped_by_owner: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
                         AND status IN ('running', 'starting') AND stop_reason = ?2)",
                        params![sid, TURN_STOP_REASON_USER_STOP],
                        |r| r.get(0),
                    )?;
                    let last_open_turn: Option<(String, String)> = tx
                        .query_row(
                            "SELECT id, thread_id FROM turns \
                             WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued') \
                               AND (status <> 'queued' OR (held_state IS NULL AND delivery_state IS NULL AND NOT ?2)) \
                               AND (?3 IS NULL OR id = ?3) \
                             ORDER BY started_at DESC, rowid DESC LIMIT 1",
                            params![sid, keeps_queue, spent_turn],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    let stop_reason = if origin == TurnOrigin::Host && interrupt_reason.is_some() {
                        TURN_STOP_REASON_POLICY_STOP
                    } else if origin == TurnOrigin::Owner || was_stopped_by_owner {
                        TURN_STOP_REASON_USER_STOP
                    } else {
                        TURN_STOP_REASON_SYSTEM_INTERRUPTED
                    };
                    tx.execute(
                        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2), \
                         error = COALESCE(?3, error), stop_reason = ?4 \
                         WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued') \
                           AND (status <> 'queued' OR (held_state IS NULL AND delivery_state IS NULL AND NOT ?5)) \
                           AND (?6 IS NULL OR id = ?6)",
                        params![
                            sid,
                            now,
                            interrupt_error_json,
                            stop_reason,
                            keeps_queue,
                            spent_turn
                        ],
                    )?;
                    finalize_aborted_subagents_on_conn(tx, Some(&sid), &now)?;
                    if !another_turn_runs {
                        af_desk_db_sessions::pm_swarm::work::revoke_session_work_task_tokens_on_conn(
                            tx, &sid,
                        )?;
                        af_desk_db_sessions::pm_swarm::work::clear_session_work_request_turn_flags_on_conn(
                            tx, &sid,
                        )?;
                        crate::completion_checks::record_stop_for_session_on_conn(
                            tx,
                            &sid,
                            crate::completion_checks::STOP_CANCEL,
                            Some(crate::completion_checks::STOP_CANCEL),
                            true,
                            &now,
                        )?;
                    }
                    let new_status = if another_turn_runs {
                        session.status.as_str()
                    } else if act == "stop" {
                        "stopped"
                    } else {
                        "idle"
                    };
                    if !is_archived && !another_turn_runs {
                        tx.execute(
                            "UPDATE sessions SET status = ?2, updated_at = ?3 WHERE id = ?1",
                            params![sid, new_status, now],
                        )?;
                    }
                    let updated = get_session_on_conn(tx, &sid)?;
                    let eff_thread_id = last_open_turn
                        .as_ref()
                        .map(|(_, tid)| tid.clone())
                        .unwrap_or_else(|| thread_id.clone());
                    let turn_id_val = last_open_turn
                        .as_ref()
                        .map(|(tid, _)| Value::String(tid.clone()))
                        .unwrap_or(Value::Null);
                    let turn_payload = last_open_turn.as_ref().map(|(tid, th_id)| {
                        let mut tp = json!({
                            "id": tid,
                            "sessionId": sid,
                            "threadId": th_id,
                            "status": "interrupted",
                            "stopReason": stop_reason,
                            "completedAt": now
                        });
                        if let Some(err) = &interrupt_error {
                            tp["error"] = err.clone();
                        }
                        if let Some(code) = interrupt_reason {
                            tp["reason"] = Value::String(code.to_string());
                        }
                        tp
                    });
                    let mut completed_payload = json!({
                        "type": "turn.completed",
                        "sessionId": sid,
                        "threadId": eff_thread_id,
                        "turnId": turn_id_val,
                        "stopReason": stop_reason,
                        "turn": turn_payload,
                        "interrupted": true
                    });
                    if let Some(code) = interrupt_reason {
                        completed_payload["reason"] = Value::String(code.to_string());
                    }
                    if let Some(err) = &interrupt_error {
                        completed_payload["error"] = err.clone();
                    }
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "agent.turn.completed",
                        &completed_payload,
                    )?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    let seq = append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.updated",
                        &json!({ "session": updated_val }),
                    )?;
                    return Ok((
                        json!({
                            "ok": true,
                            "seq": seq,
                            "sessionId": sid,
                            "threadId": eff_thread_id,
                            "turnId": turn_id_val,
                            "itemId": Value::Null,
                            "status": new_status
                        }),
                        None,
                    ));
                }

                if act == "compact" {
                    let compact_focus = extract_compact_focus(&payload)?;
                    let last_open_turn = interrupt_running_turn_on_tx(
                        tx,
                        &sid,
                        &now,
                        TURN_STOP_REASON_SYSTEM_INTERRUPTED,
                    )?;
                    crate::completion_checks::record_stop_for_session_on_conn(
                        tx,
                        &sid,
                        crate::completion_checks::STOP_CANCEL,
                        Some(crate::completion_checks::STOP_CANCEL),
                        true,
                        &now,
                    )?;
                    let has_runnable_queued =
                        crate::held_queue::has_runnable_queued_turn_on_conn(tx, &sid)?;
                    tx.execute(
                        "UPDATE sessions SET \
                         status = CASE \
                         WHEN status != 'idle' \
                         AND ?3 != 0 THEN 'queued' \
                         ELSE 'idle' END, \
                         resume_token = NULL, updated_at = ?2 WHERE id = ?1",
                        params![sid, now, i64::from(has_runnable_queued)],
                    )?;
                    let anchor_key = format!("session_resume_anchor:{sid}");
                    let account_key = format!("session_resume_account:{sid}");
                    let agy_identity_key = format!("agy_session_identity:{sid}");
                    let pm_iso_key = pm_delegation_isolation_flag_key(&sid);
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2, ?3, ?4)",
                        params![anchor_key, account_key, agy_identity_key, pm_iso_key],
                    )?;
                    let mut counts = record_session_compaction_event_on_tx(
                        tx,
                        &sid,
                        true,
                        "manual_compact",
                        "manual",
                        None,
                        None,
                    )?;
                    counts.manual_compact_focus = compact_focus;
                    counts.manual_compact_focus_gen =
                        counts.manual_compact_focus_gen.saturating_add(1);
                    let key = format!("session_compact_counts:{sid}");
                    write_compaction_counts_by_key_on_conn(
                        tx,
                        &key,
                        &counts,
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                    let anchor = tx.query_row(
                        "SELECT id FROM turns WHERE session_id = ?1 AND status != 'queued' ORDER BY rowid DESC LIMIT 1",
                        [&sid],
                        |row| row.get::<_, String>(0),
                    ).optional()?;
                    if let Some(anchor) = anchor {
                        crate::turn_results::record_turn_notice_on_tx(tx, &crate::turn_results::TurnNoticeInput {
                            session_id: &sid,
                            turn_id: &anchor,
                            thread_id: None,
                            level: "info",
                            code: "manual_compaction",
                            message: "대화 내용을 압축했습니다.",
                            data: Some(json!({"estimated": false, "reason": "manual_compact"})),
                        })?;
                    }
                    let eff_thread_id = last_open_turn
                        .as_ref()
                        .map(|(_, tid)| tid.clone())
                        .unwrap_or_else(|| thread_id.clone());
                    let turn_id_val = last_open_turn
                        .as_ref()
                        .map(|(tid, _)| Value::String(tid.clone()))
                        .unwrap_or(Value::Null);
                    let updated = get_session_on_conn(tx, &sid)?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    let seq = append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.updated",
                        &json!({ "session": updated_val }),
                    )?;
                    return Ok((
                        json!({
                            "ok": true,
                            "seq": seq,
                            "sessionId": sid,
                            "threadId": eff_thread_id,
                            "turnId": turn_id_val,
                            "itemId": Value::Null,
                            "status": updated.status
                        }),
                        None,
                    ));
                }

                let text = extract_message_text(&payload);
                let attachments = extract_message_attachments(&payload);
                if text.trim().is_empty() && attachments.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "empty_message",
                        message: "Message text or attachment is required".to_string(),
                    });
                }
                let client_message_id = extract_client_message_id(&payload)?;
                if side_chat_delivery.is_none()
                    && client_message_id
                        .as_deref()
                        .is_some_and(is_reserved_side_chat_deliver_id)
                {
                    return Err(DbError::InvalidInput {
                        code: "invalid_client_message_id",
                        message: "clientMessageId uses a reserved server prefix".to_string(),
                    });
                }
                if let Some(cmid) = client_message_id.as_deref()
                    && let Some(existing) =
                        find_turn_by_client_message_id_on_conn(tx, &sid, cmid)?
                {
                    let existing_applied_quotes =
                        crate::conversation_recall::check_client_message_idempotency(
                            &existing.data_raw,
                            &text,
                            &payload,
                        )?;
                    let last_seq: i64 = tx.query_row(
                        "SELECT MAX(seq) FROM (
                             SELECT COALESCE(MAX(seq), 0) AS seq FROM events WHERE session_id = ?1
                             UNION ALL
                             SELECT COALESCE(seq, 0) AS seq FROM session_event_head WHERE session_id = ?1
                         )",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    let mut dup_resp = json!({
                        "ok": true,
                        "duplicate": true,
                        "seq": last_seq,
                        "sessionId": sid,
                        "threadId": existing.thread_id,
                        "turnId": existing.turn_id,
                        "itemId": existing.item_id,
                        "clientMessageId": cmid,
                        "status": existing.status
                    });
                    if let Some(applied) = existing_applied_quotes {
                        dup_resp["appliedQuotes"] = applied;
                    }
                    let claimed = match send_now_queued_msg {
                        Some(mid) => {
                            let claimed = finish_send_now_queued_message_on_tx(
                                tx,
                                &sid,
                                mid,
                                Some((&existing.thread_id, &existing.item_id)),
                                is_owner,
                            )?;
                            crate::held_queue::recompute_session_status_after_remove_on_tx(
                                tx, &sid, &now,
                            )?;
                            let updated = get_session_on_conn(tx, &sid)?;
                            if updated.status != session.status {
                                let updated_val = serialize_session_record_value(&updated)?;
                                append_event_on_conn(
                                    tx,
                                    Some(&sid),
                                    "session.updated",
                                    &json!({ "session": updated_val }),
                                )?;
                            }
                            Some(claimed)
                        }
                        None => None,
                    };
                    return Ok((dup_resp, claimed));
                }
                if let Some(cmid) = client_message_id.as_deref() {
                    crate::human_checks::ensure_list_request_waiting_for_send_on_conn(
                        tx, &sid, cmid,
                    )?;
                }

                if let Some(initial) = &initial_conflict {
                    initial.check(tx, &sid)?;
                } else if session.status == "idle" {
                    let has_prior_turn: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1)",
                        [&sid],
                        |r| r.get(0),
                    )?;
                    if !has_prior_turn {
                        conflicts::check_initial_turn(tx, &sid, None, None)?;
                    }
                }

                crate::completion_checks::record_stop_for_session_on_conn(
                    tx,
                    &sid,
                    crate::completion_checks::STOP_USER_MESSAGE,
                    Some(crate::completion_checks::STOP_USER_MESSAGE),
                    false,
                    &now,
                )?;

                if matches!(limit_reservation, LimitReservation::Take(_)) {
                    refuse_spent_team_on_conn(tx, &sid)?;
                }
                let (mut should_queue, mut interrupt_queued) = match act.as_str() {
                    "messages" => {
                        let when_busy_raw = payload
                            .get("whenBusy")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_ascii_lowercase);
                        let when_busy = match when_busy_raw.as_deref() {
                            None => WhenBusyMode::Queue,
                            Some(other) => WhenBusyMode::from_wire_str(other).ok_or_else(|| {
                                DbError::InvalidInput {
                                    code: "invalid_when_busy",
                                    message: format!("Invalid whenBusy value: {other}"),
                                }
                            })?,
                        };
                        let has_active_turn: bool = tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
                             AND status IN ('running', 'starting', 'queued') \
                             AND (status <> 'queued' OR COALESCE(held_state, '') <> ?2))",
                            params![&sid, crate::held_queue::HELD_STATE_ARCHIVED_LEFTOVER],
                            |r| r.get(0),
                        )?;
                        let has_active_turn = match origin {
                            TurnOrigin::Host => {
                                has_active_turn
                                    || is_team_spent_on_conn(tx, &sid)?
                                    || crate::restart_continue::holds_back_host_on_conn(
                                        tx, &sid,
                                    )?
                            }
                            TurnOrigin::Owner => {
                                has_active_turn
                                    && !is_idle_and_spent_on_conn(tx, &sid)?
                                    && !crate::restart_continue::only_wakes_wait_on_conn(
                                        tx, &sid,
                                    )?
                            }
                        };
                        match when_busy {
                            WhenBusyMode::Queue => (has_active_turn, false),
                            WhenBusyMode::Reject => {
                                if origin == TurnOrigin::Host
                                    && is_idle_and_spent_on_conn(tx, &sid)?
                                {
                                    refuse_spent_team_on_conn(tx, &sid)?;
                                }
                                if has_active_turn {
                                    return Err(DbError::Conflict {
                                        code: "turn_running",
                                        message: "A turn is already active".to_string(),
                                    });
                                }
                                (false, false)
                            }
                            WhenBusyMode::Steer => (false, false),
                            WhenBusyMode::Interrupt => (false, true),
                        }
                    }
                    "steer" => (false, false),
                    "message" | "send" | "respond" => (false, true),
                    _ => {
                        return Err(DbError::InvalidInput {
                            code: "unsupported_turn_action",
                            message: format!("Unsupported session turn action: {act}"),
                        });
                    }
                };
                if origin == TurnOrigin::Host && !should_queue {
                    refuse_spent_team_on_conn(tx, &sid)?;
                    if continues_work {
                        require_team_slot_on_conn(tx, &sid, team_turn_limit)?;
                    }
                }
                let owner_after_restart = origin == TurnOrigin::Owner
                    && !should_queue
                    && previous_turn_was_cut_by_restart_on_conn(tx, &sid, None)?;
                if owner_after_restart
                    && team_slot_on_conn(tx, &sid, None, team_turn_limit)? == TeamSlot::Full
                {
                    should_queue = true;
                    interrupt_queued = false;
                }
                let is_owner_immediate = is_owner && interrupt_queued;
                if send_now_queued_msg.is_none()
                    && !should_queue
                    && !is_owner_immediate
                    && (crate::held_queue::has_held_messages_in_session_on_conn(tx, &sid)? || mid_turn::has_unsure(tx, &sid)?)
                {
                    should_queue = true;
                    interrupt_queued = false;
                }

                if let Some(prior) = prior {
                    narrow_prior_flag_on_tx(tx, prior)?;
                }

                if !should_queue {
                    if owner_after_restart && is_team_spent_on_conn(tx, &sid)? {
                        renew_team_to_continue_on_conn(tx, &sid)?;
                    }
                    let interrupt_sql = if interrupt_queued {
                        record_dropped_turns(tx, &sid, &now)?;
                        tx.execute(
                            "DELETE FROM desk_flags WHERE key IN (
                                 SELECT 'queued_turn_prov:' || session_id || ':' || id
                                 FROM turns
                                 WHERE session_id = ?1 AND status = 'queued' AND held_state IS NULL AND delivery_state IS NULL
                                   AND COALESCE(kind, '') <> ?2)",
                            params![sid, crate::completion_checks::COMPLETION_CHECK_TURN_KIND],
                        )?;
                        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2), stop_reason = ?3 \
                         WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued') \
                           AND (status <> 'queued' OR (held_state IS NULL AND delivery_state IS NULL))"
                    } else {
                        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2), stop_reason = ?3 \
                         WHERE session_id = ?1 AND status IN ('running', 'starting')"
                    };
                    if tx.execute(
                        interrupt_sql,
                        params![sid, now, TURN_STOP_REASON_SYSTEM_INTERRUPTED],
                    )? > 0
                    {
                        finalize_aborted_subagents_on_conn(tx, Some(&sid), &now)?;
                    }
                    af_desk_db_sessions::pm_swarm::work::revoke_session_work_task_tokens_on_conn(
                        tx, &sid,
                    )?;
                    af_desk_db_sessions::pm_swarm::work::clear_session_work_request_turn_flags_on_conn(
                        tx, &sid,
                    )?;
                }

                let turn_id = new_uuid();
                let item_id = new_uuid();
                let turn_status = if should_queue { "queued" } else { "running" };
                let sender_dev_id = sender_device
                    .map(|dev| dev.device_id.trim())
                    .filter(|s| !s.is_empty());
                let sender_dev_name = sender_device
                    .and_then(|dev| dev.device_name.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                match limit_reservation {
                    LimitReservation::Take(guard) => {
                        crate::session_schedules::follow_resumed_turn_on_conn(
                            tx,
                            &sid,
                            guard.failed_turn_id,
                            &turn_id,
                        )?;
                        take_limit_resume_on_conn(tx, &sid, guard)?;
                    }
                    LimitReservation::KeepPending
                        if crate::limit_resume::has_pending_reservation(tx, &sid)? =>
                    {
                        return Err(DbError::Conflict {
                            code: crate::limit_resume::RESERVATION_PENDING,
                            message: "A usage-limit reservation is waiting".to_string(),
                        });
                    }
                    LimitReservation::Replace | LimitReservation::KeepPending => {
                        clear_limit_resume_on_conn(tx, &sid)?;
                    }
                }
                if !should_queue {
                    crate::restart_continue::close_restart_continue_on_conn(
                        tx,
                        &sid,
                        RestartContinueReason::Replaced,
                    )?;
                }
                let turn_kind = if should_queue {
                    "messages"
                } else if is_pm_wake {
                    crate::pm_wake::PM_WAKE_TURN_KIND
                } else {
                    act.as_str()
                };
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind, sender_device_id, sender_device_name) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![sid, turn_id, thread_id, turn_status, now, turn_kind, sender_dev_id, sender_dev_name],
                )?;
                let bound_turn_value = role_guard
                    .and_then(|g| g.binding.as_ref())
                    .map(|(_, raw_sha256)| raw_sha256.as_str())
                    .or_else(|| {
                        payload
                            .get("materialRef")
                            .filter(|v| !v.is_null())
                            .map(|v| {
                                v.get("sha256")
                                    .and_then(Value::as_str)
                                    .unwrap_or("material_ref")
                            })
                    });
                let is_bound_queued = should_queue && bound_turn_value.is_some();
                if should_queue && let Some(bound_val) = bound_turn_value {
                    crate::write::set_policy_flag_on_tx(
                        tx,
                        &home_bound_turn_flag_key(&sid, &turn_id),
                        bound_val,
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                }
                let next_pos: i64 = tx.query_row(
                    NEXT_ITEM_POSITION_SQL,
                    [&sid],
                    |r| r.get(0),
                )?;
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "user_message",
                    "status": "completed",
                    "input": {
                        "text": text,
                        "attachments": attachments
                    }
                });
                if origin == TurnOrigin::Owner {
                    item_json["input"]["origin"] = Value::String("owner".to_string());
                }
                if let Some(cmid) = client_message_id.as_deref() {
                    item_json["clientMessageId"] = Value::String(cmid.to_string());
                }
                if let Some(meta) = side_chat_delivery {
                    item_json["sideChatDelivery"] = meta.clone();
                }
                if let Some(quote_refs) = payload.get("quoteRefs").and_then(Value::as_array)
                    && !quote_refs.is_empty()
                {
                    let validated_refs =
                        crate::conversation_recall::parse_and_validate_quote_refs(
                            &Value::Array(quote_refs.clone()),
                        )?;
                    let canonical_refs =
                        crate::conversation_recall::canonicalize_quote_refs(validated_refs);
                    let applied_quotes: Vec<crate::conversation_recall::AppliedQuoteRecord> =
                        canonical_refs
                            .iter()
                            .map(|r| crate::conversation_recall::AppliedQuoteRecord {
                                session_id: r.session_id.clone(),
                                item_id: r.item_id.clone(),
                                content_revision: r.content_revision,
                                promoted_to_memory: false,
                            })
                            .collect();
                    item_json["quoteRefs"] = serde_json::to_value(&canonical_refs)?;
                    item_json["appliedQuotes"] = serde_json::to_value(&applied_quotes)?;
                }
                let exclude_memory_ids = crate::approved_recall::parse_exclude_memory_ids(
                    payload.get("excludeMemoryIds"),
                )?;
                if !exclude_memory_ids.is_empty() {
                    item_json["excludeMemoryIds"] = serde_json::to_value(&exclude_memory_ids)?;
                }
                if let Some(material) = crate::material_refs::MaterialRef::from_payload(&payload)? {
                    item_json[crate::material_refs::MATERIAL_REF_KEY] =
                        serde_json::to_value(&material)?;
                }
                if let Some(selected) = selection {
                    item_json["subscriptionModel"] = serde_json::to_value(selected)?;
                    if calls_bot && (selected.account_id.is_some() || selected.picks_host_login()) {
                        write_bot_turn_login_on_conn(
                            tx,
                            &sid,
                            &turn_id,
                            &selected.provider,
                            selected.account_id.as_deref(),
                        )?;
                    }
                    if !should_queue {
                        selected.apply(tx, &sid, calls_bot)?;
                    }
                } else {
                    if *effort_patch != TurnEffortPatch::Unchanged {
                        item_json["turnEffortPatch"] = serde_json::to_value(effort_patch)?;
                        if !should_queue {
                            effort_patch.apply(tx, &sid)?;
                        }
                    }
                    if *service_tier_patch != TurnServiceTierPatch::Unchanged {
                        item_json["turnServiceTierPatch"] =
                            serde_json::to_value(service_tier_patch)?;
                        if !should_queue {
                            service_tier_patch.apply(tx, &sid)?;
                        }
                    }
                }
                let data_json = serde_json::to_string(&item_json)?;
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'user_message', 'completed', ?6, ?7, ?7)",
                    params![sid, item_id, thread_id, turn_id, next_pos, data_json, now],
                )?;
                upsert_item_search_on_conn(tx, &sid, &item_id, "user_message", &item_json)?;
                if !should_queue {
                    renew_team_for_started_turn_on_conn(tx, &sid, &turn_id)?;
                    crate::team_budget::pin_started_turn_on_conn(tx, &sid, &turn_id)?;
                }
                let claimed_queued = match send_now_queued_msg {
                    Some(mid) => Some(finish_send_now_queued_message_on_tx(
                        tx,
                        &sid,
                        mid,
                        Some((&thread_id, &item_id)),
                        is_owner,
                    )?),
                    None => None,
                };

                let derived_title = if session
                    .title
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|t| !t.is_empty())
                {
                    None
                } else {
                    derive_first_line_title(&text)
                };
                if should_queue {
                    tx.execute(
                        "UPDATE sessions SET \
                         title = COALESCE(NULLIF(TRIM(title), ''), ?2), \
                         updated_at = ?3 WHERE id = ?1",
                        params![sid, derived_title, now],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE sessions SET status = 'running', \
                         title = COALESCE(NULLIF(TRIM(title), ''), ?2), \
                         updated_at = ?3 WHERE id = ?1",
                        params![sid, derived_title, now],
                    )?;
                }
                let updated = get_session_on_conn(tx, &sid)?;
                if !should_queue
                    && let Some(prov) = last_turn_prov
                {
                    crate::write::set_policy_flag_on_tx(
                        tx,
                        prov.key,
                        prov.value,
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                }
                if !should_queue {
                    let turn_json = json!({
                        "id": turn_id,
                        "sessionId": sid,
                        "threadId": thread_id,
                        "status": "running",
                        "startedAt": now,
                        "kind": turn_kind
                    });
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "agent.turn.started",
                        &json!({
                            "type": "turn.started",
                            "sessionId": sid,
                            "threadId": thread_id,
                            "turnId": turn_id,
                            "turn": turn_json
                        }),
                    )?;
                } else if origin == TurnOrigin::Owner {
                    let mut queued_message = json!({
                        "id": queued_owner_message_id(&turn_id),
                        "sessionId": sid,
                        "input": item_json["input"],
                        "from": "user",
                        "createdAt": now
                    });
                    if is_bound_queued {
                        queued_message["editable"] = json!(false);
                    }
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "message.queued",
                        &json!({ "message": queued_message }),
                    )?;
                }
                if !should_queue || origin != TurnOrigin::Owner {
                    record_delivered_input(tx, &sid, &thread_id, &turn_id, &item_json)?;
                }
                if origin == TurnOrigin::Owner && !should_queue {
                    crate::pm_wake::clear_pm_pending_wake_keys_on_conn(tx, &sid)?;
                }
                let mut updated_val = serialize_session_record_value(&updated)?;
                crate::pm_wake::enrich_session_value_pm_pending_wake_on_conn(
                    tx,
                    &updated,
                    &mut updated_val,
                )?;
                let mut seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                if let Some(initial) = &initial_conflict {
                    seq = initial.finish(tx, &updated, &payload, seq)?;
                }
                let mut response = json!({
                    "ok": true,
                    "seq": seq,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "itemId": item_id,
                    "status": turn_status
                });
                if let Some(cmid) = client_message_id {
                    response["clientMessageId"] = Value::String(cmid);
                }
                if let Some(applied_quotes) = item_json.get("appliedQuotes").and_then(Value::as_array)
                    && !applied_quotes.is_empty()
                {
                    response["appliedQuotes"] = Value::Array(applied_quotes.clone());
                }
                if let Some(on_tx) = on_tx {
                    on_tx(tx, &response)?;
                }
                if let Some(publish) = publish {
                    publish()?;
                }
                Ok((response, claimed_queued))
            })
        })
    }

    pub fn is_session_turn_queued(&self, session_id: &str, turn_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let status: Option<String> = conn
                .query_row(
                    "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                    params![session_id, turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(status.as_deref() == Some("queued"))
        })
    }

    pub fn register_artifact(
        &self,
        input: &crate::write_sessions::RegisterArtifactParams<'_>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| register_artifact_on_conn(tx, input))
    }

    pub fn next_queued_session_turn_with_attachments(
        &self,
        session_id: &str,
    ) -> Result<Option<QueuedSessionTurnWithAttachments>, DbError> {
        self.queued_session_turn_with_attachments(session_id, None)
    }

    fn queued_session_turn_with_attachments(
        &self,
        session_id: &str,
        only: Option<&str>,
    ) -> Result<Option<QueuedSessionTurnWithAttachments>, DbError> {
        self.with_conn(|conn| queued_session_turn_with_attachments_on_conn(conn, session_id, only))
    }

    /// Returns the oldest `'queued'` turn `(thread_id, turn_id, prompt_text)` for `session_id`, if any.
    #[cfg(any(test, feature = "test-support"))]
    pub fn next_queued_session_turn(
        &self,
        session_id: &str,
    ) -> Result<Option<(String, String, String)>, DbError> {
        Ok(self
            .next_queued_session_turn_with_attachments(session_id)?
            .map(|(thread_id, turn_id, prompt, _)| (thread_id, turn_id, prompt)))
    }

    /// Transitions a `'queued'` turn to `'running'` when background execution begins.
    pub fn start_queued_session_turn(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        self.start_queued_turn_for(session_id, thread_id, turn_id, false, None)
    }

    pub fn start_queued_session_turn_with_provenance(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        provenance: &QueuedTurnProvenanceMove<'_>,
    ) -> Result<bool, DbError> {
        self.start_queued_turn_for(session_id, thread_id, turn_id, false, Some(provenance))
    }

    fn start_queued_turn_for(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        calls_bot: bool,
        provenance: Option<&QueuedTurnProvenanceMove<'_>>,
    ) -> Result<bool, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if mid_turn::has_unsure(tx, session_id)? {
                    return Ok(false);
                }
                Self::start_queued_turn_on_tx(
                    tx,
                    (session_id, thread_id, turn_id),
                    calls_bot,
                    provenance,
                    &now,
                    None,
                )
            })
        })
    }
    pub(crate) fn start_queued_turn_on_tx(
        tx: &Connection,
        (sid, tid, trid): (&str, &str, &str),
        calls_bot: bool,
        provenance: Option<&QueuedTurnProvenanceMove<'_>>,
        now: &str,
        service_tier_supported: Option<&dyn Fn(&str, Option<&str>, &str) -> bool>,
    ) -> Result<bool, DbError> {
        crate::session_cli_processes::ensure_no_unverified_cli_process_on_conn(tx, sid)?;
        let session = get_session_on_conn(tx, sid)?;
        if crate::session_todos::is_session_or_project_archived_on_conn(tx, &session)? {
            return Ok(false);
        }
        let changed = tx.execute(
            "UPDATE turns SET status = 'running' \
             WHERE session_id = ?1 AND id = ?2 AND status = 'queued' \
               AND delivery_state IS NULL AND COALESCE(kind, '') <> ?3",
            params![
                sid,
                trid,
                crate::completion_checks::COMPLETION_CHECK_TURN_KIND
            ],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM desk_flags WHERE key = ?1 AND json_extract(value, '$.turnId') = ?2",
            params![format!("queued_recovery:{sid}"), trid],
        )?;
        renew_team_for_started_turn_on_conn(tx, sid, trid)?;
        crate::team_budget::pin_started_turn_on_conn(tx, sid, trid)?;
        if let Some(prov) = provenance {
            let stored_raw: Option<String> = tx
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1",
                    [prov.queued_key],
                    |r| r.get(0),
                )
                .optional()?;
            tx.execute("DELETE FROM desk_flags WHERE key = ?1", [prov.queued_key])?;
            let last_value = (prov.resolve_last)(stored_raw.as_deref());
            crate::write::set_policy_flag_on_tx(
                tx,
                prov.last_key,
                &last_value,
                chrono::Utc::now().timestamp_millis(),
            )?;
        }
        if let Some(selected) = turn_model_on_conn(tx, sid, trid)? {
            selected.apply(tx, sid, calls_bot)?;
            if !calls_bot && selected.picks_host_login() {
                remember_picked_host_login_on_conn(tx, sid, &selected.provider)?;
            }
        } else {
            let patch = turn_effort_patch_on_conn(tx, sid, trid)?;
            patch.apply(tx, sid)?;
            let tier_patch = turn_service_tier_patch_on_conn(tx, sid, trid)?;
            let effective_tier_patch = match (&tier_patch, service_tier_supported) {
                (TurnServiceTierPatch::Set(tier), Some(is_supported))
                    if !is_supported(&session.provider, session.model.as_deref(), tier) =>
                {
                    clear_turn_service_tier_patch_on_conn(tx, sid, trid)?;
                    TurnServiceTierPatch::Clear
                }
                _ => tier_patch,
            };
            effective_tier_patch.apply(tx, sid)?;
        }
        let mut stmt = tx.prepare(
            "SELECT id FROM items \
             WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'user_message' \
             ORDER BY position ASC, rowid ASC",
        )?;
        let started_item_ids: Vec<String> = stmt
            .query_map(params![sid, trid], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut queued_stmt = tx.prepare(
            "SELECT i.id \
             FROM items i \
             JOIN turns t ON t.session_id = i.session_id AND t.id = i.turn_id \
             WHERE i.session_id = ?1 AND t.status = 'queued' AND i.kind = 'user_message' \
             ORDER BY t.started_at ASC, t.rowid ASC, i.position ASC, i.rowid ASC",
        )?;
        let still_queued_item_ids: Vec<String> = queued_stmt
            .query_map([sid], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(queued_stmt);
        if !started_item_ids.is_empty() || !still_queued_item_ids.is_empty() {
            let base_pos: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                [sid],
                |r| r.get(0),
            )?;
            for (offset, item_id) in started_item_ids
                .into_iter()
                .chain(still_queued_item_ids)
                .enumerate()
            {
                tx.execute(
                    "UPDATE items SET position = ?3, updated_at = ?4 \
                     WHERE session_id = ?1 AND id = ?2",
                    params![sid, item_id, base_pos + offset as i64, now],
                )?;
                sync_item_search_by_id_on_conn(tx, sid, &item_id)?;
            }
        }
        tx.execute(
            "UPDATE sessions SET status = 'running', updated_at = ?2 \
             WHERE id = ?1 AND archived_at IS NULL",
            params![sid, now],
        )?;
        let updated = get_session_on_conn(tx, sid)?;
        append_event_on_conn(
            tx,
            Some(sid),
            "agent.turn.started",
            &json!({
                "type": "turn.started",
                "sessionId": sid,
                "threadId": tid,
                "turnId": trid,
                "turn": {
                    "id": trid,
                    "sessionId": sid,
                    "threadId": tid,
                    "status": "running",
                    "startedAt": now
                }
            }),
        )?;
        if let Some(raw) = tx
            .query_row(
                "SELECT data FROM items WHERE session_id = ?1 AND turn_id = ?2
             AND kind = 'user_message' AND json_extract(data, '$.input.origin') = 'owner'
             ORDER BY position, rowid LIMIT 1",
                params![sid, trid],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            let item: Value = serde_json::from_str(&raw)?;
            record_turn_dequeue(tx, sid, trid, "sent")?;
            record_delivered_input(tx, sid, tid, trid, &item)?;
            crate::pm_wake::clear_pm_pending_wake_keys_on_conn(tx, sid)?;
        }
        clear_home_bound_turn_flag_on_tx(tx, sid, trid)?;
        let mut updated_val = serialize_session_record_value(&updated)?;
        crate::pm_wake::enrich_session_value_pm_pending_wake_on_conn(
            tx,
            &updated,
            &mut updated_val,
        )?;
        append_event_on_conn(
            tx,
            Some(sid),
            "session.updated",
            &json!({ "session": updated_val }),
        )?;
        Ok(true)
    }

    /// Persists an `assistant_message` item, marks the turn `'completed'`, saves `resume_token`, and returns the session to `'idle'`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn complete_session_turn(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        assistant_text: &str,
        resume_token: Option<&str>,
        file_evidence: Option<Value>,
    ) -> Result<Value, DbError> {
        self.complete_session_turn_with_params(CompleteSessionTurnParams {
            session_id,
            thread_id,
            turn_id,
            assistant_text,
            resume_token,
            file_evidence,
            genui_blocks: Vec::new(),
            expected_provider: None,
            expected_account_id: None,
        })
    }

    pub fn complete_session_turn_with_params(
        &self,
        input: CompleteSessionTurnParams<'_>,
    ) -> Result<Value, DbError> {
        self.complete_session_turn_inner(input, None, None, None, TurnTeamResults::Collected, None)
    }

    pub fn complete_session_turn_with_focus_delivery(
        &self,
        input: CompleteSessionTurnParams<'_>,
        compact_focus_delivery: CompactFocusDelivery,
    ) -> Result<Value, DbError> {
        self.complete_session_turn_inner(
            input,
            Some(compact_focus_delivery),
            None,
            None,
            TurnTeamResults::Collected,
            None,
        )
    }

    pub fn complete_session_turn_with_human_check(
        &self,
        input: CompleteSessionTurnParams<'_>,
        compact_focus_delivery: CompactFocusDelivery,
        human_check_finalize: Option<crate::human_checks::HumanCheckTurnFinalize>,
    ) -> Result<Value, DbError> {
        self.complete_session_turn_inner(
            input,
            Some(compact_focus_delivery),
            human_check_finalize,
            None,
            TurnTeamResults::Collected,
            None,
        )
    }

    pub fn complete_session_turn_with_human_check_and_pm_isolation(
        &self,
        input: CompleteSessionTurnParams<'_>,
        compact_focus_delivery: CompactFocusDelivery,
        human_check_finalize: Option<crate::human_checks::HumanCheckTurnFinalize>,
        pm_delegation_isolated: Option<bool>,
        team_results: TurnTeamResults,
        resume_update: Option<ResumeUpdate>,
    ) -> Result<Value, DbError> {
        self.complete_session_turn_inner(
            input,
            Some(compact_focus_delivery),
            human_check_finalize,
            pm_delegation_isolated,
            team_results,
            resume_update,
        )
    }

    fn complete_session_turn_inner(
        &self,
        input: CompleteSessionTurnParams<'_>,
        compact_focus_delivery: Option<CompactFocusDelivery>,
        human_check_finalize: Option<crate::human_checks::HumanCheckTurnFinalize>,
        pm_delegation_isolated: Option<bool>,
        team_results: TurnTeamResults,
        resume_update: Option<ResumeUpdate>,
    ) -> Result<Value, DbError> {
        let sid = input.session_id.to_string();
        let tid = input.thread_id.to_string();
        let trid = input.turn_id.to_string();
        let text = input.assistant_text.to_string();
        let resume = input
            .resume_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let exp_provider = input
            .expected_provider
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| normalize_session_provider_id(s).unwrap_or_else(|| s.to_ascii_lowercase()));
        let exp_account = input.expected_account_id.map(|opt| {
            opt.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        });
        let file_evidence = input.file_evidence;
        let genui_blocks = input.genui_blocks;
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let turn_status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 AND thread_id = ?3 LIMIT 1",
                        params![sid, trid, tid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(st) = turn_status else {
                    return Err(DbError::NotFound {
                        code: "turn_not_found",
                        message: format!("Turn {trid} not found for session {sid}"),
                    });
                };
                if !matches!(st.as_str(), "running" | "starting" | "queued") {
                    return Ok(json!({
                        "ok": false,
                        "skipped": true,
                        "sessionId": sid,
                        "turnId": trid,
                        "status": st
                    }));
                }

                let current_sess = get_session_on_conn(tx, &sid)?;
                let current_norm_provider =
                    normalize_session_provider_id(&current_sess.provider)
                        .unwrap_or_else(|| current_sess.provider.to_ascii_lowercase());
                let current_norm_account = current_sess
                    .account_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let identity_matches = exp_provider
                    .as_deref()
                    .is_none_or(|p| p == current_norm_provider)
                    && exp_account
                        .as_ref()
                        .is_none_or(|a| *a == current_norm_account);
                let compact_focus_blocked = match (identity_matches, compact_focus_delivery) {
                    (true, Some(delivery)) => {
                        is_manual_compact_resume_blocked_on_conn(tx, &sid, delivery)?
                    }
                    _ => false,
                };
                let effective_resume = if identity_matches && !compact_focus_blocked {
                    resume.clone()
                } else {
                    None
                };

                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, tid, now],
                )?;
                let unfinished_id = format!("{UNFINISHED_ANSWER_ITEM_PREFIX}{trid}");
                let has_unfinished: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM items WHERE session_id = ?1 AND id = ?2 AND turn_id = ?3 AND thread_id = ?4)",
                        params![sid, unfinished_id, trid, tid],
                        |r| r.get::<_, i64>(0),
                    )?
                    != 0;
                let effective_text = if has_unfinished && text.trim().is_empty() {
                    tx.query_row(
                        "SELECT json_extract(data, '$.text') FROM items \
                         WHERE session_id = ?1 AND id = ?2 AND turn_id = ?3 AND thread_id = ?4",
                        params![sid, unfinished_id, trid, tid],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                    .filter(|prev| !prev.trim().is_empty())
                    .unwrap_or_else(|| text.clone())
                } else {
                    text.clone()
                };
                let item_id = if has_unfinished {
                    unfinished_id
                } else {
                    new_uuid()
                };
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "assistant_message",
                    "status": "completed",
                    "text": effective_text
                });
                if let Some(evidence) = file_evidence {
                    item_json["fileEvidence"] = evidence;
                }
                if !genui_blocks.is_empty() {
                    item_json["genuiBlocks"] = Value::Array(
                        genui_blocks
                            .into_iter()
                            .map(|entry| stamp_genui_block_ids(entry, &item_id))
                            .collect(),
                    );
                }
                let data_json = serde_json::to_string(&item_json)?;
                let (next_pos, item_created_at) = if has_unfinished {
                    reserve_position_for_turn_on_tx(tx, &sid, &trid, Some(&item_id), &now)?
                } else {
                    (
                        tx.query_row(NEXT_ITEM_POSITION_SQL, [&sid], |r| r.get(0))?,
                        now.clone(),
                    )
                };
                if has_unfinished {
                    tx.execute(
                        "UPDATE items SET position = ?5, status = 'completed', data = ?6, created_at = ?7, updated_at = ?8 \
                         WHERE session_id = ?1 AND id = ?2 AND turn_id = ?3 AND thread_id = ?4",
                        params![sid, item_id, trid, tid, next_pos, data_json, item_created_at, now],
                    )?;
                } else {
                    tx.execute(
                        "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, 'assistant_message', 'completed', ?6, ?7, ?7)",
                        params![sid, item_id, tid, trid, next_pos, data_json, now],
                    )?;
                }
                upsert_item_search_on_conn(tx, &sid, &item_id, "assistant_message", &item_json)?;
                tx.execute(
                    "UPDATE turns SET status = 'completed', completed_at = ?3, \
                     error = CASE WHEN stop_reason = 'policy_stop' THEN NULL ELSE error END, \
                     stop_reason = NULL \
                     WHERE session_id = ?1 AND id = ?2",
                    params![sid, trid, now],
                )?;
                cancel_open_tool_calls_on_conn(tx, Some(&sid), &now)?;
                clear_home_bound_turn_flag_on_tx(tx, &sid, &trid)?;
                crate::pm_swarm::work::clear_work_request_turn_flag_on_conn(tx, &sid, &trid)?;
                let has_runnable_queued =
                    crate::held_queue::has_runnable_queued_turn_on_conn(tx, &sid)?;
                tx.execute(
                    "UPDATE sessions SET \
                     status = CASE \
                         WHEN EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting')) THEN 'running' \
                         WHEN ?4 != 0 THEN 'queued' \
                         WHEN status IN ('running', 'starting', 'queued') THEN 'idle' \
                         ELSE status \
                     END, \
                     resume_token = COALESCE(?2, resume_token), \
                     updated_at = ?3 \
                     WHERE id = ?1",
                    params![sid, effective_resume, now, i64::from(has_runnable_queued)],
                )?;
                if identity_matches {
                    let reseed_key = format!("session_account_reseed:{sid}");
                    tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&reseed_key])?;
                    if !compact_focus_blocked {
                        if let Some(update) = &resume_update {
                            apply_resume_update_on_tx(tx, &sid, update)?;
                        }
                        clear_session_manual_compact_handoff_pending_on_tx(tx, &sid)?;
                    }
                }
                let human_check_status = human_check_finalize
                    .map(|finalize| {
                        crate::human_checks::finalize_human_check_on_turn_complete(
                            tx,
                            &sid,
                            identity_matches,
                            finalize,
                        )
                    })
                    .transpose()?;
                let updated = get_session_on_conn(tx, &sid)?;
                if identity_matches
                    && let Some(isolated) = pm_delegation_isolated
                {
                    let iso_key = pm_delegation_isolation_flag_key(&sid);
                    if isolated && !compact_focus_blocked {
                        if let Some(ref tok) = effective_resume {
                            let digest = pm_delegation_isolation_token_digest(tok);
                            tx.execute(
                                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                                params![iso_key, digest, now],
                            )?;
                        } else if updated.resume_token.is_none() {
                            tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&iso_key])?;
                        } else {
                            tx.execute(
                                "DELETE FROM desk_flags WHERE key = ?1 AND value IN (?2, ?3)",
                                params![
                                    iso_key,
                                    PM_DELEGATION_RESEED_PENDING,
                                    PM_DELEGATION_RESEED_OFFERED
                                ],
                            )?;
                        }
                    } else if !isolated {
                        tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&iso_key])?;
                    }
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.item.completed",
                    &json!({
                        "type": "item.completed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "itemId": item_id,
                        "bodyOmitted": true
                    }),
                )?;
                if let TurnTeamResults::Missing(usage) = team_results {
                    record_missing_team_results_on_tx(tx, &sid, &tid, &trid, usage)?;
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.turn.completed",
                    &json!({
                        "type": "turn.completed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "turn": {
                            "id": trid,
                            "sessionId": sid,
                            "threadId": tid,
                            "status": "completed",
                            "completedAt": now
                        }
                    }),
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.finished",
                    &json!({
                        "sessionId": sid,
                        "projectId": updated.project_id,
                        "turnId": trid,
                        "dedupKey": format!("session.finished:{sid}:{trid}"),
                        "session": {
                            "id": sid,
                            "purpose": updated.purpose,
                            "workKey": updated.work_key,
                            "summary": Value::Null,
                            "outcome": "completed"
                        }
                    }),
                )?;
                let updated_val = serialize_session_record_value(&updated)?;
                let seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                let mut out = json!({
                    "ok": true,
                    "identityMatches": identity_matches,
                    "seq": seq,
                    "sessionId": sid,
                    "threadId": tid,
                    "turnId": trid,
                    "itemId": item_id,
                    "status": updated.status
                });
                if let Some(hc_status) = human_check_status {
                    out["humanCheckStatus"] = Value::String(hc_status.to_string());
                }
                Ok(out)
            })
        })
    }

    /// A stop/steer has already settled this turn. Attach only the observed
    /// response activity; never reopen the turn or modify the next response.
    pub fn record_interrupted_turn_files(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        files: Value,
    ) -> Result<(), DbError> {
        let item = json!({
            "id": format!("interrupted-files:{turn_id}"), "kind": "assistant_message",
            "status": "cancelled", "text": "", "fileEvidence": files,
        });
        self.insert_item_on_turn(session_id, thread_id, turn_id, "interrupted", &item)
    }

    pub fn record_unfinished_turn_answer(
        &self,
        session_id: &str,
        turn_id: &str,
        answer: &str,
    ) -> Result<(), DbError> {
        let thread_id: String = self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT thread_id FROM turns WHERE session_id = ?1 AND id = ?2",
                params![session_id, turn_id],
                |row| row.get(0),
            )?)
        })?;
        let item = json!({
            "id": format!("{UNFINISHED_ANSWER_ITEM_PREFIX}{turn_id}"), "kind": "assistant_message",
            "status": "completed", "text": answer,
        });
        self.insert_item_on_turn_statuses(
            session_id,
            &thread_id,
            turn_id,
            "running",
            "interrupted",
            &item,
        )
    }

    fn insert_item_on_turn(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        turn_status: &str,
        item: &Value,
    ) -> Result<(), DbError> {
        self.insert_item_on_turn_statuses(
            session_id,
            thread_id,
            turn_id,
            turn_status,
            turn_status,
            item,
        )
    }

    fn insert_item_on_turn_statuses(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        status_a: &str,
        status_b: &str,
        item: &Value,
    ) -> Result<(), DbError> {
        let now = now_iso();
        let id = item["id"].as_str().unwrap_or_default();
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            let encoded = serde_json::to_string(item)?;
            let existing: Option<String> = tx
                .query_row(
                    "SELECT data FROM items WHERE session_id=?1 AND id=?2 AND turn_id=?3 AND thread_id=?4 LIMIT 1",
                    params![session_id, id, turn_id, thread_id],
                    |r| r.get(0),
                )
                .optional()?;
            let changed = match existing {
                Some(prev) if is_unfinished_answer(item) && prev != encoded => {
                    let turn_matches: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id=?1 AND id=?2 AND thread_id=?3 AND status IN (?4,?5))",
                        params![session_id, turn_id, thread_id, status_a, status_b],
                        |r| r.get::<_, i64>(0),
                    )? != 0;
                    if turn_matches {
                        let (next_pos, item_created_at) = reserve_position_for_turn_on_tx(
                            tx,
                            session_id,
                            turn_id,
                            Some(id),
                            &now,
                        )?;
                        tx.execute(
                            "UPDATE items SET position=?5, status=?6, data=?7, created_at=?8, updated_at=?9 \
                             WHERE session_id=?1 AND id=?2 AND turn_id=?3 AND thread_id=?4",
                            params![
                                session_id,
                                id,
                                turn_id,
                                thread_id,
                                next_pos,
                                item["status"].as_str(),
                                encoded,
                                item_created_at,
                                now
                            ],
                        )? != 0
                    } else {
                        false
                    }
                }
                Some(_) => false,
                None if is_unfinished_answer(item) => {
                    let turn_matches: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id=?1 AND id=?2 AND thread_id=?3 AND status IN (?4,?5))",
                        params![session_id, turn_id, thread_id, status_a, status_b],
                        |r| r.get::<_, i64>(0),
                    )? != 0;
                    if turn_matches {
                        let (next_pos, item_created_at) =
                            reserve_position_for_turn_on_tx(tx, session_id, turn_id, None, &now)?;
                        tx.execute(
                            "INSERT INTO items \
                             (session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) \
                             VALUES (?1,?2,?3,?4,?5,'assistant_message',?6,?7,?8,?9)",
                            params![
                                session_id,
                                id,
                                thread_id,
                                turn_id,
                                next_pos,
                                item["status"].as_str(),
                                encoded,
                                item_created_at,
                                now
                            ],
                        )? != 0
                    } else {
                        false
                    }
                }
                None => {
                    tx.execute(
                        "INSERT INTO items
                         (session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at)
                         SELECT ?1,?2,?3,?4,(SELECT COALESCE(MAX(position),0)+1 FROM items WHERE session_id=?1),
                                'assistant_message',?8,?5,?6,?6 FROM turns
                         WHERE session_id=?1 AND id=?4 AND thread_id=?3 AND status IN (?7,?9)",
                        params![session_id, id, thread_id, turn_id, encoded, now, status_a, item["status"].as_str(), status_b],
                    )? != 0
                }
            };
            if changed {
                upsert_item_search_on_conn(tx, session_id, id, "assistant_message", item)?;
                append_event_on_conn(
                    tx,
                    Some(session_id),
                    "agent.item.completed",
                    &json!({
                        "type": "item.completed",
                        "sessionId": session_id,
                        "threadId": thread_id,
                        "turnId": turn_id,
                        "itemId": id,
                        "bodyOmitted": true,
                    }),
                )?;
            }
            Ok(())
        }))
    }

    pub fn fail_session_turn(
        &self,
        session_id: &str,
        thread_id: &str,
        turn_id: &str,
        error_code: &str,
        error_message: &str,
        file_evidence: Option<Value>,
    ) -> Result<Value, DbError> {
        self.fail_session_turn_with_params(FailSessionTurnParams {
            session_id,
            thread_id,
            turn_id,
            error_code,
            error_message,
            file_evidence,
            limit: LimitFailure::default(),
        })
    }

    /// Persists an `error` item, marks the turn `'failed'`, and returns the session to `'idle'`.
    pub fn fail_session_turn_with_params(
        &self,
        params: FailSessionTurnParams<'_>,
    ) -> Result<Value, DbError> {
        let FailSessionTurnParams {
            session_id,
            thread_id,
            turn_id,
            error_code,
            error_message,
            file_evidence,
            limit,
        } = params;
        self.fail_session_turn_with_limit_plan(FailSessionTurnWithLimitPlanParams {
            session_id,
            thread_id,
            turn_id,
            error_code,
            error_message,
            file_evidence,
            limit: LimitFailurePlan {
                resets_at: limit.resets_at,
                action: match limit.resume {
                    Some(request) => LimitFailureAction::AutoResume(request),
                    None => LimitFailureAction::None,
                },
            },
        })
    }

    pub fn fail_session_turn_with_limit_plan(
        &self,
        params: FailSessionTurnWithLimitPlanParams<'_>,
    ) -> Result<Value, DbError> {
        self.fail_session_turn_with_resume(params, None)
    }

    pub fn fail_session_turn_with_resume(
        &self,
        params: FailSessionTurnWithLimitPlanParams<'_>,
        resume: Option<FailedTurnResume>,
    ) -> Result<Value, DbError> {
        let FailSessionTurnWithLimitPlanParams {
            session_id,
            thread_id,
            turn_id,
            error_code,
            error_message,
            file_evidence,
            limit,
        } = params;
        let sid = session_id.to_string();
        let tid = thread_id.to_string();
        let trid = turn_id.to_string();
        let code = error_code.to_string();
        let msg = error_message.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let turn_status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 AND thread_id = ?3 LIMIT 1",
                        params![sid, trid, tid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(st) = turn_status else {
                    return Err(DbError::NotFound {
                        code: "turn_not_found",
                        message: format!("Turn {trid} not found for session {sid}"),
                    });
                };
                if !matches!(st.as_str(), "running" | "starting" | "queued") {
                    return Ok(json!({
                        "ok": false,
                        "skipped": true,
                        "sessionId": sid,
                        "turnId": trid,
                        "status": st
                    }));
                }

                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, tid, now],
                )?;
                let item_id = new_uuid();
                let next_pos: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                    [&sid],
                    |r| r.get(0),
                )?;
                let mut error_val = json!({
                    "code": code,
                    "message": msg,
                    "retryable": is_retryable_failure_code(&code),
                    "recoverable": true
                });
                if code == USAGE_LIMIT_CODE {
                    error_val["resetsAt"] = json!(limit.resets_at);
                }
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "error",
                    "status": "failed",
                    "error": error_val
                });
                if let Some(files) = file_evidence {
                    item_json["fileEvidence"] = files;
                }
                let data_json = serde_json::to_string(&item_json)?;
                let error_json = serde_json::to_string(&error_val)?;
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'error', 'failed', ?6, ?7, ?7)",
                    params![sid, item_id, tid, trid, next_pos, data_json, now],
                )?;
                upsert_item_search_on_conn(tx, &sid, &item_id, "error", &item_json)?;
                if let Some(resume) = resume {
                    let current = get_session_on_conn(tx, &sid)?;
                    if current.provider == resume.expected_provider
                        && current.account_id == resume.expected_account_id
                    {
                        match &resume.update {
                            ResumeUpdate::Clear => apply_resume_update_on_tx(tx, &sid, &resume.update)?,
                            ResumeUpdate::Bind { token, .. } => Self::set_session_resume_token_on_tx(
                                tx,
                                &current,
                                token,
                                Some(resume.focus),
                                resume.pm_isolated,
                                Some(&resume.update),
                            )?,
                        }
                    }
                }
                let keeps_provider_session =
                    crate::restart_continue::no_answer_keeps_provider_session_on_conn(
                        tx, &sid, &code,
                    )?;
                tx.execute(
                    "UPDATE turns SET status = 'failed', completed_at = ?3, error = ?4 \
                     WHERE session_id = ?1 AND id = ?2",
                    params![sid, trid, now, error_json],
                )?;
                clear_home_bound_turn_flag_on_tx(tx, &sid, &trid)?;
                crate::pm_swarm::work::clear_work_request_turn_flag_on_conn(tx, &sid, &trid)?;
                finalize_aborted_subagents_on_conn(tx, Some(&sid), &now)?;
                let clear_resume = i64::from(
                    is_resume_poisoning_failure_code(Some(code.as_str()))
                        && !keeps_provider_session,
                );
                let has_runnable_queued =
                    crate::held_queue::has_runnable_queued_turn_on_conn(tx, &sid)?;
                tx.execute(
                    "UPDATE sessions SET \
                     status = CASE \
                         WHEN EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting')) THEN 'running' \
                         WHEN ?4 != 0 THEN 'queued' \
                         WHEN status IN ('running', 'starting', 'queued') THEN 'idle' \
                         ELSE status \
                     END, \
                     resume_token = CASE WHEN ?3 != 0 THEN NULL ELSE resume_token END, \
                     updated_at = ?2 \
                     WHERE id = ?1",
                    params![sid, now, clear_resume, i64::from(has_runnable_queued)],
                )?;
                if clear_resume != 0 {
                    clear_resume_bindings_on_tx(tx, &sid)?;
                }
                let updated = get_session_on_conn(tx, &sid)?;
                if code == USAGE_LIMIT_CODE {
                    record_limit_failure_action_on_conn(tx, &updated, &trid, &limit.action)?;
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.item.completed",
                    &json!({
                        "type": "item.completed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "item": item_json
                    }),
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.turn.failed",
                    &json!({
                        "type": "turn.failed",
                        "sessionId": sid,
                        "threadId": tid,
                        "turnId": trid,
                        "error": error_val
                    }),
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.failed",
                    &json!({
                        "sessionId": sid,
                        "projectId": updated.project_id,
                        "turnId": trid,
                        "dedupKey": format!("session.failed:{sid}:{trid}"),
                        "error": error_val,
                        "session": {
                            "id": sid,
                            "purpose": updated.purpose,
                            "workKey": updated.work_key,
                            "outcome": "failed"
                        }
                    }),
                )?;
                let updated_val = serialize_session_record_value(&updated)?;
                let seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                Ok(json!({
                    "ok": true,
                    "seq": seq,
                    "sessionId": sid,
                    "threadId": tid,
                    "turnId": trid,
                    "itemId": item_id,
                    "status": updated.status
                }))
            })
        })
    }

    /// Clears a session's stored `resume_token` and emits `session.updated` so the next turn starts a fresh provider thread.
    pub fn clear_session_resume_token(&self, session_id: &str) -> Result<bool, DbError> {
        self.clear_session_resume_token_inner(session_id, false)
    }

    pub fn clear_session_resume_token_for_pm_reseed(
        &self,
        session_id: &str,
    ) -> Result<bool, DbError> {
        self.clear_session_resume_token_inner(session_id, true)
    }

    fn clear_session_resume_token_inner(
        &self,
        session_id: &str,
        mark_pm_reseed_offered: bool,
    ) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE sessions SET resume_token = NULL, updated_at = ?2 \
                     WHERE id = ?1 AND resume_token IS NOT NULL",
                    params![sid, now],
                )?;
                clear_resume_bindings_on_tx(tx, &sid)?;
                if mark_pm_reseed_offered && changed > 0 {
                    let pm_iso_key = pm_delegation_isolation_flag_key(&sid);
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![pm_iso_key, PM_DELEGATION_RESEED_OFFERED, now],
                    )?;
                }
                if changed > 0 {
                    let updated = get_session_on_conn(tx, &sid)?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.updated",
                        &json!({ "session": updated_val }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn has_pm_delegation_isolated_resume(
        &self,
        session_id: &str,
        resume_token: &str,
    ) -> Result<bool, DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(false);
        }
        let key = pm_delegation_isolation_flag_key(session_id);
        let expected = pm_delegation_isolation_token_digest(token);
        self.with_conn(|conn| {
            let stored: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(stored.as_deref().map(str::trim) == Some(expected.as_str()))
        })
    }

    pub fn has_pm_delegation_reseed_pending(&self, session_id: &str) -> Result<bool, DbError> {
        let key = pm_delegation_isolation_flag_key(session_id);
        self.with_conn(|conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1 AND value IN (?2, ?3))",
                params![
                    key,
                    PM_DELEGATION_RESEED_PENDING,
                    PM_DELEGATION_RESEED_OFFERED
                ],
                |row| row.get(0),
            )?;
            Ok(exists)
        })
    }

    pub fn mark_pm_delegation_reseed_offered(&self, session_id: &str) -> Result<bool, DbError> {
        let key = pm_delegation_isolation_flag_key(session_id);
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE desk_flags SET value = ?2, updated_at = ?3 \
                     WHERE key = ?1 AND value IN (?4, ?2)",
                    params![
                        key,
                        PM_DELEGATION_RESEED_OFFERED,
                        now,
                        PM_DELEGATION_RESEED_PENDING
                    ],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn revert_pm_delegation_reseed_to_pending(
        &self,
        session_id: &str,
    ) -> Result<bool, DbError> {
        let key = pm_delegation_isolation_flag_key(session_id);
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE desk_flags SET value = ?2, updated_at = ?3 \
                     WHERE key = ?1 AND value = ?4",
                    params![
                        key,
                        PM_DELEGATION_RESEED_PENDING,
                        now,
                        PM_DELEGATION_RESEED_OFFERED
                    ],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn get_session_resume_anchor(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionResumeAnchor>, DbError> {
        let key = format!("session_resume_anchor:{session_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(val) = raw
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
            else {
                return Ok(None);
            };
            let Some(token) = val
                .get("resumeToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(None);
            };
            let floor_position = val
                .get("floorPosition")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0);
            let seen_turns: Vec<String> = val
                .get("seenTurnIds")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if floor_position == 0 && seen_turns.is_empty() {
                return Ok(None);
            }
            Ok(Some(SessionResumeAnchor {
                resume_token: token.to_string(),
                floor_position,
                seen_turn_ids: seen_turns,
            }))
        })
    }

    pub fn set_session_resume_anchor(
        &self,
        session_id: &str,
        resume_token: &str,
        seen_turn_ids: &[String],
        floor_position_hint: i64,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            Self::set_session_resume_anchor_on_tx(
                tx,
                session_id,
                resume_token,
                seen_turn_ids,
                floor_position_hint,
            )
        })
    }

    pub fn set_session_resume_account_id(
        &self,
        session_id: &str,
        resume_token: &str,
        account_id: Option<&str>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            Self::set_session_resume_account_id_on_tx(tx, session_id, resume_token, account_id)
        })
    }

    pub fn set_agy_session_identity(
        &self,
        session_id: &str,
        resume_token: &str,
        subject: &str,
        organization: Option<&str>,
        source: &str,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            Self::set_agy_session_identity_on_tx(
                tx,
                session_id,
                resume_token,
                subject,
                organization,
                source,
            )
        })
    }

    fn set_session_resume_anchor_on_tx(
        tx: &Connection,
        session_id: &str,
        resume_token: &str,
        seen_turn_ids: &[String],
        floor_position_hint: i64,
    ) -> Result<(), DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(());
        }
        let sid = session_id.to_string();
        let key = format!("session_resume_anchor:{sid}");
        let token_owned = token.to_string();
        let incoming: Vec<String> = seen_turn_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        let floor_hint = floor_position_hint.max(0);
        if floor_hint == 0 && incoming.is_empty() {
            return Ok(());
        }
        let now = now_iso();
        let existing = tx
            .query_row(
                "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                [&key],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .filter(|val| val.get("resumeToken").and_then(Value::as_str) == Some(&token_owned));
        let mut floor_position = existing
            .as_ref()
            .and_then(|val| val.get("floorPosition").and_then(Value::as_i64))
            .unwrap_or(0)
            .max(floor_hint);
        let mut merged: Vec<String> = existing
            .as_ref()
            .and_then(|val| val.get("seenTurnIds").and_then(Value::as_array).cloned())
            .map(|arr| {
                arr.into_iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        for tid in &incoming {
            if !merged.iter().any(|existing_id| existing_id == tid) {
                merged.push(tid.clone());
            }
        }
        const MAX_ANCHOR_TURN_IDS: usize = 512;
        if merged.len() > MAX_ANCHOR_TURN_IDS {
            let drop_count = merged.len() - MAX_ANCHOR_TURN_IDS;
            for evicted_tid in &merged[..drop_count] {
                let evicted_max: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), 0) FROM items \
                     WHERE session_id = ?1 AND turn_id = ?2",
                    params![sid, evicted_tid],
                    |row| row.get(0),
                )?;
                if evicted_max > floor_position {
                    floor_position = evicted_max;
                }
            }
            merged.drain(..drop_count);
        }
        let payload = json!({
            "resumeToken": token_owned,
            "floorPosition": floor_position,
            "seenTurnIds": merged
        })
        .to_string();
        tx.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, payload, now],
        )?;
        Ok(())
    }

    fn set_session_resume_account_id_on_tx(
        tx: &Connection,
        session_id: &str,
        resume_token: &str,
        account_id: Option<&str>,
    ) -> Result<(), DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(());
        }
        let key = format!("session_resume_account:{session_id}");
        let norm_account = account_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let payload = json!({
            "resumeToken": token,
            "accountId": norm_account,
        })
        .to_string();
        let now = now_iso();
        tx.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, payload, now],
        )?;
        Ok(())
    }

    fn set_agy_session_identity_on_tx(
        tx: &Connection,
        session_id: &str,
        resume_token: &str,
        subject: &str,
        organization: Option<&str>,
        source: &str,
    ) -> Result<(), DbError> {
        let token = resume_token.trim();
        let subject = subject.trim();
        let source = source.trim();
        if token.is_empty() || subject.is_empty() || !matches!(source, "acp_session" | "cli_status")
        {
            return Ok(());
        }
        let key = format!("agy_session_identity:{session_id}");
        let org = organization
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let payload = json!({
            "resumeToken": token,
            "subject": subject,
            "organization": org,
            "source": source,
        })
        .to_string();
        let now = now_iso();
        tx.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, payload, now],
        )?;
        Ok(())
    }
    pub fn get_agy_session_identity(
        &self,
        session_id: &str,
        resume_token: &str,
    ) -> Result<Option<(String, Option<String>, String)>, DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(None);
        }
        let key = format!("agy_session_identity:{session_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(val) = raw
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .filter(|v| v.get("resumeToken").and_then(Value::as_str) == Some(token))
            else {
                return Ok(None);
            };
            let Some(subject) = val
                .get("subject")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return Ok(None);
            };
            let organization = val
                .get("organization")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let Some(source) = val
                .get("source")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| matches!(*s, "acp_session" | "cli_status"))
                .map(ToString::to_string)
            else {
                return Ok(None);
            };
            Ok(Some((subject, organization, source)))
        })
    }

    /// Returns the account binding recorded for `session_id`'s current `resume_token` (`Some(account_id_opt)` when known, `None` when unknown).
    pub fn get_session_resume_account_id(
        &self,
        session_id: &str,
        resume_token: &str,
    ) -> Result<Option<Option<String>>, DbError> {
        let token = resume_token.trim();
        if token.is_empty() {
            return Ok(None);
        }
        let key = format!("session_resume_account:{session_id}");
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(val) = raw
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                && val.get("resumeToken").and_then(Value::as_str) == Some(token)
            {
                let acct = val
                    .get("accountId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                return Ok(Some(acct));
            }
            let legacy_acct: Option<String> = conn
                .query_row(
                    "SELECT account_id FROM usage_ledger \
                     WHERE session_id = ?1 AND source != 'utility' AND account_id IS NOT NULL AND TRIM(account_id) != '' \
                     ORDER BY updated_at DESC, ts DESC, rowid DESC \
                     LIMIT 1",
                    [session_id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(legacy_acct.map(|acct| {
                let trimmed = acct.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }))
        })
    }

    pub fn set_session_login_in_use(
        &self,
        session_id: &str,
        provider: &str,
        account_id: Option<&str>,
    ) -> Result<(), DbError> {
        let key = session_login_key(session_id, provider);
        self.with_write_tx(|tx| {
            let known: Option<String> = tx
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1",
                    [&key],
                    |row| row.get(0),
                )
                .optional()?;
            let answered = match known.map(|raw| serde_json::from_str::<Value>(&raw)) {
                Some(login) => login.is_ok_and(|login| {
                    login["answered"] == true && login["accountId"].as_str() == account_id
                }),
                None => {
                    session_login_on_conn(tx, session_id, provider)?
                        .is_some_and(|used| used.as_deref() == account_id)
                        && tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM turns t \
                             WHERE t.session_id = ?1 AND t.status = 'completed' AND (\
                             EXISTS(SELECT 1 FROM usage_ledger u WHERE u.session_id = ?1 \
                             AND u.turn_id = t.id AND u.provider = ?2) \
                             OR NOT EXISTS(SELECT 1 FROM usage_ledger u \
                             WHERE u.session_id = ?1 AND u.turn_id = t.id)))",
                            params![session_id, provider],
                            |row| row.get(0),
                        )?
                }
            };
            let login = json!({ "accountId": account_id, "answered": answered });
            write_session_login_on_conn(tx, &key, &login.to_string())
        })
    }

    pub fn use_picked_host_login(&self, session_id: &str, provider: &str) -> Result<(), DbError> {
        self.with_write_tx(|tx| remember_picked_host_login_on_conn(tx, session_id, provider))
    }

    pub fn set_bot_turn_login(
        &self,
        session_id: &str,
        turn_id: &str,
        provider: &str,
        account_id: Option<&str>,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            write_bot_turn_login_on_conn(tx, session_id, turn_id, provider, account_id)
        })
    }

    pub fn bot_turn_login(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<(String, Option<String>)>, DbError> {
        let key = format!("{BOT_TURN_LOGIN_PREFIX}{session_id}:{turn_id}");
        Ok(self
            .get_policy_flag(&key)?
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|login| {
                let provider = login["provider"].as_str()?.to_string();
                Some((
                    provider,
                    login["accountId"].as_str().map(ToString::to_string),
                ))
            }))
    }

    pub fn active_turns_carry_own_login(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(f.key) > 0 AND COUNT(f.key) = COUNT(*) FROM turns t \
                 LEFT JOIN desk_flags f ON f.key = ?2 || t.session_id || ':' || t.id \
                 WHERE t.session_id = ?1 AND t.status IN ('running', 'starting', 'queued')",
                params![session_id, BOT_TURN_LOGIN_PREFIX],
                |row| row.get(0),
            )?)
        })
    }

    pub fn session_has_client_message(
        &self,
        session_id: &str,
        body: &Value,
    ) -> Result<bool, DbError> {
        let Some(client_message_id) = extract_client_message_id(body)? else {
            return Ok(false);
        };
        self.with_conn(|conn| {
            find_turn_by_client_message_id_on_conn(conn, session_id, &client_message_id)
                .map(|found| found.is_some())
        })
    }

    pub fn confirm_session_login(&self, session_id: &str, provider: &str) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            tx.execute(
                "UPDATE desk_flags SET value = json_set(value, '$.answered', json('true')) \
                 WHERE key = ?1 AND value != ?2",
                params![
                    session_login_key(session_id, provider),
                    UNKNOWN_SESSION_LOGIN
                ],
            )?;
            Ok(())
        })
    }

    pub fn session_login_in_use(
        &self,
        session_id: &str,
        provider: &str,
    ) -> Result<Option<Option<String>>, DbError> {
        self.with_conn(|conn| session_login_on_conn(conn, session_id, provider))
    }

    pub fn release_unproven_session_login(
        &self,
        session_id: &str,
        provider: &str,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            tx.execute(
                "UPDATE desk_flags SET value = ?2 \
                 WHERE key = ?1 AND json_extract(value, '$.answered') IS NOT 1",
                params![
                    session_login_key(session_id, provider),
                    UNKNOWN_SESSION_LOGIN
                ],
            )?;
            Ok(())
        })
    }

    pub fn has_active_session_turn(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let active: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued'))",
                [session_id],
                |row| row.get(0),
            )?;
            Ok(active)
        })
    }

    pub fn has_running_session_turn(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting'))",
                [session_id],
                |row| row.get(0),
            )?)
        })
    }

    pub fn has_session_account_reseed(&self, session_id: &str) -> Result<bool, DbError> {
        let key = format!("session_account_reseed:{session_id}");
        self.with_conn(|conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1 AND value IN ('1', 'pending', 'offered'))",
                [&key],
                |row| row.get(0),
            )?;
            Ok(exists)
        })
    }

    pub fn session_account_reseed_state(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        let key = format!("session_account_reseed:{session_id}");
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM desk_flags WHERE key = ?1",
                [&key],
                |row| row.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn set_session_account_reseed_state(
        &self,
        session_id: &str,
        state: &str,
    ) -> Result<(), DbError> {
        let normalized = match state.trim() {
            "pending" | "1" => "pending",
            "offered" => "offered",
            _ => {
                return Err(DbError::InvalidInput {
                    code: "invalid_reseed_state",
                    message: format!("Unsupported session reseed state: {state}"),
                });
            }
        };
        let key = format!("session_account_reseed:{session_id}");
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![key, normalized, now],
                )?;
                Ok(())
            })
        })
    }

    pub fn mark_session_account_reseed_offered(&self, session_id: &str) -> Result<bool, DbError> {
        let key = format!("session_account_reseed:{session_id}");
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE desk_flags SET value = 'offered', updated_at = ?2 \
                     WHERE key = ?1 AND value IN ('1', 'pending', 'offered')",
                    params![key, now],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn revert_session_account_reseed_to_pending(
        &self,
        session_id: &str,
    ) -> Result<bool, DbError> {
        let key = format!("session_account_reseed:{session_id}");
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE desk_flags SET value = 'pending', updated_at = ?2 \
                     WHERE key = ?1 AND value = 'offered'",
                    params![key, now],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn set_session_account_for_rotation(
        &self,
        session_id: &str,
        account_id: &str,
        reseed_state: Option<&str>,
    ) -> Result<SessionRecord, DbError> {
        let now = now_iso();
        let reseed_norm = match reseed_state {
            Some("offered") => Some("offered"),
            Some("pending" | "1") => Some("pending"),
            Some(other) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_reseed_state",
                    message: format!("Unsupported session reseed state: {other}"),
                });
            }
            None => None,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE sessions SET account_id = ?2, resume_token = NULL, updated_at = ?3 WHERE id = ?1",
                    params![session_id, account_id, now],
                )?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key IN (?1, ?2, ?3, ?4)",
                    params![
                        format!("session_resume_anchor:{session_id}"),
                        format!("session_resume_account:{session_id}"),
                        format!("agy_session_identity:{session_id}"),
                        pm_delegation_isolation_flag_key(session_id),
                    ],
                )?;
                if let Some(state) = reseed_norm {
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![format!("session_account_reseed:{session_id}"), state, now],
                    )?;
                }
                get_session_on_conn(tx, session_id)
            })
        })
    }

    pub fn compare_and_swap_session_account_for_rotation(
        &self,
        session_id: &str,
        expected_version: i64,
        account_id: &str,
        reseed_state: Option<&str>,
    ) -> Result<Option<(SessionRecord, i64)>, DbError> {
        let now = now_iso();
        let reseed_norm = match reseed_state {
            Some("offered") => Some("offered"),
            Some("pending" | "1") => Some("pending"),
            Some(other) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_reseed_state",
                    message: format!("Unsupported session reseed state: {other}"),
                });
            }
            None => None,
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let has_versions_table: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_account_versions')",
                    [],
                    |r| r.get(0),
                )?;
                let current_version = if has_versions_table {
                    tx.query_row(
                        "SELECT version FROM session_account_versions WHERE session_id = ?1",
                        params![session_id],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .unwrap_or(1)
                    .max(1)
                } else {
                    1
                };
                if current_version != expected_version {
                    return Ok(None);
                }
                tx.execute(
                    "UPDATE sessions SET account_id = ?2, resume_token = NULL, updated_at = ?3 WHERE id = ?1",
                    params![session_id, account_id, now],
                )?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key IN (?1, ?2, ?3, ?4)",
                    params![
                        format!("session_resume_anchor:{session_id}"),
                        format!("session_resume_account:{session_id}"),
                        format!("agy_session_identity:{session_id}"),
                        pm_delegation_isolation_flag_key(session_id),
                    ],
                )?;
                if let Some(state) = reseed_norm {
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![format!("session_account_reseed:{session_id}"), state, now],
                    )?;
                }
                let next_version = current_version.saturating_add(1).max(2);
                if has_versions_table {
                    tx.execute(
                        "INSERT INTO session_account_versions (session_id, version) \
                         VALUES (?1, ?2) \
                         ON CONFLICT(session_id) DO UPDATE SET version = excluded.version",
                        params![session_id, next_version],
                    )?;
                }
                Ok(Some((get_session_on_conn(tx, session_id)?, next_version)))
            })
        })
    }

    pub fn resolve_side_chat_request_turn_id(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let head: Option<(String, String)> = conn
                .query_row(
                    "SELECT id, COALESCE(kind, '') FROM turns \
                     WHERE session_id = ?1 \
                     ORDER BY CASE WHEN status IN ('running', 'starting') THEN 0 ELSE 1 END ASC, \
                              rowid DESC \
                     LIMIT 1",
                    [session_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((mut turn_id, mut kind)) = head else {
                return Ok(None);
            };
            let mut visited = std::collections::HashSet::new();
            for step in 0..=16 {
                if !visited.insert(turn_id.clone()) {
                    return Err(DbError::Conflict {
                        code: "recovery_chain_cycle",
                        message: "Side chat resume recovery chain contains a cycle".to_string(),
                    });
                }
                if kind != "resume_recovery" {
                    return Ok(Some(turn_id));
                }
                if step == 16 {
                    return Err(DbError::Conflict {
                        code: "recovery_chain_too_deep",
                        message: "Side chat resume recovery chain exceeded maximum depth"
                            .to_string(),
                    });
                }
                if let Some(src) =
                    crate::material_refs::load_recovery_source(conn, session_id, &turn_id)?
                    && !src.trim().is_empty()
                {
                    if visited.contains(&src) {
                        return Err(DbError::Conflict {
                            code: "recovery_chain_cycle",
                            message: "Side chat resume recovery chain contains a cycle".to_string(),
                        });
                    }
                    let Some(src_kind): Option<String> = conn
                        .query_row(
                            "SELECT COALESCE(kind, '') FROM turns \
                             WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                            params![session_id, src],
                            |r| r.get(0),
                        )
                        .optional()?
                    else {
                        return Err(DbError::Conflict {
                            code: "recovery_source_missing",
                            message: "Side chat resume recovery source turn is missing".to_string(),
                        });
                    };
                    turn_id = src;
                    kind = src_kind;
                    continue;
                }
                let fallback: Option<String> = conn
                    .query_row(
                        "SELECT i.turn_id FROM items i \
                         JOIN turns t ON t.session_id = i.session_id AND t.id = ?2 \
                         WHERE i.session_id = ?1 AND i.kind = 'user_message' \
                           AND i.created_at <= t.started_at \
                         ORDER BY i.position DESC LIMIT 1",
                        params![session_id, turn_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                return fallback.map(Some).ok_or_else(|| DbError::Conflict {
                    code: "recovery_source_missing",
                    message: "Side chat resume recovery source turn is missing".to_string(),
                });
            }
            Err(DbError::Conflict {
                code: "recovery_chain_too_deep",
                message: "Side chat resume recovery chain exceeded maximum depth".to_string(),
            })
        })
    }

    pub fn resume_session_recovery(&self, session_id: &str) -> Result<Value, DbError> {
        self.resume_session_recovery_inner(session_id, None, None, None)
    }

    pub fn continue_session_after_restart(
        &self,
        session_id: &str,
        cut_turn_id: &str,
        source_turn_id: Option<&str>,
    ) -> Result<Value, DbError> {
        self.resume_session_recovery_inner(
            session_id,
            Some(source_turn_id),
            Some(cut_turn_id),
            None,
        )
    }

    pub fn resume_session_recovery_for_turn(
        &self,
        session_id: &str,
        source_turn_id: Option<&str>,
    ) -> Result<Value, DbError> {
        self.resume_session_recovery_inner(session_id, Some(source_turn_id), None, None)
    }

    pub fn queue_prepared_recovery(
        &self,
        session_id: &str,
        source_turn_id: Option<&str>,
        cut_turn_id: Option<&str>,
        prompt: &str,
    ) -> Result<Value, DbError> {
        self.resume_session_recovery_inner(
            session_id,
            Some(source_turn_id),
            cut_turn_id,
            Some(prompt),
        )
    }

    fn resume_session_recovery_inner(
        &self,
        session_id: &str,
        source_turn: Option<Option<&str>>,
        continues_cut_turn: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<Value, DbError> {
        let sid = session_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, &sid)?;
                session.validate_wire_role()?;
                if session.archived_at.is_some() || session.status == "archived" {
                    return Err(DbError::Conflict {
                        code: "session_archived",
                        message: format!("Session {sid} is archived"),
                    });
                }
                if mid_turn::has_unsure(tx, &sid)? {
                    return Err(DbError::Conflict {
                        code: "delivery_unsure",
                        message: "Resolve the unconfirmed delivery before resuming".to_string(),
                    });
                }
                let stops_at_limit =
                    continues_cut_turn.is_none() && is_stopping_at_limit_on_conn(tx, &sid)?;
                if !stops_at_limit {
                    crate::session_cli_processes::ensure_no_unverified_cli_process_on_conn(
                        tx, &sid,
                    )?;
                }
                let goes_before_the_queue = continues_cut_turn.is_some()
                    || crate::restart_continue::only_wakes_wait_on_conn(tx, &sid)?;
                let new_turn_id = new_uuid();
                let turn_id = match continues_cut_turn {
                    Some(cut) => {
                        refuse_spent_team_on_conn(tx, &sid)?;
                        require_team_slot_on_conn(tx, &sid, self.team_turn_limit())?;
                        crate::restart_continue::claim_on_tx(tx, &sid, cut, &new_turn_id)?
                    }
                    None => {
                        crate::restart_continue::close_restart_continue_on_conn(
                            tx,
                            &sid,
                            RestartContinueReason::Replaced,
                        )?;
                        new_turn_id
                    }
                };
                let active_turn_id: Option<String> = tx
                    .query_row(
                        "SELECT id FROM turns
                         WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued')
                           AND (status <> 'queued' OR (?3 = 0 AND COALESCE(held_state, '') <> ?2))
                           AND (?4 = 0 OR (status = 'queued' AND COALESCE(kind, '') <> ?5))
                         ORDER BY started_at DESC, rowid DESC
                         LIMIT 1",
                        params![
                            &sid,
                            crate::held_queue::HELD_STATE_ARCHIVED_LEFTOVER,
                            goes_before_the_queue,
                            stops_at_limit,
                            crate::pm_wake::PM_WAKE_TURN_KIND
                        ],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(turn_id) = active_turn_id {
                    let may_renew = stops_at_limit || !is_running_on_conn(tx, &sid)?;
                    if continues_cut_turn.is_none()
                        && may_renew
                        && is_team_spent_on_conn(tx, &sid)?
                    {
                        renew_team_to_continue_on_conn(tx, &sid)?;
                    }
                    return Ok(json!({
                        "ok": true,
                        "sessionId": sid,
                        "alreadyQueued": true,
                        "turnId": turn_id,
                    }));
                }
                ensure_session_worktree_available_on_conn(tx, &sid)?;
                clear_limit_resume_on_conn(tx, &sid)?;
                if continues_cut_turn.is_none() {
                    renew_team_to_continue_on_conn(tx, &sid)?;
                }
                let thread_id = session.root_thread_id.unwrap_or_else(|| sid.clone());
                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, thread_id, now],
                )?;
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind)
                     VALUES (?1, ?2, ?3, 'queued', ?4, 'resume_recovery')
                     ON CONFLICT(session_id, id) DO UPDATE SET started_at = excluded.started_at",
                    params![sid, turn_id, thread_id, now],
                )?;
                if let Some(prompt) = prompt {
                    crate::write::set_policy_flag_on_tx(
                        tx,
                        &format!("queued_recovery:{sid}"),
                        &json!({"turnId":turn_id, "prompt":prompt}).to_string(),
                        chrono::Utc::now().timestamp_millis(),
                    )?;
                }
                if let Some(source_turn_id) = source_turn {
                    crate::material_refs::save_recovery_source_tx(
                        tx,
                        &sid,
                        &turn_id,
                        source_turn_id,
                    )?;
                }
                af_desk_db_sessions::pm_swarm::work::revoke_session_work_task_tokens_on_conn(
                    tx, &sid,
                )?;
                af_desk_db_sessions::pm_swarm::work::clear_auto_pause_for_session_on_conn(
                    tx, &sid,
                )?;
                if !stops_at_limit {
                    tx.execute(
                        "UPDATE sessions SET status = 'queued', updated_at = ?2 WHERE id = ?1",
                        params![sid, now],
                    )?;
                }
                let _ = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.resume_recovery",
                    &json!({
                        "sessionId": sid,
                        "threadId": thread_id,
                        "turnId": turn_id,
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "alreadyQueued": false,
                    "turnId": turn_id,
                }))
            })
        })
    }

    pub fn fork_session(
        &self,
        source_id: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let source = self.get_session(source_id)?;
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| source.title.clone().map(|t| format!("{t} (fork)")));
        let body_autonomy = crate::settings::requested_autonomy(body);
        let raw_body_meta = body.get("startMeta").or_else(|| body.get("start_meta"));
        let body_explicit_flag = raw_body_meta
            .and_then(|m| m.get("autonomyExplicit"))
            .and_then(Value::as_bool);
        let source_explicit = source
            .start_meta
            .as_ref()
            .and_then(|m| m.get("autonomyExplicit"))
            .and_then(Value::as_bool)
            == Some(true);
        let (autonomy, autonomy_explicit) =
            if let Some(explicit) = body_autonomy.filter(|_| body_explicit_flag != Some(false)) {
                (explicit.to_string(), true)
            } else if crate::models::is_read_only_chat(source.forked_from.as_ref()) {
                ("read_only".to_string(), true)
            } else if source_explicit {
                (source.autonomy.clone(), true)
            } else {
                (
                    body_autonomy
                        .unwrap_or(source.autonomy.as_str())
                        .to_string(),
                    false,
                )
            };
        let mut start_meta =
            crate::settings::with_autonomy_explicit_meta(raw_body_meta, autonomy_explicit);
        if let Some(meta_obj) = start_meta.as_object_mut() {
            if !meta_obj.contains_key("sessionMode")
                && !meta_obj.contains_key("session_mode")
                && let Some(mode) = source.session_mode.as_ref()
            {
                meta_obj.insert("sessionMode".to_string(), mode.clone());
            }
            if !meta_obj.contains_key("lens")
                && let Some(lens) = source.lens.as_ref()
            {
                meta_obj.insert("lens".to_string(), lens.clone());
            }
        }
        let detached = source.worktree_removed_at.is_some()
            || self.with_conn(|conn| {
                ensure_session_worktree_available_on_conn(conn, &source.id)?;
                worktree_was_replaced_on_conn(conn, &source)
            })?;
        let propagated_worktree = if !detached {
            source
                .worktree_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        } else {
            None
        };
        let propagated_cwd = if detached
            && source
                .worktree_path
                .as_deref()
                .is_some_and(|wt| worktree_path_covers_cwd(wt, &source.cwd))
        {
            String::new()
        } else {
            source.cwd.clone()
        };
        let turn_id = body
            .get("turnId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut forked_from = json!({
            "sessionId": source.id,
            "checkpoint": Value::Null,
            "kind": "fork",
        });
        if let Some(tid) = turn_id {
            forked_from["turnId"] = Value::String(tid.to_string());
        }
        let target_provider = body
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or(&source.provider);
        let target_model = body
            .get("model")
            .and_then(Value::as_str)
            .or(source.model.as_deref());
        let inherited_service_tier = (target_provider == source.provider
            && target_model == source.model.as_deref())
        .then_some(source.service_tier.as_deref())
        .flatten();
        let input = json!({
            "projectId": source.project_id,
            "role": source.role,
            "parentSessionId": source.id,
            "startedBy": { "kind": "user" },
            "purpose": body.get("purpose").and_then(Value::as_str).unwrap_or(&source.purpose),
            "scope": source.scope,
            "title": title,
            "provider": target_provider,
            "model": target_model,
            "effort": source.effort,
            "serviceTier": inherited_service_tier,
            "autonomy": autonomy,
            "startMeta": start_meta,
            "status": "idle",
            "cwd": propagated_cwd,
            "worktreePath": propagated_worktree,
            "forkedFrom": forked_from,
            "accountId": source.account_id
        });
        let data_dir = self.data_dir().map(Path::to_path_buf);
        let detected_branch = self.resolve_public_session_git_branch(&input)?;
        let git_refs = SessionGitRefs {
            branch: detected_branch.as_deref(),
            base_branch: None,
        };
        let src_id = source.id.clone();
        let record_cutoff = turn_id.is_none();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (session, seq) = create_session_on_conn_with_git_refs(
                    tx,
                    &input,
                    data_dir.as_deref(),
                    &git_refs,
                    initiator,
                    None,
                )?;
                if record_cutoff {
                    record_fork_cutoff_on_tx(tx, &src_id, &session.id)?;
                }
                Ok((session, seq))
            })
        })
    }

    pub fn create_side_chat_session(
        &self,
        source_id: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let source = self.get_session(source_id)?;
        source.validate_wire_role()?;
        if source.archived_at.is_some() || source.status == "archived" {
            return Err(DbError::Conflict {
                code: "session_archived",
                message: "Cannot start a side chat on an archived session".to_string(),
            });
        }
        if let Some(pid) = source.project_id.as_deref()
            && let Ok(project) = self.get_project(pid)
            && project.archived_at.is_some()
        {
            return Err(DbError::Conflict {
                code: "project_archived",
                message: "Cannot start a side chat in an archived project".to_string(),
            });
        }
        if source
            .forked_from
            .as_ref()
            .and_then(|v| v.get("kind"))
            .and_then(Value::as_str)
            == Some("side_chat")
        {
            return Err(DbError::Conflict {
                code: "side_chat_nested",
                message: "Cannot start a side chat from another side chat".to_string(),
            });
        }
        let question = body
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let turn_id = body
            .get("turnId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(tid) = turn_id
            && !self.list_turns(&source.id)?.iter().any(|t| t.id == tid)
        {
            return Err(DbError::NotFound {
                code: "turn_not_found",
                message: format!("Turn '{tid}' not found in session '{}'", source.id),
            });
        }
        let id = new_uuid();
        let src_prefix: String = source.id.chars().take(8).collect();
        let id_prefix: String = id.chars().take(8).collect();
        let title = question
            .and_then(derive_first_line_title)
            .unwrap_or_else(|| "Side chat".to_string());
        let purpose = question
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("Side chat: {}", source.purpose));
        let cwd = if source.worktree_removed_at.is_none()
            && let Some(wt) = source
                .worktree_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && Path::new(s).is_dir())
        {
            wt.to_string()
        } else {
            source.cwd.clone()
        };
        let mut start_meta = serde_json::Map::new();
        start_meta.insert("autonomyExplicit".to_string(), Value::Bool(true));
        start_meta.insert("sideChat".to_string(), Value::Bool(true));
        if let Some(mode) = source.session_mode.as_ref() {
            start_meta.insert("sessionMode".to_string(), mode.clone());
        }
        if let Some(lens) = source.lens.as_ref() {
            start_meta.insert("lens".to_string(), lens.clone());
        }
        let mut forked_from = json!({
            "sessionId": source.id,
            "checkpoint": Value::Null,
            "kind": "side_chat",
        });
        if let Some(tid) = turn_id {
            forked_from["turnId"] = Value::String(tid.to_string());
        }
        let target_provider = body
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or(&source.provider);
        let target_model = body
            .get("model")
            .and_then(Value::as_str)
            .or(source.model.as_deref());
        let inherited_service_tier = (target_provider == source.provider
            && target_model == source.model.as_deref())
        .then_some(source.service_tier.as_deref())
        .flatten();
        let input = json!({
            "id": id,
            "projectId": source.project_id,
            "role": "agent",
            "parentSessionId": source.id,
            "startedBy": { "kind": "user" },
            "purpose": purpose,
            "workKey": format!("side-chat:{src_prefix}:{id_prefix}"),
            "scope": source.scope,
            "title": title,
            "provider": target_provider,
            "model": target_model,
            "effort": source.effort,
            "serviceTier": inherited_service_tier,
            "autonomy": "read_only",
            "planMode": false,
            "startMeta": Value::Object(start_meta),
            "status": "idle",
            "cwd": cwd,
            "worktreePath": Value::Null,
            "forkedFrom": forked_from,
            "accountId": source.account_id
        });
        self.create_session(&input, initiator)
    }

    pub fn enqueue_session_message_with_sender(
        &self,
        session_id: &str,
        input: &Value,
        sender: Option<&str>,
        new_artifact_ids: &[String],
        sender_device: Option<&crate::held_queue::VerifiedSenderDevice>,
        publish: Option<&mut dyn FnMut() -> std::io::Result<()>>,
    ) -> Result<(QueuedMessageRecord, Vec<QueuedMessageRecord>), DbError> {
        self.enqueue_session_message_with_sender_on_tx(
            session_id,
            input,
            sender,
            new_artifact_ids,
            sender_device,
            SessionQueueHooks {
                on_tx: None,
                publish,
            },
        )
    }

    pub fn enqueue_session_message_with_sender_on_tx(
        &self,
        session_id: &str,
        input: &Value,
        sender: Option<&str>,
        new_artifact_ids: &[String],
        sender_device: Option<&crate::held_queue::VerifiedSenderDevice>,
        hooks: SessionQueueHooks<'_, '_>,
    ) -> Result<(QueuedMessageRecord, Vec<QueuedMessageRecord>), DbError> {
        let sid = session_id.to_string();
        reject_reserved_client_message_id(input)?;
        let client_message_id = extract_client_message_id(input)?;
        if let Some(raw_quotes) = input
            .get("quoteRefs")
            .or_else(|| input.get("input").and_then(|v| v.get("quoteRefs")))
            .filter(|v| !v.is_null())
        {
            crate::conversation_recall::parse_and_validate_quote_refs(raw_quotes)?;
        }
        crate::approved_recall::parse_exclude_memory_ids(
            input
                .get("excludeMemoryIds")
                .or_else(|| input.get("input").and_then(|v| v.get("excludeMemoryIds"))),
        )?;
        let input_json = serde_json::to_string(input)?;
        let sender_owned = sender.map(ToString::to_string);
        let sender_dev_id = sender_device
            .map(|dev| dev.device_id.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let sender_dev_name = sender_device
            .and_then(|dev| dev.device_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let tracked_ids: std::collections::BTreeSet<String> = new_artifact_ids
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        let qid = new_uuid();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = ensure_session_mutable(tx, &sid)?;
                crate::held_queue::ensure_sender_device_active_on_tx(
                    tx,
                    sender_dev_id.as_deref(),
                )?;
                if session.archived_at.is_some() || session.status == "archived" {
                    return Err(DbError::Conflict {
                        code: "session_archived",
                        message: format!("Session {sid} is archived"),
                    });
                }
                if let Some(cmid) = client_message_id.as_deref() {
                    let existing_id: Option<String> = tx
                        .query_row(
                            "SELECT id FROM queued_messages \
                             WHERE session_id = ?1 \
                               AND (json_extract(input, '$.clientMessageId') = ?2 \
                                    OR json_extract(input, '$.client_message_id') = ?2) \
                             ORDER BY created_at ASC, rowid ASC LIMIT 1",
                            params![sid, cmid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(dup_id) = existing_id {
                        let all = load_queued_messages_on_conn(tx, &sid)?;
                        if let Some(existing) = all.iter().find(|m| m.id == dup_id).cloned() {
                            return Ok((existing, all));
                        }
                    }
                    crate::human_checks::ensure_list_request_waiting_for_send_on_conn(
                        tx, &sid, cmid,
                    )?;
                }
                tx.execute(
                    "INSERT INTO queued_messages (id, session_id, input, sender, created_at, sender_device_id, sender_device_name) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![qid, sid, input_json, sender_owned, now, sender_dev_id, sender_dev_name],
                )?;
                if !tracked_ids.is_empty() {
                    store_queued_msg_artifact_ids_on_tx(tx, &sid, &qid, &tracked_ids)?;
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.queue.added",
                    &json!({ "sessionId": sid, "messageId": qid }),
                )?;
                let all = load_queued_messages_on_conn(tx, &sid)?;
                let created =
                    all.iter()
                        .find(|m| m.id == qid)
                        .cloned()
                        .ok_or(DbError::NotFound {
                            code: "queue_item_not_found",
                            message: "Queued item not found".to_string(),
                        })?;
                if let Some(on_tx) = hooks.on_tx {
                    on_tx(tx)?;
                }
                if let Some(publish) = hooks.publish {
                    publish()?;
                }
                Ok((created, all))
            })
        })
    }

    pub fn ensure_session_not_archived(&self, session_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| ensure_session_not_archived_on_conn(conn, session_id))
    }

    pub fn update_queued_message_with_publish(
        &self,
        session_id: &str,
        message_id: &str,
        input: &Value,
        new_artifact_ids: &[String],
        is_owner: bool,
        publish: Option<&mut dyn FnMut() -> std::io::Result<()>>,
    ) -> Result<Vec<QueuedMessageRecord>, DbError> {
        self.update_queued_message_with_publish_on_tx(
            session_id,
            message_id,
            input,
            new_artifact_ids,
            is_owner,
            SessionQueueHooks {
                on_tx: None,
                publish,
            },
        )
    }

    pub fn update_queued_message_with_publish_on_tx(
        &self,
        session_id: &str,
        message_id: &str,
        input: &Value,
        new_artifact_ids: &[String],
        is_owner: bool,
        hooks: SessionQueueHooks<'_, '_>,
    ) -> Result<Vec<QueuedMessageRecord>, DbError> {
        reject_reserved_client_message_id(input)?;
        let _ = extract_client_message_id(input)?;
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        let patch_input = input.clone();
        let added_ids: Vec<String> = new_artifact_ids
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                crate::held_queue::ensure_queued_message_editable_on_tx(tx, &sid, &mid, is_owner)?;
                mid_turn::ensure_editable(tx, &sid, &mid)?;
                ensure_session_not_archived_on_conn(tx, &sid)?;
                let existing_raw: Option<String> = tx
                    .query_row(
                        "SELECT input FROM queued_messages WHERE id = ?1 AND session_id = ?2 LIMIT 1",
                        params![mid, sid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(existing_raw) = existing_raw else {
                    return Err(DbError::NotFound {
                        code: "queue_item_not_found",
                        message: format!("Queued message {mid} not found"),
                    });
                };
                let mut merged = patch_input.clone();
                if let Ok(existing) = serde_json::from_str::<Value>(&existing_raw) {
                    retain_queued_files(&mut merged, &existing);
                }
                let input_json = serde_json::to_string(&merged)?;
                tx.execute(
                    "UPDATE queued_messages SET input = ?3 WHERE id = ?1 AND session_id = ?2",
                    params![mid, sid, input_json],
                )?;
                let mut ids = std::collections::BTreeSet::new();
                let existing_ids = load_queued_msg_artifact_ids_on_conn(tx, &sid, &mid)?;
                if !existing_ids.is_empty() {
                    let present = collect_input_artifact_ids(&merged);
                    for id in existing_ids {
                        if present.contains(&id) {
                            ids.insert(id);
                        }
                    }
                }
                for id in added_ids {
                    ids.insert(id);
                }
                store_queued_msg_artifact_ids_on_tx(tx, &sid, &mid, &ids)?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.queue.updated",
                    &json!({ "sessionId": sid, "messageId": mid }),
                )?;
                let updated = load_queued_messages_on_conn(tx, &sid)?;
                if let Some(on_tx) = hooks.on_tx {
                    on_tx(tx)?;
                }
                if let Some(publish) = hooks.publish {
                    publish()?;
                }
                Ok(updated)
            })
        })
    }

    pub fn is_session_or_project_archived(&self, session_id: &str) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        self.with_conn(|conn| {
            let session = get_session_on_conn(conn, &sid)?;
            crate::session_todos::is_session_or_project_archived_on_conn(conn, &session)
        })
    }

    pub fn peek_next_queued_message_for_drain(
        &self,
        session_id: &str,
    ) -> Result<PeekQueuedMessageOutcome, DbError> {
        let sid = session_id.to_string();
        self.with_conn(|conn| load_drainable_queued_message_row_on_conn(conn, &sid))
    }

    pub fn promote_queued_message_to_turn_for_drain(
        &self,
        params: PromoteQueuedMessageParams<'_>,
    ) -> Result<PromoteQueuedOutcome, DbError> {
        let sid = params.session_id.to_string();
        let expected = params.snapshot;
        let mid = expected.record.id.clone();
        let prov_prefix = params.queued_prov_key_prefix.to_string();
        let prov_val = params.queued_prov_value.to_string();
        let mark_owner_origin = params.mark_owner_origin;
        let effort_patch = params.effort_patch.clone();
        let service_tier_patch = params.service_tier_patch.clone();
        let now = now_iso();
        let now_ms = crate::write::now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if af_desk_db_core::is_estop_on_conn(tx)? {
                    return Ok(PromoteQueuedOutcome::Blocked);
                }
                let current = match load_drainable_queued_message_row_on_conn(tx, &sid)? {
                    PeekQueuedMessageOutcome::Ready(row) => row,
                    PeekQueuedMessageOutcome::Empty => return Ok(PromoteQueuedOutcome::Empty),
                    PeekQueuedMessageOutcome::Blocked => return Ok(PromoteQueuedOutcome::Blocked),
                };
                if current.record.id != expected.record.id
                    || current.record.created_at != expected.record.created_at
                    || current.raw_input != expected.raw_input
                    || current.record.sender != expected.record.sender
                    || current.sender_device_id != expected.sender_device_id
                    || current.sender_device_name != expected.sender_device_name
                {
                    return Ok(PromoteQueuedOutcome::Stale);
                }
                if let Some(ref device_id) = current.sender_device_id {
                    let revoked: bool = tx
                        .query_row(
                            "SELECT state, revoked_at FROM mobile_device_state WHERE device_id = ?1 LIMIT 1",
                            [device_id],
                            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
                        )
                        .optional()?
                        .is_some_and(|(st, revoked_at)| st != "active" || revoked_at.is_some());
                    if revoked || !params.connected_standard_device_ids.contains(device_id) {
                        let _ = crate::held_queue::hold_turns_and_messages_on_tx(
                            tx,
                            Vec::new(),
                            vec![(sid.clone(), mid.clone())],
                            &now,
                        )?;
                        return Ok(PromoteQueuedOutcome::Held);
                    }
                }
                let Some((prompt, attachments)) =
                    prompt_and_attachments_from_input(&current.record.input)
                else {
                    tx.execute(
                        "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                        params![mid, sid],
                    )?;
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                        params![
                            queued_msg_artifacts_flag_key(&sid, &mid),
                            format!("turn_sender:{sid}:{mid}")
                        ],
                    )?;
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.queue.deleted",
                        &json!({ "sessionId": sid, "messageId": mid, "reason": "empty_message" }),
                    )?;
                    return Ok(PromoteQueuedOutcome::SkippedAdvance);
                };
                let client_message_id = match extract_client_message_id(&current.record.input) {
                    Ok(cmid) => cmid,
                    Err(_) => {
                        tx.execute(
                            "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                            params![mid, sid],
                        )?;
                        tx.execute(
                            "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                            params![
                                queued_msg_artifacts_flag_key(&sid, &mid),
                                format!("turn_sender:{sid}:{mid}")
                            ],
                        )?;
                        append_event_on_conn(
                            tx,
                            Some(&sid),
                            "session.queue.deleted",
                            &json!({
                                "sessionId": sid,
                                "messageId": mid,
                                "reason": "invalid_client_message_id"
                            }),
                        )?;
                        return Ok(PromoteQueuedOutcome::SkippedAdvance);
                    }
                };
                let mut idempotency_payload = current.record.input.clone();
                if let Value::Object(ref mut map) = idempotency_payload {
                    for key in [
                        "quoteRefs",
                        "excludeMemoryIds",
                        crate::material_refs::MATERIAL_REF_KEY,
                    ] {
                        if !map.contains_key(key)
                            && let Some(nested) = map
                                .get("input")
                                .and_then(|v| v.get(key))
                                .cloned()
                        {
                            map.insert(key.to_string(), nested);
                        }
                    }
                }
                let validated_quote_refs = match idempotency_payload
                    .get("quoteRefs")
                    .filter(|v| !v.is_null())
                {
                    Some(raw_quotes) => {
                        match crate::conversation_recall::parse_and_validate_quote_refs(raw_quotes)
                        {
                            Ok(parsed) => {
                                crate::conversation_recall::canonicalize_quote_refs(parsed)
                            }
                            Err(_) => {
                                tx.execute(
                                    "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                                    params![mid, sid],
                                )?;
                                tx.execute(
                                    "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                                    params![
                                        queued_msg_artifacts_flag_key(&sid, &mid),
                                        format!("turn_sender:{sid}:{mid}")
                                    ],
                                )?;
                                append_event_on_conn(
                                    tx,
                                    Some(&sid),
                                    "session.queue.deleted",
                                    &json!({
                                        "sessionId": sid,
                                        "messageId": mid,
                                        "reason": "invalid_quote_or_recall_metadata"
                                    }),
                                )?;
                                return Ok(PromoteQueuedOutcome::SkippedAdvance);
                            }
                        }
                    }
                    None => Vec::new(),
                };
                let validated_exclude_memory_ids =
                    match crate::approved_recall::parse_exclude_memory_ids(
                        idempotency_payload.get("excludeMemoryIds"),
                    ) {
                        Ok(ids) => ids,
                        Err(_) => {
                            tx.execute(
                                "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                                params![mid, sid],
                            )?;
                            tx.execute(
                                "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                                params![
                                    queued_msg_artifacts_flag_key(&sid, &mid),
                                    format!("turn_sender:{sid}:{mid}")
                                ],
                            )?;
                            append_event_on_conn(
                                tx,
                                Some(&sid),
                                "session.queue.deleted",
                                &json!({
                                    "sessionId": sid,
                                    "messageId": mid,
                                    "reason": "invalid_quote_or_recall_metadata"
                                }),
                            )?;
                            return Ok(PromoteQueuedOutcome::SkippedAdvance);
                        }
                    };
                if let Some(cmid) = client_message_id.as_deref()
                    && let Some(existing) = find_turn_by_client_message_id_on_conn(tx, &sid, cmid)?
                {
                    let reason = if crate::conversation_recall::check_client_message_idempotency(
                        &existing.data_raw,
                        &prompt,
                        &idempotency_payload,
                    )
                    .is_ok()
                    {
                        "duplicate_client_message_id"
                    } else {
                        "idempotency_key_conflict"
                    };
                    tx.execute(
                        "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                        params![mid, sid],
                    )?;
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                        params![
                            queued_msg_artifacts_flag_key(&sid, &mid),
                            format!("turn_sender:{sid}:{mid}")
                        ],
                    )?;
                    append_event_on_conn(
                        tx,
                        Some(&sid),
                        "session.queue.deleted",
                        &json!({
                            "sessionId": sid,
                            "messageId": mid,
                            "reason": reason
                        }),
                    )?;
                    return Ok(PromoteQueuedOutcome::SkippedAdvance);
                }
                let session = get_session_on_conn(tx, &sid)?;
                let thread_id = session.root_thread_id.unwrap_or_else(|| sid.clone());
                let turn_id = new_uuid();
                let item_id = new_uuid();
                let tracked_ids = load_queued_msg_artifact_ids_on_conn(tx, &sid, &mid)?;
                tx.execute(
                    "DELETE FROM queued_messages WHERE id = ?1 AND session_id = ?2",
                    params![mid, sid],
                )?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key IN (?1, ?2)",
                    params![
                        queued_msg_artifacts_flag_key(&sid, &mid),
                        format!("turn_sender:{sid}:{mid}")
                    ],
                )?;
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind, sender_device_id, sender_device_name) \
                     VALUES (?1, ?2, ?3, 'queued', ?4, 'messages', ?5, ?6)",
                    params![
                        sid,
                        turn_id,
                        thread_id,
                        current.record.created_at,
                        current.sender_device_id,
                        current.sender_device_name
                    ],
                )?;
                let next_pos: i64 = tx.query_row(NEXT_ITEM_POSITION_SQL, [&sid], |r| r.get(0))?;
                let mut item_json = json!({
                    "id": item_id,
                    "kind": "user_message",
                    "status": "completed",
                    "input": {
                        "text": prompt,
                        "attachments": attachments
                    }
                });
                if mark_owner_origin {
                    item_json["input"]["origin"] = Value::String("owner".to_string());
                }
                if let Some(cmid) = client_message_id.as_deref() {
                    item_json["clientMessageId"] = Value::String(cmid.to_string());
                }
                if effort_patch != TurnEffortPatch::Unchanged {
                    item_json["turnEffortPatch"] = serde_json::to_value(&effort_patch)?;
                }
                if service_tier_patch != TurnServiceTierPatch::Unchanged {
                    item_json["turnServiceTierPatch"] =
                        serde_json::to_value(&service_tier_patch)?;
                }
                if !validated_quote_refs.is_empty() {
                    let applied_quotes: Vec<crate::conversation_recall::AppliedQuoteRecord> =
                        validated_quote_refs
                            .iter()
                            .map(|r| crate::conversation_recall::AppliedQuoteRecord {
                                session_id: r.session_id.clone(),
                                item_id: r.item_id.clone(),
                                content_revision: r.content_revision,
                                promoted_to_memory: false,
                            })
                            .collect();
                    item_json["quoteRefs"] = serde_json::to_value(&validated_quote_refs)?;
                    item_json["appliedQuotes"] = serde_json::to_value(&applied_quotes)?;
                }
                if !validated_exclude_memory_ids.is_empty() {
                    item_json["excludeMemoryIds"] =
                        serde_json::to_value(&validated_exclude_memory_ids)?;
                }
                if let Some(material) = idempotency_payload
                    .get(crate::material_refs::MATERIAL_REF_KEY)
                    .filter(|v| !v.is_null())
                {
                    item_json[crate::material_refs::MATERIAL_REF_KEY] = material.clone();
                    let bound_val = material
                        .get("sha256")
                        .and_then(Value::as_str)
                        .unwrap_or("material_ref");
                    crate::write::set_policy_flag_on_tx(
                        tx,
                        &home_bound_turn_flag_key(&sid, &turn_id),
                        bound_val,
                        now_ms,
                    )?;
                }
                let data_json = serde_json::to_string(&item_json)?;
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'user_message', 'completed', ?6, ?7, ?7)",
                    params![sid, item_id, thread_id, turn_id, next_pos, data_json, now],
                )?;
                upsert_item_search_on_conn(tx, &sid, &item_id, "user_message", &item_json)?;
                if !mark_owner_origin {
                    record_delivered_input(tx, &sid, &thread_id, &turn_id, &item_json)?;
                } else {
                    crate::pm_wake::clear_pm_pending_wake_keys_on_conn(tx, &sid)?;
                    let updated = get_session_on_conn(tx, &sid)?;
                    if updated.role.eq_ignore_ascii_case("pm") {
                        let mut updated_val = serialize_session_record_value(&updated)?;
                        crate::pm_wake::enrich_session_value_pm_pending_wake_on_conn(
                            tx,
                            &updated,
                            &mut updated_val,
                        )?;
                        append_event_on_conn(
                            tx,
                            Some(&sid),
                            "session.updated",
                            &json!({ "session": updated_val }),
                        )?;
                    }
                }
                rebind_queued_msg_artifacts_to_item_on_tx(
                    tx,
                    &sid,
                    tracked_ids,
                    &thread_id,
                    &item_id,
                )?;
                crate::write::set_policy_flag_on_tx(
                    tx,
                    &format!("{prov_prefix}{turn_id}"),
                    &prov_val,
                    now_ms,
                )?;
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.queue.sent_now",
                    &json!({ "sessionId": sid, "messageId": mid, "turnId": turn_id }),
                )?;
                Ok(PromoteQueuedOutcome::Promoted((
                    thread_id,
                    turn_id,
                    prompt,
                    attachments,
                )))
            })
        })
    }

    pub fn peek_queued_message(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> Result<QueuedMessageRecord, DbError> {
        if queued_owner_turn_id(message_id).is_some() {
            return Err(DbError::Conflict {
                code: "unsupported",
                message: "A scheduled turn cannot be sent as a second message".to_string(),
            });
        }
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        self.with_conn(|conn| {
            let existing = load_queued_messages_on_conn(conn, &sid)?
                .into_iter()
                .find(|m| m.id == mid);
            existing.ok_or_else(|| DbError::NotFound {
                code: "queue_item_not_found",
                message: format!("Queued message {mid} not found"),
            })
        })
    }

    pub fn set_session_resume_token_if_identity_matches(
        &self,
        session_id: &str,
        resume_token: &str,
        expected_provider: &str,
        expected_account_id: Option<&str>,
    ) -> Result<(), DbError> {
        self.set_session_resume_token_inner(
            session_id,
            resume_token,
            expected_provider,
            expected_account_id,
            None,
        )
    }

    pub fn set_session_resume_token_if_identity_matches_with_focus_delivery(
        &self,
        session_id: &str,
        resume_token: &str,
        expected_provider: &str,
        expected_account_id: Option<&str>,
        compact_focus_delivery: CompactFocusDelivery,
    ) -> Result<(), DbError> {
        self.set_session_resume_token_inner(
            session_id,
            resume_token,
            expected_provider,
            expected_account_id,
            Some(compact_focus_delivery),
        )
    }

    fn set_session_resume_token_inner(
        &self,
        session_id: &str,
        resume_token: &str,
        expected_provider: &str,
        expected_account_id: Option<&str>,
        compact_focus_delivery: Option<CompactFocusDelivery>,
    ) -> Result<(), DbError> {
        let trimmed = resume_token.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        self.with_write_tx(|tx| {
            let current = get_session_on_conn(tx, session_id)?;
            if current.provider != expected_provider
                || current.account_id.as_deref() != expected_account_id
            {
                return Ok(());
            }
            Self::set_session_resume_token_on_tx(
                tx,
                &current,
                trimmed,
                compact_focus_delivery,
                None,
                None,
            )
        })
    }

    fn set_session_resume_token_on_tx(
        tx: &Connection,
        current: &SessionRecord,
        tok: &str,
        compact_focus_delivery: Option<CompactFocusDelivery>,
        pm_delegation_isolated: Option<bool>,
        update: Option<&ResumeUpdate>,
    ) -> Result<(), DbError> {
        let sid = &current.id;
        let tok = tok.trim();
        if tok.is_empty() {
            return Ok(());
        }
        let compact_blocked = match compact_focus_delivery {
            Some(delivery) => is_manual_compact_resume_blocked_on_conn(tx, sid, delivery)?,
            None => false,
        };
        if !compact_blocked
            && (current.resume_token.as_deref().is_none_or(|old| old == tok)
                || !crate::restart_continue::is_open_automatic_turn_on_conn(tx, sid)?)
        {
            let now = now_iso();
            tx.execute(
                "UPDATE sessions SET resume_token = ?2, updated_at = ?3 WHERE id = ?1",
                params![sid, tok, now],
            )?;
            if let Some(update) = update {
                apply_resume_update_on_tx(tx, sid, update)?;
            }
            if let Some(isolated) = pm_delegation_isolated {
                let iso_key = pm_delegation_isolation_flag_key(sid);
                if isolated {
                    let digest = pm_delegation_isolation_token_digest(tok);
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![iso_key, digest, now],
                    )?;
                } else {
                    tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&iso_key])?;
                }
            }
            if matches!(
                compact_focus_delivery,
                Some(CompactFocusDelivery::Delivered(_))
            ) {
                clear_session_manual_compact_handoff_pending_on_tx(tx, sid)?;
            }
        }
        Ok(())
    }

    pub fn delete_or_send_queued_message_checked(
        &self,
        session_id: &str,
        message_id: &str,
        send_now: bool,
        is_owner: bool,
    ) -> Result<(Option<QueuedMessageRecord>, Vec<QueuedMessageRecord>), DbError> {
        if queued_owner_turn_id(message_id).is_some() {
            return Err(DbError::Conflict {
                code: "unsupported",
                message: "A scheduled turn cannot be sent as a second message".to_string(),
            });
        }
        let sid = session_id.to_string();
        let mid = message_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                delete_or_send_queued_message_on_tx(tx, &sid, &mid, send_now, is_owner)
            })
        })
    }

    pub fn mutate_inbox_items(
        &self,
        ids: &[String],
        status: &str,
        resolution: Option<&Value>,
    ) -> Result<usize, DbError> {
        self.mutate_inbox_items_in_projects(ids, status, resolution, None)
    }

    pub fn mutate_inbox_items_in_projects(
        &self,
        ids: &[String],
        status: &str,
        resolution: Option<&Value>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        self.update_inbox_items(ids, None, status, resolution, allowed_project_ids)
    }

    pub fn dismiss_open_inbox_items(
        &self,
        ids: &[String],
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        self.update_inbox_items(ids, Some("open"), "dismissed", None, allowed_project_ids)
    }

    pub fn reopen_dismissed_inbox_items(
        &self,
        ids: &[String],
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        self.update_inbox_items(ids, Some("dismissed"), "open", None, allowed_project_ids)
    }

    fn update_inbox_items(
        &self,
        ids: &[String],
        current: Option<&str>,
        status: &str,
        resolution: Option<&Value>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<usize, DbError> {
        crate::pm_swarm::work::refuse_direct_inbox_change(ids.iter().map(String::as_str))?;
        let owned_ids = ids.to_vec();
        let target_status = status.to_string();
        let current_status = current.map(str::to_string);
        let res_str = json_text(resolution);
        let now = now_iso();
        let resolved_at = if matches!(target_status.as_str(), "resolved" | "dismissed") {
            Some(now.clone())
        } else {
            None
        };
        let allowed = crate::read::allowed_projects_param(allowed_project_ids);
        let guard_sql = format!(
            "SELECT 1 FROM inbox_items \
             WHERE id = ?1 AND status = 'open' \
               AND kind = 'question' \
               AND session_id IS NOT NULL AND request_id IS NOT NULL AND item_id IS NOT NULL \
               AND EXISTS ( \
                   SELECT 1 FROM items \
                   INNER JOIN turns ON turns.session_id = items.session_id AND turns.id = items.turn_id \
                   WHERE items.session_id = inbox_items.session_id \
                     AND items.id = inbox_items.item_id \
                     AND items.kind = 'user_question' \
                     AND items.status = 'in_progress' \
                     AND turns.status IN ('running', 'starting') \
               ) \
               AND {} LIMIT 1",
            crate::read::inbox_in_allowed_projects(2)
        );
        let resolve_sql = format!(
            "SELECT kind, status, session_id, item_id, request_id, title FROM inbox_items \
             WHERE id = ?1 AND (?3 IS NULL OR status = ?3) AND {}",
            crate::read::inbox_in_allowed_projects(2)
        );
        let update_sql = format!(
            "UPDATE inbox_items SET status = ?2, resolution = COALESCE(?3, resolution), \
             resolved_at = ?4, updated_at = ?5 WHERE id = ?1 AND (?6 IS NULL OR status = ?6) AND {}",
            crate::read::inbox_in_allowed_projects(7)
        );
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if matches!(target_status.as_str(), "resolved" | "dismissed") {
                    for item_id in &owned_ids {
                        let is_open_session_request: Option<i64> = tx
                            .query_row(&guard_sql, params![item_id, allowed], |r| r.get(0))
                            .optional()?;
                        if is_open_session_request.is_some() {
                            return Err(DbError::Conflict {
                                code: "session_request_needs_response",
                                message: "Open session requests close only via POST /api/sessions/:id/respond"
                                    .to_string(),
                            });
                        }
                        if target_status == "resolved" {
                            let mut stmt = tx.prepare_cached(&resolve_sql)?;
                            let mut rows = stmt.query(params![item_id, allowed, current_status])?;
                            if let Some(row) = rows.next()? {
                                if row.get::<_, String>(0)? == "approval" {
                                    af_desk_db_core::validation::validate_inbox_approval(
                                        tx,
                                        row.get::<_, Option<String>>(2)?.as_deref(),
                                        row.get::<_, Option<String>>(3)?.as_deref(),
                                        row.get::<_, Option<String>>(4)?.as_deref(),
                                        &row.get::<_, String>(5)?,
                                    )?;
                                }
                                if row.get::<_, String>(1)? == "dismissed" {
                                    return Err(DbError::Conflict {
                                        code: "request_already_settled",
                                        message: "Dismissed inbox items must be restored before resolution".to_string(),
                                    });
                                }
                            }
                        }
                    }
                }
                let mut count = 0usize;
                for item_id in &owned_ids {
                    let changed = tx.execute(
                        &update_sql,
                        params![
                            item_id,
                            target_status,
                            res_str,
                            resolved_at,
                            now,
                            current_status,
                            allowed
                        ],
                    )?;
                    if changed > 0 {
                        count += changed;
                        let item = get_inbox_item_on_conn(tx, item_id).ok();
                        append_event_on_conn(
                            tx,
                            None,
                            "inbox.updated",
                            &json!({ "id": item_id, "status": target_status, "item": item }),
                        )?;
                    }
                }
                Ok(count)
            })
        })
    }

    pub fn retry_inbox_item(
        &self,
        id: &str,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<InboxItemRecord, DbError> {
        crate::pm_swarm::work::refuse_direct_inbox_change([id])?;
        let iid = id.to_string();
        let now = now_iso();
        let allowed = crate::read::allowed_projects_param(allowed_project_ids);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    &format!(
                        "UPDATE inbox_items SET status = 'open', attempts = attempts + 1, \
                         resolved_at = NULL, updated_at = ?2 WHERE id = ?1 AND {}",
                        crate::read::inbox_in_allowed_projects(3)
                    ),
                    params![iid, now, allowed],
                )?;
                if changed == 0 {
                    return Err(DbError::NotFound {
                        code: "inbox_item_not_found",
                        message: format!("Inbox item {iid} not found"),
                    });
                }
                let item = get_inbox_item_on_conn(tx, &iid).ok();
                append_event_on_conn(
                    tx,
                    None,
                    "inbox.retried",
                    &json!({ "id": iid, "item": item }),
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "inbox.updated",
                    &json!({ "id": iid, "status": "open", "item": item }),
                )?;
                Ok(())
            })
        })?;
        self.get_inbox_item(id)
    }

    pub fn active_role_session_id(
        &self,
        role: &str,
        project_id: Option<&str>,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| Ok(active_role_session_id_on_conn(conn, role, project_id)?))
    }

    pub fn ensure_role_session(
        &self,
        role: &str,
        project_id: Option<&str>,
        force_new: bool,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64), DbError> {
        let (session, seq, _) =
            self.ensure_role_session_with_archived(role, project_id, force_new, body, initiator)?;
        Ok((session, seq))
    }

    pub fn ensure_role_session_with_archived(
        &self,
        role: &str,
        project_id: Option<&str>,
        force_new: bool,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64, Vec<String>), DbError> {
        self.start_role_session(role, project_id, force_new, None, body, initiator)
    }

    pub(crate) fn start_role_session(
        &self,
        role: &str,
        project_id: Option<&str>,
        force_new: bool,
        held: Option<&[String]>,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64, Vec<String>), DbError> {
        let mut payload = body.clone();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("role".to_string(), Value::String(role.to_string()));
            if let Some(pid) = project_id {
                obj.insert("projectId".to_string(), Value::String(pid.to_string()));
            }
            obj.entry("purpose".to_string())
                .or_insert_with(|| Value::String(format!("{role} session")));
        }
        let role_owned = role.to_string();
        let pid_owned = project_id.map(ToString::to_string);
        let now = now_iso();
        let data_dir = self.data_dir().map(Path::to_path_buf);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !force_new {
                    repair_empty_waiting_sessions_on_conn(tx)?;
                    repair_duplicate_empty_role_sessions_on_conn(tx)?;
                    if let Some(id) =
                        active_role_session_id_on_conn(tx, &role_owned, pid_owned.as_deref())?
                    {
                        let existing = get_session_on_conn(tx, &id)?;
                        return Ok((existing, 0, Vec::new()));
                    }
                    let (created, seq) = create_session_on_conn_with_data_dir(
                        tx,
                        &payload,
                        data_dir.as_deref(),
                        initiator,
                    )?;
                    return Ok((created, seq, Vec::new()));
                }
                let stale_ids =
                    open_role_session_ids_newest_first(tx, &role_owned, pid_owned.as_deref())?;
                if held.is_some_and(|held| stale_ids.iter().any(|sid| !held.contains(sid))) {
                    return Err(crate::archived_turns::role_sessions_changed(&role_owned));
                }
                crate::held_queue::ensure_role_sessions_archivable_no_held_on_tx(
                    tx,
                    &role_owned,
                    pid_owned.as_deref(),
                )?;
                for sid in &stale_ids {
                    tx.execute(
                        "UPDATE sessions SET archived_at = ?2, ended_at = COALESCE(ended_at, ?2), \
                         status = 'archived', pinned_at = NULL, updated_at = ?2 WHERE id = ?1",
                        params![sid, now],
                    )?;
                    crate::archived_turns::end_running_turns_on_conn(tx, sid, &now, crate::read::get_inbox_item_on_conn)?;
                    crate::pm_wake::retire_session_wakes_on_tx(tx, sid)?;
                    crate::held_queue::park_queued_for_archive_on_tx(tx, sid, &now)?;
                    close_limit_resume_on_conn(tx, sid, LimitResumeReason::Stopped)?;
                    let board_json = if af_desk_db_sessions::pm_swarm::work::has_unfinished_checks_for_parent_on_conn(tx, sid)? {
                        data_dir
                            .as_deref()
                            .and_then(|dir| crate::ProjectionReader::for_data_dir(dir).work_board_snapshot_json())
                    } else {
                        None
                    };
                    af_desk_db_sessions::pm_swarm::work::mark_archived_parent_failures_seen_on_conn(
                        tx,
                        sid,
                        board_json.as_ref(),
                    )?;
                    let updated = get_session_on_conn(tx, sid)?;
                    let updated_val = serialize_session_record_value(&updated)?;
                    append_event_on_conn(
                        tx,
                        Some(sid),
                        "session.updated",
                        &json!({ "session": updated_val, "archived": true }),
                    )?;
                    append_session_archived_on_conn(tx, &updated)?;
                }
                let (created, seq) = create_session_on_conn_with_data_dir(
                    tx,
                    &payload,
                    data_dir.as_deref(),
                    initiator,
                )?;
                Ok((created, seq, stale_ids))
            })
        })
    }

    pub fn list_notices(
        &self,
        project_id: Option<&str>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<Value>, DbError> {
        let allowed = crate::read::allowed_projects_param(allowed_project_ids);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT id, type, target, project_id, session_id, notice, created_at, delivered_at, not_before \
                 FROM notices WHERE (?1 IS NULL OR project_id = ?1) AND {} \
                 ORDER BY created_at DESC LIMIT 200",
                crate::read::row_or_session_in_allowed_projects("notices", 2)
            ))?;
            let rows = stmt
                .query_map(params![project_id, allowed], |r| {
                    let notice_raw: String = r.get(5)?;
                    let notice_json: Value =
                        serde_json::from_str(&notice_raw).unwrap_or(Value::String(notice_raw));
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "type": r.get::<_, String>(1)?,
                        "target": r.get::<_, String>(2)?,
                        "projectId": r.get::<_, Option<String>>(3)?,
                        "sessionId": r.get::<_, Option<String>>(4)?,
                        "notice": notice_json,
                        "createdAt": r.get::<_, String>(6)?,
                        "deliveredAt": r.get::<_, Option<String>>(7)?,
                        "notBefore": r.get::<_, Option<String>>(8)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn create_qa_evidence(&self, body: &Value, submitted_by: &str) -> Result<Value, DbError> {
        let evidence_id = body
            .get("evidenceId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("qa-{}", new_uuid()));
        let project_id = body
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_string();
        let run_id = body
            .get("runId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let layer = body
            .get("layer")
            .and_then(Value::as_str)
            .unwrap_or("release_build")
            .to_string();
        let host_cli = body
            .get("hostCli")
            .and_then(Value::as_str)
            .unwrap_or("af-desk-server")
            .to_string();
        let ext_handoff = body
            .get("externalManualHandoff")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let submitted_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let verdict_status = body
            .get("verdict")
            .and_then(|v| v.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("recorded")
            .to_string();
        let mut record = body.clone();
        if let Some(obj) = record.as_object_mut() {
            obj.insert("evidenceId".to_string(), Value::String(evidence_id.clone()));
            obj.insert("projectId".to_string(), Value::String(project_id.clone()));
            obj.insert("layer".to_string(), Value::String(layer.clone()));
            obj.insert(
                "submittedBy".to_string(),
                Value::String(submitted_by.to_string()),
            );
            obj.insert(
                "submittedAt".to_string(),
                Value::String(submitted_at.clone()),
            );
            obj.entry("artifacts".to_string())
                .or_insert_with(|| json!([]));
        }
        let record_json = serde_json::to_string(&record)?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(created_seq), 0) + 1 FROM qa_evidence_records",
                    [],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO qa_evidence_records \
                     (evidence_id, project_id, run_id, layer, host_cli, external_manual_handoff, \
                      submitted_by, submitted_at, verdict_status, record_json, created_seq) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        evidence_id,
                        project_id,
                        run_id,
                        layer,
                        host_cli,
                        i64::from(ext_handoff),
                        submitted_by,
                        submitted_at,
                        verdict_status,
                        record_json,
                        next_seq
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "qa.evidence.submitted",
                    &json!({ "evidenceId": evidence_id, "projectId": project_id, "layer": layer }),
                )?;
                Ok(record)
            })
        })
    }

    pub fn list_non_af_sessions_with_open_turns(&self) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT s.id FROM sessions s JOIN turns t ON t.session_id = s.id \
                 WHERE s.archived_at IS NULL \
                 AND t.status IN ('running', 'starting', 'queued') ORDER BY s.id ASC",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut ids = Vec::new();
            for row in rows {
                let id = row?;
                if let Ok(sess) = get_session_on_conn(conn, &id)
                    && !sess.is_af_bound()
                {
                    ids.push(id);
                }
            }
            Ok(ids)
        })
    }

    pub fn cancel_active_automation_runs_for_estop(&self) -> Result<usize, DbError> {
        let now = now_iso();
        let err_json = serde_json::to_string(&json!({
            "code": "estop_active",
            "message": "Nara emergency stop is active"
        }))?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(
                    "SELECT r.id, r.session_id FROM automation_runs r \
                     WHERE r.status IN ('queued', 'running')",
                )?;
                let rows: Vec<(String, Option<String>)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut count = 0usize;
                for (run_id, session_id) in rows {
                    if let Some(ref sid) = session_id
                        && let Ok(sess) = get_session_on_conn(tx, sid)
                        && sess.is_af_bound()
                    {
                        continue;
                    }
                    let changed = tx.execute(
                        "UPDATE automation_runs \
                         SET status = 'cancelled', error = ?2, finished_at = COALESCE(finished_at, ?3) \
                         WHERE id = ?1 AND status IN ('queued', 'running')",
                        params![run_id, err_json, now],
                    )?;
                    if changed > 0 {
                        count += 1;
                        let _ = append_event_on_conn(
                            tx,
                            session_id.as_deref(),
                            "automation.run.updated",
                            &json!({
                                "runId": run_id,
                                "status": "cancelled",
                                "reason": "estop_active"
                            }),
                        )?;
                    }
                }
                Ok(count)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rusqlite::params;
    use serde_json::json;

    use crate::write_sessions::TurnOrigin;
    use crate::{DbError, DeskDb};

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn home_bound_turn_prune_fails_closed_and_rolls_back_on_lookup_error() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE desk_flags (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
             INSERT INTO desk_flags (key, value, updated_at) VALUES
               ('home_bound_turn:malformed_no_colon', 'h0', 1),
               ('home_bound_turn:pm:alpha:turn-1', 'h1', 1);",
        )
        .unwrap();

        let err = crate::write::prune_orphaned_home_bound_turns_on_conn(&conn).unwrap_err();
        assert!(matches!(err, crate::DbError::Sqlite(_)));

        let remaining: i64 = conn
            .query_row("SELECT COUNT(1) FROM desk_flags", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining, 2);
    }

    #[cfg(unix)]
    #[test]
    fn worktree_rejects_external_symlink_rebases_alias_and_matches_canonical_prefix() {
        let base = std::env::temp_dir().join(format!("af-db-f5a-sym-{}", super::new_uuid()));
        let wt = base.join("wt");
        let wt_sub = wt.join("packages/sub");
        let proj_dir = base.join("proj");
        std::fs::create_dir_all(&wt_sub).unwrap();
        std::fs::create_dir_all(&proj_dir).unwrap();
        let wt_file = wt.join("README.md");
        std::fs::write(&wt_file, "hi").unwrap();

        let ext_link = base.join("ext-link");
        std::os::unix::fs::symlink(&wt_sub, &ext_link).unwrap();
        let ext_parent = base.join("ext-parent");
        std::os::unix::fs::symlink(wt.join("packages"), &ext_parent).unwrap();
        let inner_link = wt.join("inner-link");
        std::os::unix::fs::symlink(&wt_sub, &inner_link).unwrap();
        let alias_wt = base.join("alias_wt");
        std::os::unix::fs::symlink(&wt, &alias_wt).unwrap();

        let wt_s = wt.to_string_lossy().to_string();
        let wt_sub_s = wt_sub.to_string_lossy().to_string();
        let proj_s = proj_dir.to_string_lossy().to_string();
        let ext_link_s = ext_link.to_string_lossy().to_string();
        let ext_parent_sub_s = ext_parent.join("sub").to_string_lossy().to_string();
        let inner_link_s = inner_link.to_string_lossy().to_string();
        let alias_wt_s = alias_wt.to_string_lossy().to_string();
        let alias_sub_s = alias_wt.join("packages/sub").to_string_lossy().to_string();
        let canon_wt_sub_s = std::fs::canonicalize(&wt_sub)
            .unwrap()
            .to_string_lossy()
            .to_string();

        assert_eq!(
            super::resolve_session_cwd_from_project(
                Some(&wt_s),
                &format!("{wt_s}/packages/../../outside"),
                Some(&proj_s)
            ),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(
                Some(&wt_s),
                &wt_file.to_string_lossy(),
                Some(&proj_s)
            ),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &ext_link_s, Some(&proj_s)),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &ext_parent_sub_s, Some(&proj_s)),
            wt_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &inner_link_s, Some(&proj_s)),
            wt_s
        );

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({ "name": "f5a-sym-proj", "path": proj_s }))
            .unwrap();
        let (ext_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "role": "worker",
                    "cwd": ext_link_s,
                    "worktreePath": wt_s
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(ext_sess.cwd, wt_s);

        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &alias_sub_s, Some(&proj_s)),
            wt_sub_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &canon_wt_sub_s, Some(&proj_s)),
            wt_sub_s
        );
        assert_eq!(
            super::resolve_session_cwd_from_project(Some(&wt_s), &alias_wt_s, Some(&proj_s)),
            wt_s
        );

        assert!(super::worktree_path_covers_cwd(&wt_s, &alias_sub_s));
        assert!(super::worktree_path_covers_cwd(&wt_s, &canon_wt_sub_s));

        let (legacy_alias_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "role": "worker",
                    "cwd": wt_sub_s,
                    "worktreePath": wt_s
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET cwd = ?1 WHERE id = ?2",
                rusqlite::params![alias_sub_s, legacy_alias_sess.id],
            )?;
            Ok(())
        })
        .unwrap();
        db.mark_session_worktree_removed(&legacy_alias_sess.id)
            .unwrap();
        let (forked_legacy, _) = db
            .fork_session(
                &legacy_alias_sess.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked_legacy.cwd, proj_s);
        assert_eq!(forked_legacy.worktree_path, None);

        let (rebased_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "codex",
                    "role": "worker",
                    "cwd": alias_sub_s,
                    "worktreePath": wt_s
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(rebased_sess.cwd, wt_sub_s);
        assert!(super::worktree_path_covers_cwd(&wt_s, &rebased_sess.cwd));

        std::fs::remove_dir_all(&wt).unwrap();
        assert!(super::worktree_path_covers_cwd(&wt_s, &rebased_sess.cwd));
        db.mark_session_worktree_removed(&rebased_sess.id).unwrap();
        let (forked_rebased, _) = db
            .fork_session(
                &rebased_sess.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(forked_rebased.cwd, proj_s);
        assert_eq!(forked_rebased.worktree_path, None);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn create_session_null_top_level_session_mode_or_lens_strips_poisoned_start_meta_and_nested_meta()
     {
        let base = std::env::temp_dir().join(format!("af-db-think-mask-{}", super::new_uuid()));
        std::fs::create_dir_all(&base).unwrap();
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let (proj, _) = db
            .create_project(&json!({ "name": "p1", "path": base.to_string_lossy() }))
            .unwrap();

        let (pm_masked, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "pm",
                    "provider": "claude",
                    "sessionMode": null,
                    "lens": null,
                    "startMeta": {
                        "sessionMode": "ideation",
                        "session_mode": "doc",
                        "lens": "decision_2x2",
                        "meta": {
                            "sessionMode": "general",
                            "session_mode": "ideation",
                            "lens": "free_brainstorm"
                        }
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(pm_masked.session_mode, None);
        assert_eq!(pm_masked.lens, None);
        let pm_fetched = db.get_session(&pm_masked.id).unwrap();
        assert_eq!(pm_fetched.session_mode, None);
        assert_eq!(pm_fetched.lens, None);

        let (agent_masked, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "sessionMode": null,
                    "lens": null,
                    "startMeta": {
                        "sessionMode": "bogus",
                        "session_mode": "bogus2",
                        "lens": 99
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(agent_masked.session_mode, None);
        assert_eq!(agent_masked.lens, None);

        let (code_nested_masked, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "sessionMode": "code",
                    "lens": null,
                    "startMeta": {
                        "meta": {
                            "sessionMode": "ideation",
                            "lens": "decision_2x2"
                        }
                    }
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(code_nested_masked.session_mode, Some(json!("code")));
        assert_eq!(code_nested_masked.lens, None);
        let code_fetched = db.get_session(&code_nested_masked.id).unwrap();
        assert_eq!(code_fetched.session_mode, Some(json!("code")));
        assert_eq!(code_fetched.lens, None);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn legacy_unknown_role_is_isolated_on_read_and_rejected_before_write_without_mutation() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let seq0 = db.head_seq().unwrap();
        for invalid in [
            json!("unknown"),
            json!(" worker2 "),
            json!("coder"),
            json!("explorer"),
            json!("researcher"),
            json!("readonly"),
            json!("read-only"),
            json!(42),
            json!({}),
        ] {
            let err = db
                .create_session(
                    &json!({ "role": invalid }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    crate::DbError::InvalidInput {
                        code: "invalid_session_role",
                        ..
                    }
                ),
                "unexpected err for {invalid}: {err:?}"
            );
        }
        assert_eq!(db.head_seq().unwrap(), seq0);

        let (agent, _) = db
            .create_session(
                &json!({ "role": "agent", "title": "Web Session" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (worker, worker_seq) = db
            .create_session(
                &json!({ "role": " worker ", "title": "Auto Worker" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        assert_eq!(worker.role, "worker");
        let worker_events = db.list_events_after(worker_seq - 1, 1).unwrap();
        assert_eq!(worker_events[0].payload["session"]["role"], "worker");

        let (legacy, _) = db
            .create_session(
                &json!({ "role": "worker", "title": "Keep Title" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (legacy_alias, _) = db
            .create_session(
                &json!({ "role": "worker", "title": "Keep Alias Title" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET role = 'legacy-custom', title = 'Keep Title', status = 'interrupted' WHERE id = ?1",
                [&legacy.id],
            )?;
            conn.execute(
                "UPDATE sessions SET role = 'explorer', title = 'Keep Alias Title', status = 'interrupted' WHERE id = ?1",
                [&legacy_alias.id],
            )?;
            Ok(())
        })
        .unwrap();
        let head_before = db.head_seq().unwrap();

        for target_id in [&legacy.id, &legacy_alias.id] {
            let rename_err = db
                .update_session(target_id, &json!({ "title": "Mutated Title" }))
                .unwrap_err();
            assert!(matches!(
                rename_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let archive_err = db.set_session_archived(target_id, true).unwrap_err();
            assert!(matches!(
                archive_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let fork_err = db
                .fork_session(
                    target_id,
                    &json!({}),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap_err();
            assert!(matches!(
                fork_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let side_chat_err = db
                .create_side_chat_session(
                    target_id,
                    &json!({}),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap_err();
            assert!(matches!(
                side_chat_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let recovery_err = db.resume_session_recovery(target_id).unwrap_err();
            assert!(matches!(
                recovery_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
            let queue_err = db
                .enqueue_session_message_with_sender(
                    target_id,
                    &json!({ "text": "hello" }),
                    None,
                    &[],
                    None,
                    None,
                )
                .unwrap_err();
            assert!(matches!(
                queue_err,
                crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ));
        }
        let patch_unknown_role_err = db
            .update_session(
                &agent.id,
                &json!({ "role": "unknown", "title": "No Write" }),
            )
            .unwrap_err();
        assert!(matches!(
            patch_unknown_role_err,
            crate::DbError::InvalidInput {
                code: "invalid_session_role",
                ..
            }
        ));

        assert_eq!(db.head_seq().unwrap(), head_before);
        let stored_legacy = db.get_session(&legacy.id).unwrap();
        assert_eq!(stored_legacy.role, "legacy-custom");
        assert_eq!(stored_legacy.title.as_deref(), Some("Keep Title"));
        assert_eq!(stored_legacy.archived_at, None);
        assert!(serde_json::to_value(&stored_legacy).is_err());
        let stored_alias = db.get_session(&legacy_alias.id).unwrap();
        assert_eq!(stored_alias.role, "explorer");
        assert_eq!(stored_alias.title.as_deref(), Some("Keep Alias Title"));
        assert!(serde_json::to_value(&stored_alias).is_err());
        assert_eq!(
            db.get_session(&agent.id).unwrap().title.as_deref(),
            Some("Web Session")
        );

        let snap_sessions = db.snapshot_sessions().unwrap();
        assert!(
            snap_sessions
                .iter()
                .all(|s| s.id != legacy.id && s.id != legacy_alias.id)
        );
        assert!(snap_sessions.iter().any(|s| s.id == agent.id));
        assert!(snap_sessions.iter().any(|s| s.id == worker.id));
        let snap_json = json!(snap_sessions);
        assert!(snap_json.as_array().unwrap().iter().all(|s| matches!(
            s["role"].as_str(),
            Some("agent" | "worker" | "pm" | "orchestrator")
        )));
        for target_id in [&legacy.id, &legacy_alias.id] {
            assert!(matches!(
                db.session_snapshot(target_id, None),
                Err(crate::DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                })
            ));
        }
        let resumable = db.list_resumable_sessions(None, true).unwrap();
        assert!(
            resumable
                .iter()
                .all(|s| s.id != legacy.id && s.id != legacy_alias.id)
        );
    }

    #[test]
    fn create_session_derives_git_branch_and_detached_head_sha_while_ignoring_forged_client_branch()
    {
        let root =
            std::env::temp_dir().join(format!("af-db-branch-802-{}", crate::write::new_uuid()));
        let git_repo = root.join("git-repo");
        let non_git_dir = root.join("non-git");
        std::fs::create_dir_all(&git_repo).unwrap();
        std::fs::create_dir_all(&non_git_dir).unwrap();

        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(&git_repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "Tester")
                .env("GIT_AUTHOR_EMAIL", "tester@example.com")
                .env("GIT_COMMITTER_NAME", "Tester")
                .env("GIT_COMMITTER_EMAIL", "tester@example.com")
                .args(args)
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        run_git(&["init", "-b", "feat/c04-real"]);
        std::fs::write(git_repo.join("README.md"), "hello\n").unwrap();
        run_git(&["add", "README.md"]);
        run_git(&["commit", "-m", "initial"]);
        let head_sha = run_git(&["rev-parse", "HEAD"]);

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();

        let (git_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": git_repo.to_string_lossy(),
                    "branch": "forged/evil-branch",
                    "baseBranch": "forged/evil-base"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create git session");
        assert_eq!(git_sess.branch.as_deref(), Some("feat/c04-real"));
        assert_eq!(git_sess.base_branch, None);

        let (non_git_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": non_git_dir.to_string_lossy(),
                    "branch": "forged/non-git",
                    "baseBranch": "forged/base"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create non-git session");
        assert_eq!(non_git_sess.branch, None);
        assert_eq!(non_git_sess.base_branch, None);

        run_git(&["checkout", "--detach", "HEAD"]);
        let (detached_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": git_repo.to_string_lossy(),
                    "branch": "forged/detached"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create detached head session");
        assert_eq!(detached_sess.branch.as_deref(), Some(head_sha.as_str()));
        assert_eq!(detached_sess.base_branch, None);

        let (derived_sess, _) = db
            .create_derived_session(
                &json!({
                    "provider": "codex",
                    "role": "agent",
                    "cwd": non_git_dir.to_string_lossy()
                }),
                Some("af/review/c04-child"),
                Some("feat/c04-real"),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create derived session");
        assert_eq!(derived_sess.branch.as_deref(), Some("af/review/c04-child"));
        assert_eq!(derived_sess.base_branch.as_deref(), Some("feat/c04-real"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn archived_worker_and_agent_reject_turn_and_queue_writes_while_preserving_stop_patch_and_pm_code()
     {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        for role in ["worker", "agent"] {
            let (sess, _) = db
                .create_session(
                    &json!({
                        "provider": "claude",
                        "role": role,
                        "cwd": "/tmp"
                    }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .expect("create session");
            db.set_session_archived(&sess.id, true).expect("archive");

            for action in ["messages", "steer", "compact"] {
                let err = db
                    .append_session_turn_message(
                        &sess.id,
                        action,
                        &json!({ "text": "blocked while archived" }),
                        TurnOrigin::Owner,
                    )
                    .expect_err("archived non-role session must reject non-stop writes");
                assert!(
                    matches!(
                        err,
                        crate::DbError::Conflict {
                            code: "session_archived",
                            ..
                        }
                    ),
                    "{role}/{action}: {err:?}"
                );
            }

            let queue_err = db
                .enqueue_session_message_with_sender(
                    &sess.id,
                    &json!({ "text": "blocked queue" }),
                    None,
                    &[],
                    None,
                    None,
                )
                .expect_err("archived non-role session must reject queue enqueue");
            assert!(matches!(
                queue_err,
                crate::DbError::Conflict {
                    code: "session_archived",
                    ..
                }
            ));

            let int_ok = db
                .append_session_turn_message(&sess.id, "interrupt", &json!({}), TurnOrigin::Owner)
                .expect("interrupt must stay allowed for termination");
            assert_eq!(int_ok["ok"], json!(true));
            let stop_ok = db
                .append_session_turn_message(&sess.id, "stop", &json!({}), TurnOrigin::Owner)
                .expect("stop must stay allowed for termination");
            assert_eq!(stop_ok["ok"], json!(true));

            let (patched, _) = db
                .update_session(&sess.id, &json!({ "title": "Renamed while archived" }))
                .expect("metadata patch on archived worker/agent remains allowed");
            assert_eq!(patched.title.as_deref(), Some("Renamed while archived"));

            db.set_session_archived(&sess.id, false).expect("unarchive");
            let restored_ok = db
                .append_session_turn_message(
                    &sess.id,
                    "messages",
                    &json!({ "text": "allowed after restore" }),
                    TurnOrigin::Owner,
                )
                .expect("writes succeed after unarchive");
            assert_eq!(restored_ok["ok"], json!(true));
        }

        let (pm_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create pm");
        db.set_session_archived(&pm_sess.id, true)
            .expect("archive pm");
        let pm_err = db
            .append_session_turn_message(
                &pm_sess.id,
                "messages",
                &json!({ "text": "blocked pm" }),
                TurnOrigin::Owner,
            )
            .expect_err("archived pm must keep role_session_archived");
        assert!(matches!(
            pm_err,
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
    }

    #[test]
    fn turn_stop_reason_splits_user_restart_policy_and_system_paths() {
        use super::repair_orphaned_running_turns_on_conn;
        use crate::write_usage::UsageInitiatorKind;
        use rusqlite::params;
        use serde_json::Value;

        let dir =
            std::env::temp_dir().join(format!("af-turn-stop-reason-db-{}", uuid::Uuid::new_v4()));
        let pre_dir = dir.join("pre_migrations");
        std::fs::create_dir_all(&pre_dir).expect("mkdir pre_migrations");
        let all_dir = crate::test_support::migrations_dir();
        let target_mig = "20261226090000_turn_stop_reason";
        for entry in std::fs::read_dir(&all_dir).expect("read migrations") {
            let entry = entry.expect("entry");
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target_mig {
                continue;
            }
            let dst = pre_dir.join(&name);
            std::fs::create_dir_all(&dst).expect("mkdir dst");
            std::fs::copy(
                entry.path().join("migration.sql"),
                dst.join("migration.sql"),
            )
            .expect("copy migration.sql");
        }

        let db_path = dir.join("agentflow.db");
        let legacy_tid = "turn-legacy-null";
        let legacy_sid = "sess-legacy-stop-reason".to_string();
        {
            let pre_db = DeskDb::open(&db_path, Some(&pre_dir)).expect("open pre db");
            pre_db
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, root_thread_id, created_at, updated_at)
                         VALUES (?1, 'agent', 'owner', '', '', '{}', 'claude', 'standard', 'idle', '/tmp', ?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                        params![&legacy_sid],
                    )?;
                    conn.execute(
                        "INSERT OR IGNORE INTO threads (session_id, id, created_at)
                         VALUES (?1, ?1, '2026-01-01T00:00:00Z')",
                        params![&legacy_sid],
                    )?;
                    conn.execute(
                        "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                         VALUES (?1, ?2, ?1, 'interrupted', '2026-01-01T00:00:01Z', '2026-01-01T00:00:02Z')",
                        params![&legacy_sid, legacy_tid],
                    )?;
                    Ok(())
                })
                .expect("seed legacy null turn");
            pre_db.close().expect("close pre db");
        }

        let db = DeskDb::open(&db_path, Some(&all_dir)).expect("upgrade db");
        let legacy_sess = db
            .get_session(&legacy_sid)
            .expect("get upgraded legacy session");
        assert!(legacy_sess.pinned_at.is_none());
        let legacy_turns = db.list_turns(&legacy_sid).expect("list legacy turns");
        assert_eq!(legacy_turns.len(), 1);
        assert_eq!(legacy_turns[0].status, "interrupted");
        assert_eq!(legacy_turns[0].stop_reason, None);
        let legacy_json = serde_json::to_value(&legacy_turns[0]).expect("serialize legacy turn");
        assert!(legacy_json["stopReason"].is_null());

        let (user_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent", "cwd": "/tmp" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create user stop session");
        db.append_session_turn_message(
            &user_sess.id,
            "messages",
            &json!({ "text": "hello" }),
            TurnOrigin::Owner,
        )
        .expect("start user turn");
        db.append_session_turn_message(&user_sess.id, "stop", &json!({}), TurnOrigin::Owner)
            .expect("user stop");
        let user_turns = db.list_turns(&user_sess.id).expect("user turns");
        assert_eq!(user_turns[0].status, "interrupted");
        assert_eq!(user_turns[0].stop_reason.as_deref(), Some("user_stop"));
        let user_completed: Value = db
            .with_conn(|conn| {
                let raw: String = conn.query_row(
                    "SELECT payload FROM events WHERE session_id = ?1 AND type = 'agent.turn.completed' ORDER BY seq DESC LIMIT 1",
                    [&user_sess.id],
                    |r| r.get(0),
                )?;
                Ok(serde_json::from_str(&raw)?)
            })
            .expect("user completed event");
        assert_eq!(user_completed["stopReason"], "user_stop");
        assert_eq!(user_completed["turn"]["stopReason"], "user_stop");

        let (queued_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent", "cwd": "/tmp" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create queued session");
        db.append_session_turn_message(
            &queued_sess.id,
            "messages",
            &json!({ "text": "running" }),
            TurnOrigin::Owner,
        )
        .expect("running turn");
        let queued = db
            .append_session_turn_message(
                &queued_sess.id,
                "messages",
                &json!({ "text": "queued" }),
                TurnOrigin::Owner,
            )
            .expect("queued turn");
        let queued_turn_id = queued["turnId"].as_str().expect("queued turn id");
        db.change_queued_owner_turn_checked(&queued_sess.id, queued_turn_id, None, true)
            .expect("delete queued turn");
        let q_turns = db
            .list_turns(&queued_sess.id)
            .expect("queued session turns");
        let deleted = q_turns
            .iter()
            .find(|t| t.id == queued_turn_id)
            .expect("deleted turn");
        assert_eq!(deleted.status, "interrupted");
        assert_eq!(deleted.stop_reason.as_deref(), Some("user_stop"));

        let (policy_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent", "cwd": "/tmp" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create policy session");
        db.append_session_turn_message(
            &policy_sess.id,
            "messages",
            &json!({ "text": "policy check" }),
            TurnOrigin::Host,
        )
        .expect("start policy turn");
        db.append_session_turn_message(
            &policy_sess.id,
            "interrupt",
            &json!({ "reason": "estop_active", "message": "estop" }),
            TurnOrigin::Host,
        )
        .expect("policy stop");
        let policy_turns = db.list_turns(&policy_sess.id).expect("policy turns");
        assert_eq!(policy_turns[0].status, "interrupted");
        assert_eq!(policy_turns[0].stop_reason.as_deref(), Some("policy_stop"));
        assert_eq!(
            policy_turns[0]
                .error
                .as_ref()
                .and_then(|e| e["code"].as_str()),
            Some("estop_active")
        );
        let policy_completed: Value = db
            .with_conn(|conn| {
                let raw: String = conn.query_row(
                    "SELECT payload FROM events WHERE session_id = ?1 AND type = 'agent.turn.completed' ORDER BY seq DESC LIMIT 1",
                    [&policy_sess.id],
                    |r| r.get(0),
                )?;
                Ok(serde_json::from_str(&raw)?)
            })
            .expect("policy completed event");
        assert_eq!(policy_completed["stopReason"], "policy_stop");
        assert_eq!(policy_completed["turn"]["stopReason"], "policy_stop");
        assert_eq!(policy_completed["reason"], "estop_active");

        let (restart_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent", "cwd": "/tmp" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create restart session");
        db.append_session_turn_message(
            &restart_sess.id,
            "messages",
            &json!({ "text": "orphan" }),
            TurnOrigin::Host,
        )
        .expect("start orphan turn");
        db.with_conn(|conn| {
            repair_orphaned_running_turns_on_conn(conn)?;
            Ok(())
        })
        .expect("repair orphans");
        let restart_turns = db.list_turns(&restart_sess.id).expect("restart turns");
        assert_eq!(restart_turns[0].status, "interrupted");
        assert_eq!(
            restart_turns[0].stop_reason.as_deref(),
            Some("server_restart")
        );

        let (archive_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent", "cwd": "/tmp" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create archive session");
        db.append_session_turn_message(
            &archive_sess.id,
            "messages",
            &json!({ "text": "archiving" }),
            TurnOrigin::Host,
        )
        .expect("start archive turn");
        db.set_session_archived(&archive_sess.id, true)
            .expect("archive session");
        let archive_turns = db.list_turns(&archive_sess.id).expect("archive turns");
        assert_eq!(archive_turns[0].status, "interrupted");
        assert_eq!(
            archive_turns[0].stop_reason.as_deref(),
            Some("system_interrupted")
        );
        let archive_event: Value = db
            .with_conn(|conn| {
                let raw: String = conn.query_row(
                    "SELECT payload FROM events WHERE session_id = ?1 AND type = 'agent.turn.cancelled' ORDER BY seq DESC LIMIT 1",
                    [&archive_sess.id],
                    |r| r.get(0),
                )?;
                Ok(serde_json::from_str(&raw)?)
            })
            .expect("archive cancelled event");
        assert_eq!(archive_event["stopReason"], "system_interrupted");
        assert_eq!(archive_event["turn"]["stopReason"], "system_interrupted");

        let (supersede_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent", "cwd": "/tmp" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create supersede session");
        let first = db
            .append_session_turn_message(
                &supersede_sess.id,
                "messages",
                &json!({ "text": "first" }),
                TurnOrigin::Owner,
            )
            .expect("first turn");
        let first_id = first["turnId"].as_str().expect("first turn id");
        db.append_session_turn_message(
            &supersede_sess.id,
            "respond",
            &json!({ "text": "override" }),
            TurnOrigin::Owner,
        )
        .expect("override turn");
        let supersede_turns = db.list_turns(&supersede_sess.id).expect("supersede turns");
        let superseded = supersede_turns
            .iter()
            .find(|t| t.id == first_id)
            .expect("superseded turn");
        assert_eq!(superseded.status, "interrupted");
        assert_eq!(
            superseded.stop_reason.as_deref(),
            Some("system_interrupted")
        );

        for (raw_reason, expected) in [
            (Some("user"), "user_stop"),
            (Some("runner_restart"), "server_restart"),
            (Some("policy_stop"), "policy_stop"),
            (None, "system_interrupted"),
        ] {
            let (lc_sess, _) = db
                .create_session(
                    &json!({ "provider": "claude", "role": "agent", "cwd": "/tmp" }),
                    UsageInitiatorKind::Unknown,
                )
                .expect("create lifecycle session");
            let lc_turn = db
                .append_session_turn_message(
                    &lc_sess.id,
                    "messages",
                    &json!({ "text": "lc" }),
                    TurnOrigin::Host,
                )
                .expect("start lc turn");
            let lc_turn_id = lc_turn["turnId"].as_str().expect("lc turn id");
            let mut msg = json!({
                "sessionId": lc_sess.id,
                "turnId": lc_turn_id,
            });
            if let Some(reason) = raw_reason {
                msg["reason"] = json!(reason);
            }
            db.apply_runner_session_lifecycle_event("turn.cancelled", &msg)
                .expect("apply lifecycle cancel");
            let turns = db.list_turns(&lc_sess.id).expect("lc turns");
            assert_eq!(turns[0].status, "interrupted");
            assert_eq!(turns[0].stop_reason.as_deref(), Some(expected));
        }

        let legacy_deser: crate::models::TurnRecord = serde_json::from_value(json!({
            "sessionId": "s",
            "id": "t",
            "threadId": "th",
            "status": "interrupted",
            "startedAt": "2026-01-01T00:00:00Z",
            "completedAt": "2026-01-01T00:00:01Z",
            "error": null,
            "forkPoint": null,
            "kind": null
        }))
        .expect("deserialize legacy TurnRecord without stopReason");
        assert_eq!(legacy_deser.stop_reason, None);

        db.close().expect("close db");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unarchive_refuses_role_sessions_and_archived_projects_without_writes() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (project, _) = db
            .create_project(&json!({"name": "ArchProj", "path": "/tmp/arch-proj"}))
            .unwrap();
        for role in ["pm", "orchestrator"] {
            let (sess, _) = db
                .create_session(
                    &json!({
                        "provider": "claude",
                        "role": role,
                        "projectId": if role == "pm" { json!(project.id) } else { serde_json::Value::Null },
                        "cwd": "/tmp/arch-proj"
                    }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap();
            let (archived, _) = db.set_session_archived(&sess.id, true).unwrap();
            let before_seq = db.head_seq().unwrap();
            let err = db.set_session_archived(&sess.id, false).unwrap_err();
            assert!(matches!(
                err,
                crate::DbError::Conflict {
                    code: "role_session_archived",
                    ..
                }
            ));
            let after = db.get_session(&sess.id).unwrap();
            assert_eq!(after.archived_at, archived.archived_at);
            assert_eq!(after.status, "archived");
            assert_eq!(db.head_seq().unwrap(), before_seq);
        }

        let (agent, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "projectId": project.id,
                    "cwd": "/tmp/arch-proj"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (agent_archived, _) = db.set_session_archived(&agent.id, true).unwrap();
        db.archive_project(&project.id).unwrap();
        let before_seq = db.head_seq().unwrap();
        let err = db.set_session_archived(&agent.id, false).unwrap_err();
        assert!(matches!(
            err,
            crate::DbError::Conflict {
                code: "project_archived",
                ..
            }
        ));
        let after = db.get_session(&agent.id).unwrap();
        assert_eq!(after.archived_at, agent_archived.archived_at);
        assert_eq!(after.status, "archived");
        assert_eq!(db.head_seq().unwrap(), before_seq);

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET archived_at = '' WHERE id = ?1",
                [&project.id],
            )?;
            Ok(())
        })
        .unwrap();
        let before_seq = db.head_seq().unwrap();
        let err = db.set_session_archived(&agent.id, false).unwrap_err();
        assert!(matches!(
            err,
            crate::DbError::Conflict {
                code: "project_archived",
                ..
            }
        ));
        assert_eq!(db.head_seq().unwrap(), before_seq);
    }

    #[test]
    fn archived_role_session_allows_stop_and_queue_delete_only() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (pm, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.append_session_turn_message(
            &pm.id,
            "messages",
            &json!({"text": "running"}),
            TurnOrigin::Owner,
        )
        .unwrap();
        let queued = db
            .append_session_turn_message(
                &pm.id,
                "messages",
                &json!({"text": "waiting"}),
                TurnOrigin::Owner,
            )
            .unwrap();
        let queued_tid = queued["turnId"].as_str().unwrap().to_string();
        db.set_session_archived(&pm.id, true).unwrap();

        assert!(matches!(
            db.append_session_turn_message(
                &pm.id,
                "messages",
                &json!({"text": "send"}),
                TurnOrigin::Owner,
            )
            .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.append_session_turn_message(&pm.id, "compact", &json!({}), TurnOrigin::Owner,)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.update_session(&pm.id, &json!({"title": "renamed"}))
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.enqueue_session_message_with_sender(
                &pm.id,
                &json!({"text": "q"}),
                None,
                &[],
                None,
                None
            )
            .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.queued_owner_input(&pm.id, &queued_tid).unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.change_queued_owner_turn_checked(&pm.id, &queued_tid, Some("edited"), true)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));
        assert!(matches!(
            db.put_queued_owner_turn_first_checked(&pm.id, &queued_tid, true)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));

        let (remaining, _) = db
            .change_queued_owner_turn_checked(&pm.id, &queued_tid, None, true)
            .unwrap();
        assert!(remaining.is_empty());
        assert_eq!(db.get_session(&pm.id).unwrap().status, "archived");
        assert_eq!(
            db.append_session_turn_message(&pm.id, "interrupt", &json!({}), TurnOrigin::Owner)
                .unwrap()["ok"],
            json!(true)
        );
        assert_eq!(db.get_session(&pm.id).unwrap().status, "archived");
        assert_eq!(
            db.append_session_turn_message(&pm.id, "stop", &json!({}), TurnOrigin::Owner)
                .unwrap()["ok"],
            json!(true)
        );
        assert_eq!(db.get_session(&pm.id).unwrap().status, "archived");

        let (status_only_pm, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "pm",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET archived_at = NULL, status = 'ARCHIVED' WHERE id = ?1",
                [&status_only_pm.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(matches!(
            db.update_session(&status_only_pm.id, &json!({"title": "renamed"}))
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ));

        let (agent, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.append_session_turn_message(
            &agent.id,
            "messages",
            &json!({"text": "running"}),
            TurnOrigin::Owner,
        )
        .unwrap();
        let agent_q = db
            .append_session_turn_message(
                &agent.id,
                "messages",
                &json!({"text": "waiting"}),
                TurnOrigin::Owner,
            )
            .unwrap();
        let agent_q_tid = agent_q["turnId"].as_str().unwrap().to_string();
        db.set_session_archived(&agent.id, true).unwrap();
        assert!(matches!(
            db.change_queued_owner_turn_checked(&agent.id, &agent_q_tid, None, true)
                .unwrap_err(),
            crate::DbError::Conflict {
                code: "session_archived",
                ..
            }
        ));
    }

    #[test]
    fn manual_compact_sets_handoff_flag_atomically_and_only_complete_clears_it() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET resume_token = 'tok-atomic-1' WHERE id = ?1",
                [sess.id.as_str()],
            )?;
            Ok(())
        })
        .expect("set resume token");

        let first = db
            .append_session_turn_message(&sess.id, "compact", &json!({}), TurnOrigin::Host)
            .expect("first compact");
        assert!(first.get("duplicate").is_none());
        assert!(
            db.has_session_manual_compact_handoff_pending(&sess.id)
                .expect("read pending after compact")
        );
        assert!(
            db.is_session_manual_compact_noop(&sess.id)
                .expect("noop after compact")
        );
        let (manual_count_1, updated_at_before): (u64, i64) = db
            .with_conn(|conn| {
                let (raw, updated_at): (String, i64) = conn.query_row(
                    "SELECT value, updated_at FROM desk_flags WHERE key = ?1",
                    [format!("session_compact_counts:{}", sess.id)],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let parsed: serde_json::Value = serde_json::from_str(&raw).expect("parse counts");
                Ok((
                    parsed["manualCompactCount"].as_u64().unwrap_or(0),
                    updated_at,
                ))
            })
            .expect("read compact flag");
        assert_eq!(manual_count_1, 1);

        let second = db
            .append_session_turn_message(&sess.id, "compact", &json!({}), TurnOrigin::Host)
            .expect("second compact");
        assert_eq!(second["duplicate"], true);

        let t1 = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "retry me" }),
                TurnOrigin::Host,
            )
            .expect("append t1");
        let t1_id = t1["turnId"].as_str().expect("t1 id").to_string();
        let t1_thid = t1["threadId"].as_str().expect("t1 thid").to_string();
        db.fail_session_turn(
            &sess.id,
            &t1_thid,
            &t1_id,
            "empty_cli_response",
            "empty",
            None,
        )
        .expect("fail t1 with empty_cli_response");
        assert!(
            db.has_session_manual_compact_handoff_pending(&sess.id)
                .expect("pending must survive empty_cli_response"),
            "empty_cli_response must not clear manual_handoff_pending"
        );

        let t2 = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "succeeded" }),
                TurnOrigin::Host,
            )
            .expect("append t2");
        let t2_id = t2["turnId"].as_str().expect("t2 id").to_string();
        let t2_thid = t2["threadId"].as_str().expect("t2 thid").to_string();
        let committed = db
            .complete_session_turn(&sess.id, &t2_thid, &t2_id, "real reply", None, None)
            .expect("complete t2");
        assert_eq!(committed["identityMatches"], true);
        assert!(
            !db.has_session_manual_compact_handoff_pending(&sess.id)
                .expect("pending cleared after commit"),
            "successful turn commit must clear manual_handoff_pending in the same tx"
        );
        let updated_at_after: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT updated_at FROM desk_flags WHERE key = ?1",
                    [format!("session_compact_counts:{}", sess.id)],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read updated_at after commit");
        assert_eq!(updated_at_after, updated_at_before);
    }

    #[test]
    fn compact_focus_parses_sanitizes_bounds_and_clears_on_turn_commit() {
        use super::{
            COMPACT_FOCUS_MAX_BYTES, extract_compact_focus, extract_compact_slash_args,
            sanitize_compact_focus,
        };
        assert_eq!(extract_compact_slash_args("/compact"), Some(""));
        assert_eq!(extract_compact_slash_args("/COMPACT   \t\n"), Some(""));
        assert_eq!(
            extract_compact_slash_args("/COMPACT focus on auth migration"),
            Some("focus on auth migration")
        );
        assert_eq!(extract_compact_slash_args("/compacting foo"), None);
        assert_eq!(extract_compact_slash_args("run /compact foo"), None);

        assert_eq!(sanitize_compact_focus("   \r\n\t  ").unwrap(), None);
        assert_eq!(
            sanitize_compact_focus("\u{0000}\u{001b}\u{061c}\u{2060}\u{202e}\u{e0001}").unwrap(),
            None
        );
        assert_eq!(
            sanitize_compact_focus("focus\u{2028}on\r\nauth\u{2029}migration\u{2060}!").unwrap(),
            Some("focus on auth migration!".to_string())
        );

        let at_limit = "a".repeat(COMPACT_FOCUS_MAX_BYTES);
        assert_eq!(
            sanitize_compact_focus(&format!("  {at_limit}  ")).unwrap(),
            Some(at_limit)
        );
        let over_limit = "a".repeat(COMPACT_FOCUS_MAX_BYTES + 1);
        assert!(matches!(
            sanitize_compact_focus(&over_limit),
            Err(DbError::InvalidInput {
                code: "invalid_compact_focus",
                ..
            })
        ));
        let expands_past_limit = format!("{} https://u:p@e.co", "a".repeat(495));
        assert_eq!(expands_past_limit.len(), COMPACT_FOCUS_MAX_BYTES);
        assert!(matches!(
            sanitize_compact_focus(&expands_past_limit),
            Err(DbError::InvalidInput {
                code: "invalid_compact_focus",
                ..
            })
        ));
        assert!(matches!(
            extract_compact_focus(&json!({ "focus": 123 })),
            Err(DbError::InvalidInput {
                code: "invalid_compact_focus",
                ..
            })
        ));
        assert!(matches!(
            extract_compact_focus(&json!({ "focus": serde_json::Value::Null })),
            Err(DbError::InvalidInput {
                code: "invalid_compact_focus",
                ..
            })
        ));
        assert_eq!(
            extract_compact_focus(&json!({ "text": "/compact focus on auth migration" })).unwrap(),
            Some("focus on auth migration".to_string())
        );
        assert_eq!(
            extract_compact_focus(&json!({ "text": "hello world" })).unwrap(),
            None
        );

        let fake_secret = format!(
            "keep {}{}{}",
            "sk-", "ant-api03-", "abcdefghijklmnopqrstuvwxyz0123456789"
        );
        let redacted = sanitize_compact_focus(&fake_secret)
            .unwrap()
            .expect("redacted focus");
        assert!(
            !redacted.contains("abcdefghijklmnopqrstuvwxyz0123456789"),
            "{redacted}"
        );

        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.append_session_turn_message(&sess.id, "compact", &json!({}), TurnOrigin::Host)
            .expect("bare compact");
        let bare_raw: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1",
                    [format!("session_compact_counts:{}", sess.id)],
                    |r| r.get(0),
                )?)
            })
            .expect("read bare flag");
        assert!(!bare_raw.contains("\"manualCompactFocus\":"), "{bare_raw}");

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET resume_token = 'tok-focus-1' WHERE id = ?1",
                [sess.id.as_str()],
            )?;
            Ok(())
        })
        .expect("set resume token");
        db.append_session_turn_message(
            &sess.id,
            "compact",
            &json!({ "focus": "focus on\nauth migration" }),
            TurnOrigin::Host,
        )
        .expect("focused compact");
        assert_eq!(
            db.get_session_manual_compact_focus(&sess.id)
                .expect("read focus"),
            Some("focus on auth migration".to_string())
        );

        let next = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "continue" }),
                TurnOrigin::Host,
            )
            .expect("next turn");
        let tid = next["threadId"].as_str().expect("threadId");
        let trid = next["turnId"].as_str().expect("turnId");
        db.complete_session_turn(&sess.id, tid, trid, "done", None, None)
            .expect("complete next turn");
        assert!(
            !db.has_session_manual_compact_handoff_pending(&sess.id)
                .unwrap()
        );
        assert_eq!(db.get_session_manual_compact_focus(&sess.id).unwrap(), None);
    }

    #[test]
    fn repeated_compact_without_resume_token_updates_focus_without_counting_or_losing_it() {
        use super::CompleteSessionTurnParams;

        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let manual_count = |sid: &str| -> u64 {
            let raw: String = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1",
                        [format!("session_compact_counts:{sid}")],
                        |r| r.get(0),
                    )?)
                })
                .expect("read counts");
            let val: serde_json::Value = serde_json::from_str(&raw).expect("parse");
            val["manualCompactCount"].as_u64().unwrap_or(0)
        };

        let (bare_to_b, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create bare_to_b");
        db.append_session_turn_message(&bare_to_b.id, "compact", &json!({}), TurnOrigin::Host)
            .expect("bare");
        assert_eq!(
            db.get_session_manual_compact_focus(&bare_to_b.id).unwrap(),
            None
        );
        let dup = db
            .append_session_turn_message(
                &bare_to_b.id,
                "compact",
                &json!({ "focus": "B" }),
                TurnOrigin::Host,
            )
            .expect("bare -> B");
        assert_eq!(dup["duplicate"], true);
        assert_eq!(manual_count(&bare_to_b.id), 1);
        assert_eq!(
            db.get_session_manual_compact_focus(&bare_to_b.id).unwrap(),
            Some("B".to_string())
        );

        let (a_to_b, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create a_to_b");
        db.append_session_turn_message(
            &a_to_b.id,
            "compact",
            &json!({ "focus": "A" }),
            TurnOrigin::Host,
        )
        .expect("A");
        let (_, gen_a) = db
            .get_session_manual_compact_focus_state(&a_to_b.id)
            .unwrap();
        let t1 = db
            .append_session_turn_message(
                &a_to_b.id,
                "messages",
                &json!({ "text": "turn 1" }),
                TurnOrigin::Host,
            )
            .expect("t1");
        let dup = db
            .append_session_turn_message(
                &a_to_b.id,
                "compact",
                &json!({ "focus": "B" }),
                TurnOrigin::Host,
            )
            .expect("A -> B");
        assert_eq!(dup["duplicate"], true);
        assert_eq!(manual_count(&a_to_b.id), 1);
        assert_eq!(
            db.get_session_manual_compact_focus(&a_to_b.id).unwrap(),
            Some("B".to_string())
        );
        db.complete_session_turn_with_focus_delivery(
            CompleteSessionTurnParams {
                session_id: &a_to_b.id,
                thread_id: t1["threadId"].as_str().unwrap(),
                turn_id: t1["turnId"].as_str().unwrap(),
                assistant_text: "reply 1",
                resume_token: Some("tok-stale-1"),
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: None,
                expected_account_id: None,
            },
            super::CompactFocusDelivery::Delivered(gen_a.expect("gen_a")),
        )
        .expect("complete stale t1");
        assert!(
            db.has_session_manual_compact_handoff_pending(&a_to_b.id)
                .unwrap()
        );
        assert_eq!(
            db.get_session_manual_compact_focus(&a_to_b.id).unwrap(),
            Some("B".to_string())
        );
        assert_eq!(db.get_session(&a_to_b.id).unwrap().resume_token, None);

        let (_, gen_b) = db
            .get_session_manual_compact_focus_state(&a_to_b.id)
            .unwrap();
        let t2 = db
            .append_session_turn_message(
                &a_to_b.id,
                "messages",
                &json!({ "text": "turn 2" }),
                TurnOrigin::Host,
            )
            .expect("t2");
        db.complete_session_turn_with_focus_delivery(
            CompleteSessionTurnParams {
                session_id: &a_to_b.id,
                thread_id: t2["threadId"].as_str().unwrap(),
                turn_id: t2["turnId"].as_str().unwrap(),
                assistant_text: "reply 2",
                resume_token: Some("tok-fresh-2"),
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: None,
                expected_account_id: None,
            },
            super::CompactFocusDelivery::Delivered(gen_b.expect("gen_b")),
        )
        .expect("complete fresh t2");
        assert!(
            !db.has_session_manual_compact_handoff_pending(&a_to_b.id)
                .unwrap()
        );
        assert_eq!(
            db.get_session_manual_compact_focus(&a_to_b.id).unwrap(),
            None
        );
        assert_eq!(
            db.get_session(&a_to_b.id).unwrap().resume_token.as_deref(),
            Some("tok-fresh-2")
        );

        let (a_to_bare, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create a_to_bare");
        db.append_session_turn_message(
            &a_to_bare.id,
            "compact",
            &json!({ "focus": "A" }),
            TurnOrigin::Host,
        )
        .expect("A");
        let dup = db
            .append_session_turn_message(&a_to_bare.id, "compact", &json!({}), TurnOrigin::Host)
            .expect("A -> bare");
        assert_eq!(dup["duplicate"], true);
        assert_eq!(manual_count(&a_to_bare.id), 1);
        assert_eq!(
            db.get_session_manual_compact_focus(&a_to_bare.id).unwrap(),
            None
        );
        assert!(
            db.has_session_manual_compact_handoff_pending(&a_to_bare.id)
                .unwrap()
        );
    }

    #[test]
    fn not_delivered_handoff_and_stale_empty_fallback_preserve_pending_compact_focus() {
        use super::{CompactFocusDelivery, CompleteSessionTurnParams};

        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");

        let (bot_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create bot_sess");
        db.append_session_turn_message(
            &bot_sess.id,
            "compact",
            &json!({ "focus": "A" }),
            TurnOrigin::Host,
        )
        .expect("compact A");
        let t_bot_1 = db
            .append_session_turn_message(
                &bot_sess.id,
                "messages",
                &json!({ "text": "@bot check" }),
                TurnOrigin::Host,
            )
            .expect("bot turn 1");
        db.complete_session_turn_with_focus_delivery(
            CompleteSessionTurnParams {
                session_id: &bot_sess.id,
                thread_id: t_bot_1["threadId"].as_str().unwrap(),
                turn_id: t_bot_1["turnId"].as_str().unwrap(),
                assistant_text: "bot reply 1",
                resume_token: None,
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: None,
                expected_account_id: None,
            },
            CompactFocusDelivery::NotDelivered,
        )
        .expect("complete bot turn 1");
        assert!(
            db.has_session_manual_compact_handoff_pending(&bot_sess.id)
                .unwrap()
        );
        assert_eq!(
            db.get_session_manual_compact_focus(&bot_sess.id).unwrap(),
            Some("A".to_string())
        );

        let t_bot_2 = db
            .append_session_turn_message(
                &bot_sess.id,
                "messages",
                &json!({ "text": "@bot check again" }),
                TurnOrigin::Host,
            )
            .expect("bot turn 2");
        db.append_session_turn_message(
            &bot_sess.id,
            "compact",
            &json!({ "focus": "B" }),
            TurnOrigin::Host,
        )
        .expect("compact B during bot turn");
        db.complete_session_turn_with_focus_delivery(
            CompleteSessionTurnParams {
                session_id: &bot_sess.id,
                thread_id: t_bot_2["threadId"].as_str().unwrap(),
                turn_id: t_bot_2["turnId"].as_str().unwrap(),
                assistant_text: "bot reply 2",
                resume_token: Some("tok-bot-ignored"),
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: None,
                expected_account_id: None,
            },
            CompactFocusDelivery::NotDelivered,
        )
        .expect("complete bot turn 2");
        assert!(
            db.has_session_manual_compact_handoff_pending(&bot_sess.id)
                .unwrap()
        );
        assert_eq!(
            db.get_session_manual_compact_focus(&bot_sess.id).unwrap(),
            Some("B".to_string())
        );
        assert_eq!(db.get_session(&bot_sess.id).unwrap().resume_token, None);

        let (empty_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create empty_sess");
        db.append_session_turn_message(
            &empty_sess.id,
            "compact",
            &json!({ "focus": "A" }),
            TurnOrigin::Host,
        )
        .expect("compact A empty");
        let (_, gen_a) = db
            .get_session_manual_compact_focus_state(&empty_sess.id)
            .unwrap();
        db.append_session_turn_message(
            &empty_sess.id,
            "compact",
            &json!({ "focus": "B" }),
            TurnOrigin::Host,
        )
        .expect("compact B during turn");
        db.set_session_resume_token_if_identity_matches_with_focus_delivery(
            &empty_sess.id,
            "tok-stale-empty",
            "claude",
            None,
            CompactFocusDelivery::Delivered(gen_a.expect("gen_a")),
        )
        .expect("stale empty resume write");
        assert_eq!(db.get_session(&empty_sess.id).unwrap().resume_token, None);
        assert!(
            db.has_session_manual_compact_handoff_pending(&empty_sess.id)
                .unwrap()
        );
        assert_eq!(
            db.get_session_manual_compact_focus(&empty_sess.id).unwrap(),
            Some("B".to_string())
        );
        let (_, gen_b) = db
            .get_session_manual_compact_focus_state(&empty_sess.id)
            .unwrap();
        db.set_session_resume_token_if_identity_matches_with_focus_delivery(
            &empty_sess.id,
            "tok-current-empty",
            "claude",
            None,
            CompactFocusDelivery::Delivered(gen_b.expect("gen_b")),
        )
        .expect("current empty resume write");
        assert_eq!(
            db.get_session(&empty_sess.id)
                .unwrap()
                .resume_token
                .as_deref(),
            Some("tok-current-empty")
        );
        assert!(
            !db.has_session_manual_compact_handoff_pending(&empty_sess.id)
                .unwrap()
        );
        assert_eq!(
            db.get_session_manual_compact_focus(&empty_sess.id).unwrap(),
            None
        );
        let t_resumed = db
            .append_session_turn_message(
                &empty_sess.id,
                "messages",
                &json!({ "text": "resumed after empty token save" }),
                TurnOrigin::Host,
            )
            .expect("append resumed turn");
        db.complete_session_turn_with_focus_delivery(
            CompleteSessionTurnParams {
                session_id: &empty_sess.id,
                thread_id: t_resumed["threadId"].as_str().unwrap(),
                turn_id: t_resumed["turnId"].as_str().unwrap(),
                assistant_text: "resumed reply",
                resume_token: Some("tok-after-empty-resume"),
                file_evidence: None,
                genui_blocks: Vec::new(),
                expected_provider: None,
                expected_account_id: None,
            },
            CompactFocusDelivery::NotDelivered,
        )
        .expect("complete resumed turn");
        assert_eq!(
            db.get_session(&empty_sess.id)
                .unwrap()
                .resume_token
                .as_deref(),
            Some("tok-after-empty-resume")
        );
    }

    #[test]
    fn open_session_requests_refuse_direct_inbox_close() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (sess_a, _) = db
            .create_session(
                &json!({ "provider": "codex", "role": "worker", "cwd": "/tmp", "projectId": "proj-a" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let (sess_b, _) = db
            .create_session(
                &json!({ "provider": "codex", "role": "worker", "cwd": "/tmp", "projectId": "proj-b" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        db.with_conn(|conn| {
            for (sid, turn_id, status) in [
                (sess_a.id.as_str(), "turn-running", "running"),
                (sess_a.id.as_str(), "turn-completed", "completed"),
                (sess_b.id.as_str(), "turn-starting", "starting"),
            ] {
                conn.execute(
                    "INSERT INTO turns (id, thread_id, session_id, status, started_at) \
                     VALUES (?1, ?2, ?2, ?3, '2026-12-23T00:00:00Z')",
                    params![turn_id, sid, status],
                )?;
            }
            for (sid, item_id, turn_id) in [
                (sess_a.id.as_str(), "item-q-live", "turn-running"),
                (sess_a.id.as_str(), "item-q-stale", "turn-completed"),
                (sess_b.id.as_str(), "item-q-foreign", "turn-starting"),
            ] {
                conn.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?1, ?3, 1, 'user_question', 'in_progress', '{}', '2026-12-23T00:00:00Z', '2026-12-23T00:00:00Z')",
                    params![sid, item_id, turn_id],
                )?;
            }
            for (id, kind, status, sid, req_id, item_id) in [
                ("inb-notice", "message", "open", None, None, None),
                (
                    "inb-q-live",
                    "question",
                    "open",
                    Some(sess_a.id.as_str()),
                    Some("req-q1"),
                    Some("item-q-live"),
                ),
                (
                    "inb-q-stale",
                    "question",
                    "open",
                    Some(sess_a.id.as_str()),
                    Some("req-q2"),
                    Some("item-q-stale"),
                ),
                (
                    "inb-q-foreign",
                    "question",
                    "open",
                    Some(sess_b.id.as_str()),
                    Some("req-q3"),
                    Some("item-q-foreign"),
                ),
                (
                    "inb-a-open",
                    "approval",
                    "open",
                    Some(sess_a.id.as_str()),
                    Some("req-a1"),
                    None,
                ),
                (
                    "inb-a-noreq",
                    "approval",
                    "open",
                    Some(sess_a.id.as_str()),
                    None,
                    None,
                ),
                (
                    "inb-q-done",
                    "question",
                    "resolved",
                    Some(sess_a.id.as_str()),
                    Some("req-q4"),
                    None,
                ),
            ] {
                conn.execute(
                    "INSERT INTO inbox_items (id, kind, status, title, session_id, request_id, item_id, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?1, ?4, ?5, ?6, '2026-12-23T00:00:00Z', '2026-12-23T00:00:00Z')",
                    params![id, kind, status, sid, req_id, item_id],
                )?;
            }
            Ok(())
        })
        .unwrap();

        let err = db
            .dismiss_open_inbox_items(&["inb-notice".into(), "inb-q-live".into()], None)
            .expect_err("active session question must refuse bulk dismiss");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "session_request_needs_response",
                ..
            }
        ));
        assert_eq!(db.get_inbox_item("inb-notice").unwrap().status, "open");
        assert_eq!(db.get_inbox_item("inb-q-live").unwrap().status, "open");

        let err = db
            .mutate_inbox_items_in_projects(
                &["inb-notice".into(), "inb-q-live".into()],
                "resolved",
                None,
                None,
            )
            .expect_err("active session question must refuse bulk resolve");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "session_request_needs_response",
                ..
            }
        ));
        assert_eq!(db.get_inbox_item("inb-notice").unwrap().status, "open");
        assert_eq!(db.get_inbox_item("inb-q-live").unwrap().status, "open");

        let foreign = db
            .dismiss_open_inbox_items(&["inb-q-foreign".into()], Some(&["proj-a".to_string()]))
            .unwrap();
        assert_eq!(foreign, 0);
        assert_eq!(db.get_inbox_item("inb-q-foreign").unwrap().status, "open");

        assert_eq!(
            db.dismiss_open_inbox_items(&["inb-q-stale".into()], None)
                .unwrap(),
            1
        );
        assert_eq!(
            db.get_inbox_item("inb-q-stale").unwrap().status,
            "dismissed"
        );

        assert_eq!(
            db.mutate_inbox_items_in_projects(&["inb-a-open".into()], "resolved", None, None)
                .unwrap(),
            1
        );
        assert_eq!(db.get_inbox_item("inb-a-open").unwrap().status, "resolved");

        assert_eq!(
            db.mutate_inbox_items(&["inb-a-noreq".into()], "resolved", None)
                .unwrap(),
            1
        );
        assert_eq!(
            db.mutate_inbox_items(&["inb-q-done".into()], "dismissed", None)
                .unwrap(),
            1
        );
    }

    #[test]
    fn archived_session_rejects_queue_edits_but_allows_delete() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        for (role, expected_code) in [
            ("worker", "session_archived"),
            ("pm", "role_session_archived"),
        ] {
            let (sess, _) = db
                .create_session(
                    &json!({ "provider": "codex", "role": role, "cwd": "/tmp" }),
                    crate::write_usage::UsageInitiatorKind::Unknown,
                )
                .unwrap();
            db.append_session_turn_message(
                &sess.id,
                "messages",
                &json!({ "text": "running" }),
                TurnOrigin::Owner,
            )
            .unwrap();
            let waiting = db
                .append_session_turn_message(
                    &sess.id,
                    "messages",
                    &json!({ "text": "waiting turn" }),
                    TurnOrigin::Owner,
                )
                .unwrap();
            assert_eq!(waiting["status"], "queued");
            let waiting_turn = waiting["turnId"].as_str().unwrap();
            let (msg, _) = db
                .enqueue_session_message_with_sender(
                    &sess.id,
                    &json!({ "text": "keep me" }),
                    Some("human"),
                    &[],
                    None,
                    None,
                )
                .unwrap();
            db.set_session_archived(&sess.id, true).unwrap();

            let turn_err = db
                .change_queued_owner_turn_checked(&sess.id, waiting_turn, Some("edited"), true)
                .expect_err("archived session must reject queued turn patch");
            assert!(
                matches!(turn_err, DbError::Conflict { code, .. } if code == expected_code),
                "{role}: {turn_err:?}"
            );
            if role == "pm" {
                let (left, _) = db
                    .change_queued_owner_turn_checked(&sess.id, waiting_turn, None, true)
                    .expect("archived role session allows queued turn delete");
                assert_eq!(left.len(), 1);
                assert_eq!(db.get_session(&sess.id).unwrap().status, "archived");
            } else {
                let turn_del_err = db
                    .change_queued_owner_turn_checked(&sess.id, waiting_turn, None, true)
                    .expect_err("archived non-role session rejects queued turn delete");
                assert!(
                    matches!(turn_del_err, DbError::Conflict { code, .. } if code == expected_code),
                    "{role}: {turn_del_err:?}"
                );
            }

            let mut published = false;
            let patch_err = db
                .update_queued_message_with_publish(
                    &sess.id,
                    &msg.id,
                    &json!({ "text": "edited" }),
                    &[],
                    true,
                    Some(&mut || {
                        published = true;
                        Ok(())
                    }),
                )
                .expect_err("archived session must reject queue patch");
            assert!(!published, "{role}: publish must not run on archived patch");
            assert!(
                matches!(patch_err, DbError::Conflict { code, .. } if code == expected_code),
                "{role}: {patch_err:?}"
            );

            let send_err = db
                .delete_or_send_queued_message_checked(&sess.id, &msg.id, true, true)
                .expect_err("archived session must reject send now");
            assert!(
                matches!(send_err, DbError::Conflict { code, .. } if code == expected_code),
                "{role}: {send_err:?}"
            );
            assert!(
                db.list_queued_messages(&sess.id)
                    .unwrap()
                    .iter()
                    .any(|m| m.id == msg.id && m.input["text"] == "keep me")
            );

            db.delete_or_send_queued_message_checked(&sess.id, &msg.id, false, true)
                .expect("archived session allows queue delete");
            assert!(
                !db.list_queued_messages(&sess.id)
                    .unwrap()
                    .iter()
                    .any(|m| m.id == msg.id)
            );
            assert!(db.get_session(&sess.id).unwrap().archived_at.is_some());
        }
    }

    #[test]
    fn append_initial_session_turn_only_publishes_on_success_and_rolls_back_on_publish_error() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (session, _) = db
            .create_session(
                &json!({"provider":"codex","cwd":"/tmp"}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .unwrap();
        let mut called = 0usize;
        let err = db
            .append_initial_session_turn_publishing(
                &session.id,
                &json!({}),
                None,
                None,
                None,
                Some(&mut || {
                    called += 1;
                    Ok(())
                }),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            crate::DbError::InvalidInput {
                code: "empty_message",
                ..
            }
        ));
        assert_eq!(called, 0);

        let err = db
            .append_initial_session_turn_publishing(
                &session.id,
                &json!({"text": "hello with attachment"}),
                None,
                None,
                None,
                Some(&mut || Err(std::io::Error::other("disk full"))),
            )
            .unwrap_err();
        assert!(matches!(err, crate::DbError::Io(_)));
        let turns: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                    [&session.id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(turns, 0);

        let ok = db
            .append_initial_session_turn_publishing(
                &session.id,
                &json!({"text": "hello retry"}),
                None,
                None,
                None,
                Some(&mut || {
                    called += 1;
                    Ok(())
                }),
            )
            .unwrap();
        assert_eq!(ok["ok"], true);
        assert_eq!(called, 1);
    }

    #[test]
    fn session_login_keeps_registered_colliding_account_and_filters_unstored_host_alias() {
        let db = DeskDb::open_in_memory(None).expect("db");
        let (project, _) = db
            .create_project(&serde_json::json!({
                "name": "p",
                "path": "/tmp/p-login-source",
            }))
            .expect("project");
        let (sess, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": project.id,
                    "provider": "claude",
                    "title": "t",
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        db.set_session_login_in_use(&sess.id, "claude", Some("default:claude"))
            .expect("set host alias");
        assert_eq!(
            db.session_login_in_use(&sess.id, "claude").expect("read"),
            Some(None)
        );
        db.create_provider_account(&serde_json::json!({
            "id": "default:claude",
            "providerKind": "claude",
            "label": "Stored Legacy",
            "authMode": "subscription_cli",
            "profileIsolation": "host_default",
        }))
        .expect("insert legacy colliding row");
        assert_eq!(
            db.session_login_in_use(&sess.id, "claude").expect("read"),
            Some(Some("default:claude".to_string()))
        );
    }

    #[test]
    fn resolve_side_chat_request_turn_id_fails_closed_on_missing_cycle_and_deep_chains() {
        let db = DeskDb::open_in_memory(None).expect("db");
        let (project, _) = db
            .create_project(&serde_json::json!({
                "name": "p-rec",
                "path": "/tmp/p-rec-chain",
            }))
            .expect("project");
        let (sess, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": project.id,
                    "provider": "claude",
                    "title": "rec",
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let seed_recovery_turn = |id: &str, status: &str, src: Option<&str>| {
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, '2026-12-27T00:00:00Z')",
                    rusqlite::params![sess.id, sess.id],
                )?;
                conn.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
                     VALUES (?1, ?2, ?3, ?4, '2026-12-27T00:00:01Z', 'resume_recovery')",
                    rusqlite::params![sess.id, id, sess.id, status],
                )?;
                if let Some(source) = src {
                    crate::write::set_policy_flag_on_tx(
                        conn,
                        &format!("recovery_source_turn:{}:{id}", sess.id),
                        source,
                        0,
                    )?;
                }
                Ok(())
            })
            .expect("seed recovery turn");
        };

        seed_recovery_turn("rec-missing", "running", Some("does-not-exist"));
        let missing_err = db
            .resolve_side_chat_request_turn_id(&sess.id)
            .expect_err("missing recovery source must fail closed");
        assert!(matches!(
            missing_err,
            DbError::Conflict { code, .. } if code == "recovery_source_missing"
        ));

        db.with_conn(|conn| {
            conn.execute("DELETE FROM turns WHERE session_id = ?1", [&sess.id])?;
            Ok(())
        })
        .expect("clear turns");
        seed_recovery_turn("rec-a", "completed", Some("rec-b"));
        seed_recovery_turn("rec-b", "running", Some("rec-a"));
        let cycle_err = db
            .resolve_side_chat_request_turn_id(&sess.id)
            .expect_err("cyclic recovery chain must fail closed");
        assert!(matches!(
            cycle_err,
            DbError::Conflict { code, .. } if code == "recovery_chain_cycle"
        ));

        db.with_conn(|conn| {
            conn.execute("DELETE FROM turns WHERE session_id = ?1", [&sess.id])?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
                 VALUES (?1, 'orig-0', ?2, 'completed', '2026-12-27T00:00:00Z', 'messages')",
                rusqlite::params![sess.id, sess.id],
            )?;
            Ok(())
        })
        .expect("seed orig turn");
        for idx in 1..=17 {
            let prev = if idx == 1 {
                "orig-0".to_string()
            } else {
                format!("deep-{}", idx - 1)
            };
            let status = if idx == 17 { "running" } else { "completed" };
            seed_recovery_turn(&format!("deep-{idx}"), status, Some(&prev));
        }
        let deep_err = db
            .resolve_side_chat_request_turn_id(&sess.id)
            .expect_err("recovery chain exceeding 16 steps must fail closed");
        assert!(matches!(
            deep_err,
            DbError::Conflict { code, .. } if code == "recovery_chain_too_deep"
        ));

        db.with_conn(|conn| {
            conn.execute("DELETE FROM turns WHERE session_id = ?1", [&sess.id])?;
            conn.execute("DELETE FROM desk_flags WHERE key LIKE ?1", [format!("recovery_source_turn:{}:%", sess.id)])?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
                 VALUES (?1, 'orig-fb', ?2, 'completed', '2026-12-27T00:00:00Z', 'messages')",
                rusqlite::params![sess.id, sess.id],
            )?;
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, 'item-fb', ?2, 'orig-fb', 1, 'user_message', 'completed', '{\"input\":{\"text\":\"hi\"}}', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                rusqlite::params![sess.id, sess.id],
            )?;
            Ok(())
        })
        .expect("seed fallback orig turn");
        seed_recovery_turn("deep-fb-1", "completed", None);
        for idx in 2..=17 {
            let prev = format!("deep-fb-{}", idx - 1);
            let status = if idx == 17 { "running" } else { "completed" };
            seed_recovery_turn(&format!("deep-fb-{idx}"), status, Some(&prev));
        }
        let deep_fb_err = db
            .resolve_side_chat_request_turn_id(&sess.id)
            .expect_err("17th recovery turn with fallback only must fail closed");
        assert!(matches!(
            deep_fb_err,
            DbError::Conflict { code, .. } if code == "recovery_chain_too_deep"
        ));
    }

    #[test]
    fn session_pin_is_idempotent_unpins_and_clears_on_archive() {
        let proj_dir = std::env::temp_dir().join(format!(
            "af-pin-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&proj_dir).expect("mkdir proj");
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open");
        let (proj, _) = db
            .create_project(&json!({
                "name": "Pin Project",
                "path": proj_dir.display().to_string(),
            }))
            .expect("create project");

        let (projectless, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create projectless");
        let (project_bound, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "agent",
                    "cwd": proj_dir.display().to_string()
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create project_bound");

        assert!(projectless.pinned_at.is_none());
        assert!(project_bound.pinned_at.is_none());

        let (tie_a, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create tie_a");
        let (tie_b, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create tie_b");

        let newer_ts = "2026-12-02T00:00:00.000Z";
        let older_ts = "2026-12-01T00:00:00.000Z";
        let tie_ts = "2026-11-30T00:00:00.000Z";
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
                params![project_bound.id, newer_ts],
            )?;
            conn.execute(
                "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
                params![projectless.id, older_ts],
            )?;
            conn.execute(
                "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
                params![tie_a.id, tie_ts],
            )?;
            conn.execute(
                "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
                params![tie_b.id, tie_ts],
            )?;
            Ok(())
        })
        .expect("seed session updated_at");

        let (pinned, seq) = db
            .update_session(&projectless.id, &json!({ "pinned": true }))
            .expect("pin projectless");
        let first_ts = pinned.pinned_at.clone().expect("pinned_at set");
        assert!(chrono::DateTime::parse_from_rfc3339(&first_ts).is_ok());
        assert_eq!(pinned.updated_at, older_ts);
        assert!(seq > 0);

        let (re_pinned, re_pin_seq) = db
            .update_session(&projectless.id, &json!({ "pinned": true }))
            .expect("re-pin idempotent");
        assert_eq!(re_pinned.pinned_at.as_deref(), Some(first_ts.as_str()));
        assert_eq!(re_pinned.updated_at, older_ts);
        assert!(re_pin_seq > seq);

        let invalid = db
            .update_session(&projectless.id, &json!({ "pinned": "yes" }))
            .expect_err("non-bool pinned rejected");
        assert!(matches!(
            invalid,
            DbError::InvalidInput {
                code: "invalid_pinned",
                ..
            }
        ));
        assert_eq!(
            db.get_session(&projectless.id)
                .expect("after invalid")
                .updated_at,
            older_ts
        );

        let (unpinned, unpin_seq) = db
            .update_session(&projectless.id, &json!({ "pinned": false }))
            .expect("unpin");
        assert!(unpinned.pinned_at.is_none());
        assert_eq!(unpinned.updated_at, older_ts);
        assert!(unpin_seq > re_pin_seq);

        let (re_unpinned, re_unpin_seq) = db
            .update_session(&projectless.id, &json!({ "pinned": false }))
            .expect("duplicate unpin");
        assert!(re_unpinned.pinned_at.is_none());
        assert_eq!(re_unpinned.updated_at, older_ts);
        assert!(re_unpin_seq > unpin_seq);

        let (tie_pinned, _) = db
            .update_session(&tie_b.id, &json!({ "pinned": true }))
            .expect("pin tie_b");
        assert_eq!(tie_pinned.updated_at, tie_ts);
        let (tie_unpinned, _) = db
            .update_session(&tie_b.id, &json!({ "pinned": false }))
            .expect("unpin tie_b");
        assert!(tie_unpinned.pinned_at.is_none());
        assert_eq!(tie_unpinned.updated_at, tie_ts);
        assert_eq!(
            db.get_session(&tie_a.id).expect("get tie_a").updated_at,
            tie_ts
        );

        let (edited, edit_seq) = db
            .update_session(&tie_b.id, &json!({ "title": "Edited tie_b" }))
            .expect("edit tie_b");
        assert!(edit_seq > re_unpin_seq);
        assert!(edited.updated_at.as_str() > newer_ts);

        let (edited_and_pinned, _) = db
            .update_session(
                &tie_a.id,
                &json!({ "pinned": true, "title": "Edited and pinned tie_a" }),
            )
            .expect("edit and pin tie_a");
        assert!(edited_and_pinned.pinned_at.is_some());
        assert!(edited_and_pinned.updated_at.as_str() > newer_ts);

        let (pb_pinned, _) = db
            .update_session(&project_bound.id, &json!({ "pinned": true }))
            .expect("pin project_bound");
        assert!(pb_pinned.pinned_at.is_some());
        assert_eq!(pb_pinned.updated_at, newer_ts);

        let (archived, _) = db
            .set_session_archived(&project_bound.id, true)
            .expect("archive pinned session");
        assert!(archived.archived_at.is_some());
        assert!(archived.pinned_at.is_none());

        let pin_archived_err = db
            .update_session(&project_bound.id, &json!({ "pinned": true }))
            .expect_err("pinning archived session must fail");
        assert!(matches!(
            pin_archived_err,
            DbError::Conflict {
                code: "session_archived",
                ..
            }
        ));

        let (status_archive_target, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "agent",
                    "cwd": "/tmp"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create status_archive_target");
        let (target_pinned, _) = db
            .update_session(&status_archive_target.id, &json!({ "pinned": true }))
            .expect("pin status_archive_target");
        assert!(target_pinned.pinned_at.is_some());
        let status_archive_pin_err = db
            .update_session(
                &status_archive_target.id,
                &json!({ "status": "archived", "pinned": true }),
            )
            .expect_err("archiving via status while pinning must fail");
        assert!(matches!(
            status_archive_pin_err,
            DbError::Conflict {
                code: "session_archived",
                ..
            }
        ));
        let still_active = db
            .get_session(&status_archive_target.id)
            .expect("get still_active");
        assert_eq!(still_active.status, "idle");
        assert_eq!(
            still_active.pinned_at.as_deref(),
            target_pinned.pinned_at.as_deref()
        );
        let (status_archived, _) = db
            .update_session(&status_archive_target.id, &json!({ "status": "archived" }))
            .expect("archive via status clears pin");
        assert_eq!(status_archived.status, "archived");
        assert!(status_archived.pinned_at.is_none());

        let (pm_old, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "pm",
                    "cwd": proj_dir.display().to_string()
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create pm_old");
        let (pm_pinned, _) = db
            .update_session(&pm_old.id, &json!({ "pinned": true }))
            .expect("pin pm_old");
        assert!(pm_pinned.pinned_at.is_some());
        let (pm_new, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "pm",
                    "cwd": proj_dir.display().to_string()
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create pm_new");
        let repaired = db
            .with_conn(|conn| Ok(super::repair_duplicate_empty_role_sessions_on_conn(conn)?))
            .expect("repair duplicate role sessions");
        assert!(repaired >= 1);
        let pm_old_after = db.get_session(&pm_old.id).expect("get pm_old");
        let pm_new_after = db.get_session(&pm_new.id).expect("get pm_new");
        let archived_dup = if pm_old_after.archived_at.is_some() {
            pm_old_after
        } else {
            pm_new_after
        };
        assert!(archived_dup.archived_at.is_some());
        assert!(archived_dup.pinned_at.is_none());

        for patch in [json!({ "pinned": true }), json!({ "pinned": false })] {
            let role_err = db
                .update_session(&archived_dup.id, &patch)
                .expect_err("archived role session rejects pin patch");
            assert!(matches!(
                role_err,
                DbError::Conflict {
                    code: "role_session_archived",
                    ..
                }
            ));
        }

        let (orch, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "orchestrator",
                    "cwd": proj_dir.display().to_string()
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create orchestrator");
        let (orch_pinned, _) = db
            .update_session(&orch.id, &json!({ "pinned": true }))
            .expect("pin orchestrator");
        assert!(orch_pinned.pinned_at.is_some());
        let (orch_archived, _) = db
            .set_session_archived(&orch.id, true)
            .expect("archive orchestrator");
        assert!(orch_archived.pinned_at.is_none());
        for patch in [json!({ "pinned": true }), json!({ "pinned": false })] {
            let role_err = db
                .update_session(&orch.id, &patch)
                .expect_err("archived orchestrator session rejects pin patch");
            assert!(matches!(
                role_err,
                DbError::Conflict {
                    code: "role_session_archived",
                    ..
                }
            ));
        }
        let _ = std::fs::remove_dir_all(&proj_dir);
    }

    #[test]
    fn fork_session_preserves_service_tier_and_queued_turn_propagates_it() {
        let dir = std::env::temp_dir().join(format!("af-tier-fork-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = DeskDb::open_in_memory(None).expect("db");
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "model": "gpt-5.4",
                    "serviceTier": "fast",
                    "cwd": dir.display().to_string()
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create");
        assert_eq!(session.service_tier.as_deref(), Some("fast"));

        let (forked, _) = db
            .fork_session(
                &session.id,
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("fork");
        assert_eq!(forked.service_tier.as_deref(), Some("fast"));

        let (forked_model_change, _) = db
            .fork_session(
                &session.id,
                &json!({ "model": "gpt-5-mini" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("fork model change");
        assert!(forked_model_change.service_tier.is_none());

        let (forked_provider_change, _) = db
            .fork_session(
                &session.id,
                &json!({ "provider": "claude", "model": "claude-sonnet-4-5" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("fork provider change");
        assert!(forked_provider_change.service_tier.is_none());

        let (side_same, _) = db
            .create_side_chat_session(
                &session.id,
                &json!({ "question": "same model" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("side chat same");
        assert_eq!(side_same.service_tier.as_deref(), Some("fast"));

        let (side_model_change, _) = db
            .create_side_chat_session(
                &session.id,
                &json!({ "question": "diff model", "model": "gpt-5-mini" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("side chat model change");
        assert!(side_model_change.service_tier.is_none());

        let (side_provider_change, _) = db
            .create_side_chat_session(
                &session.id,
                &json!({ "question": "diff provider", "provider": "claude" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("side chat provider change");
        assert!(side_provider_change.service_tier.is_none());

        let (s2, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "model": "gpt-5.4",
                    "cwd": dir.display().to_string()
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        let first = db
            .append_session_turn_guarded_with_tier(
                &s2.id,
                "messages",
                &json!({ "input": { "text": "first" } }),
                (
                    None,
                    &super::TurnEffortPatch::Unchanged,
                    &super::TurnServiceTierPatch::Set("fast".to_string()),
                ),
                None,
                TurnOrigin::Owner,
            )
            .expect("first turn");
        assert_eq!(first["status"], "running");
        assert_eq!(
            db.get_session(&s2.id).expect("s2").service_tier.as_deref(),
            Some("fast")
        );

        let queued = db
            .append_session_turn_guarded_with_tier(
                &s2.id,
                "messages",
                &json!({ "input": { "text": "second" }, "whenBusy": "queue" }),
                (
                    None,
                    &super::TurnEffortPatch::Unchanged,
                    &super::TurnServiceTierPatch::Clear,
                ),
                None,
                TurnOrigin::Owner,
            )
            .expect("queued turn");
        let q_turn_id = queued["turnId"].as_str().expect("queued turn id");
        assert_eq!(
            db.turn_service_tier_patch(&s2.id, q_turn_id)
                .expect("read patch"),
            super::TurnServiceTierPatch::Clear
        );
        assert_eq!(
            db.get_session(&s2.id)
                .expect("still fast")
                .service_tier
                .as_deref(),
            Some("fast")
        );

        let (s3, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "model": "gpt-5.4",
                    "cwd": dir.display().to_string()
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create s3");
        let first_s3 = db
            .append_session_turn_guarded_with_tier(
                &s3.id,
                "messages",
                &json!({ "input": { "text": "first" } }),
                (
                    None,
                    &super::TurnEffortPatch::Unchanged,
                    &super::TurnServiceTierPatch::Set("fast".to_string()),
                ),
                None,
                TurnOrigin::Owner,
            )
            .expect("first s3 turn");
        let first_s3_tid = first_s3["turnId"].as_str().expect("first tid");
        let queued_s3 = db
            .append_session_turn_guarded_with_tier(
                &s3.id,
                "messages",
                &json!({ "input": { "text": "second" }, "whenBusy": "queue" }),
                (
                    None,
                    &super::TurnEffortPatch::Unchanged,
                    &super::TurnServiceTierPatch::Set("fast".to_string()),
                ),
                None,
                TurnOrigin::Owner,
            )
            .expect("queued s3 turn");
        let q_s3_turn_id = queued_s3["turnId"].as_str().expect("queued s3 turn id");
        let q_s3_thread_id = queued_s3["threadId"].as_str().expect("queued s3 thread id");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
                rusqlite::params![s3.id, first_s3_tid],
            )?;
            conn.execute(
                "UPDATE sessions SET model = 'gpt-5-mini', status = 'idle' WHERE id = ?1",
                rusqlite::params![s3.id],
            )?;
            Ok(())
        })
        .expect("switch model before promotion");
        let started = db
            .start_queued_session_turn_checked_with_tier_validator(
                (&s3.id, q_s3_thread_id, q_s3_turn_id),
                false,
                &std::collections::HashSet::new(),
                (false, false),
                None,
                Some(&|_provider, model, tier| !(model == Some("gpt-5-mini") && tier == "fast")),
            )
            .expect("promote queued turn");
        assert_eq!(started.0, crate::held_queue::PreStartTurnOutcome::Ready);
        assert!(
            db.get_session(&s3.id)
                .expect("s3 after promo")
                .service_tier
                .is_none()
        );
        assert_eq!(
            db.turn_service_tier_patch(&s3.id, q_s3_turn_id)
                .expect("patch after promo"),
            super::TurnServiceTierPatch::Clear
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
