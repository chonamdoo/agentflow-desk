use std::collections::{BTreeSet, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::completion_checks::COMPLETION_CHECK_TURN_KIND;
use crate::migrate::{DbError, DeskDb};
use crate::models::{
    QueuedMessageRecord, TURN_STOP_REASON_SYSTEM_INTERRUPTED, serialize_session_record_value,
};
use crate::read::{get_inbox_item_on_conn, get_session_on_conn};
use crate::team_budget::{TeamSlot, team_slot_on_conn};
use crate::write::{append_event_on_conn, now_iso, set_policy_flag_on_tx, with_write_tx};
use crate::write_sessions::{
    clear_home_bound_turn_flag_on_tx, finalize_aborted_subagents_on_conn, queued_owner_message_id,
};

pub const HELD_STATE_HELD: &str = "held";
pub const HELD_STATE_ARCHIVED_LEFTOVER: &str = "archived_leftover";
pub const HELD_REASON_PHONE_ACCESS_CHANGED: &str = "phone_access_changed";
pub const HELD_REASON_SESSION_ARCHIVED: &str = "session_archived";
pub const HELD_MESSAGES_PENDING_CODE: &str = "held_messages_pending";
pub const OWNER_REQUIRED_HELD_MESSAGE: &str = "멈춘 말은 소유자만 보내거나 지울 수 있어요.";
pub const OWNER_REQUIRED_BEHIND_HELD_MESSAGE: &str =
    "멈춘 말 뒤에 선 말은 소유자만 지금 보낼 수 있어요.";
pub const OWNER_REQUIRED_EDIT_MESSAGE: &str = "줄 선 말의 내용은 소유자만 고칠 수 있어요.";

const HELD_INBOX_PREFIX: &str = "held:";
const HELD_MESSAGES_PENDING_MESSAGE: &str =
    "멈춘 말이 있어요. 먼저 보내거나 지운 뒤 보관할 수 있어요.";
const HELD_INBOX_RESOLVED_NOTE: &str = "멈춘 말을 모두 처리했어요.";
const HELD_PHONE_BACKFILL_FLAG_KEY: &str = "held_phone_messages_backfilled_v1";
const QUEUED_TURN_PROVENANCE_PREFIX: &str = "queued_turn_prov:";
const TURN_SENDER_PREFIX: &str = "turn_sender:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSenderDevice {
    pub device_id: String,
    pub device_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreStartTurnOutcome {
    Ready,
    Held,
    BlockedByHeld,
    WaitsForTeamSlot,
    NotQueued,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuedTurnPosition {
    NotFound,
    NotQueued,
    Held,
    BehindHeld,
    Runnable,
}

pub fn held_inbox_id(session_id: &str) -> String {
    format!("{HELD_INBOX_PREFIX}{session_id}")
}

pub fn is_held_inbox_id(id: &str) -> bool {
    id.starts_with(HELD_INBOX_PREFIX)
}

fn held_messages_pending_error() -> DbError {
    DbError::Conflict {
        code: HELD_MESSAGES_PENDING_CODE,
        message: HELD_MESSAGES_PENDING_MESSAGE.to_string(),
    }
}

fn has_earlier_held_item_for_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    started_at: &str,
    rowid: i64,
) -> Result<bool, DbError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM turns h
            WHERE h.session_id = ?1
              AND h.status = 'queued'
              AND h.held_state = ?2
              AND COALESCE(h.kind, '') <> ?3
              AND (h.started_at < ?4 OR (h.started_at = ?4 AND h.rowid < ?5))
        ) OR EXISTS (
            SELECT 1 FROM queued_messages q
            WHERE q.session_id = ?1
              AND q.held_state = ?2
              AND q.created_at < ?4
        )",
        params![
            session_id,
            HELD_STATE_HELD,
            COMPLETION_CHECK_TURN_KIND,
            started_at,
            rowid
        ],
        |r| r.get(0),
    )?;
    Ok(exists)
}

pub(crate) fn has_earlier_held_item_for_queued_message_on_conn(
    conn: &Connection,
    session_id: &str,
    created_at: &str,
    rowid: i64,
) -> Result<bool, DbError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM turns h
            WHERE h.session_id = ?1
              AND h.status = 'queued'
              AND h.held_state = ?2
              AND COALESCE(h.kind, '') <> ?3
              AND h.started_at <= ?4
        ) OR EXISTS (
            SELECT 1 FROM queued_messages q
            WHERE q.session_id = ?1
              AND q.held_state = ?2
              AND (q.created_at < ?4 OR (q.created_at = ?4 AND q.rowid < ?5))
        )",
        params![
            session_id,
            HELD_STATE_HELD,
            COMPLETION_CHECK_TURN_KIND,
            created_at,
            rowid
        ],
        |r| r.get(0),
    )?;
    Ok(exists)
}

pub(crate) fn has_runnable_queued_turn_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    if crate::write_sessions::mid_turn::has_unsure(conn, session_id)? {
        return Ok(false);
    }
    let first: Option<(String, i64)> = conn
        .query_row(
            "SELECT started_at, rowid FROM turns
             WHERE session_id = ?1 AND status = 'queued' AND held_state IS NULL
               AND COALESCE(kind, '') <> ?2
             ORDER BY started_at ASC, rowid ASC
             LIMIT 1",
            params![session_id, COMPLETION_CHECK_TURN_KIND],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((started_at, rowid)) = first else {
        return Ok(false);
    };
    Ok(!has_earlier_held_item_for_turn_on_conn(
        conn,
        session_id,
        &started_at,
        rowid,
    )?)
}

pub(crate) fn has_held_messages_in_session_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM turns
            WHERE session_id = ?1 AND status = 'queued' AND held_state = ?2
        ) OR EXISTS (
            SELECT 1 FROM queued_messages
            WHERE session_id = ?1 AND held_state = ?2
        )",
        params![session_id, HELD_STATE_HELD],
        |r| r.get(0),
    )?;
    Ok(exists)
}

pub(crate) fn ensure_session_archivable_no_held_on_tx(
    tx: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    if has_held_messages_in_session_on_conn(tx, session_id)? {
        return Err(held_messages_pending_error());
    }
    Ok(())
}

pub(crate) fn ensure_role_sessions_archivable_no_held_on_tx(
    tx: &Connection,
    role: &str,
    project_id: Option<&str>,
) -> Result<(), DbError> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM turns t
            JOIN sessions s ON s.id = t.session_id
            WHERE s.role = ?1 AND s.archived_at IS NULL AND s.deleted_at IS NULL
              AND ((?2 IS NULL AND s.project_id IS NULL) OR s.project_id = ?2)
              AND t.status = 'queued' AND t.held_state = ?3
        ) OR EXISTS (
            SELECT 1 FROM queued_messages q
            JOIN sessions s ON s.id = q.session_id
            WHERE s.role = ?1 AND s.archived_at IS NULL AND s.deleted_at IS NULL
              AND ((?2 IS NULL AND s.project_id IS NULL) OR s.project_id = ?2)
              AND q.held_state = ?3
        )",
        params![role, project_id, HELD_STATE_HELD],
        |r| r.get(0),
    )?;
    if exists {
        return Err(held_messages_pending_error());
    }
    Ok(())
}

pub(crate) fn ensure_project_archivable_no_held_on_tx(
    tx: &Connection,
    project_id: &str,
) -> Result<(), DbError> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM turns t
            JOIN sessions s ON s.id = t.session_id
            WHERE s.project_id = ?1 AND s.deleted_at IS NULL
              AND t.status = 'queued' AND t.held_state = ?2
        ) OR EXISTS (
            SELECT 1 FROM queued_messages q
            JOIN sessions s ON s.id = q.session_id
            WHERE s.project_id = ?1 AND s.deleted_at IS NULL
              AND q.held_state = ?2
        )",
        params![project_id, HELD_STATE_HELD],
        |r| r.get(0),
    )?;
    if exists {
        return Err(held_messages_pending_error());
    }
    Ok(())
}

fn queued_turn_position_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<QueuedTurnPosition, DbError> {
    let row: Option<(String, Option<String>, String, i64)> = conn
        .query_row(
            "SELECT status, held_state, started_at, rowid
             FROM turns
             WHERE session_id = ?1 AND id = ?2
             LIMIT 1",
            params![session_id, turn_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((status, held_state, started_at, rowid)) = row else {
        return Ok(QueuedTurnPosition::NotFound);
    };
    if status != "queued" {
        return Ok(QueuedTurnPosition::NotQueued);
    }
    if held_state.as_deref() == Some(HELD_STATE_HELD) {
        return Ok(QueuedTurnPosition::Held);
    }
    if has_earlier_held_item_for_turn_on_conn(conn, session_id, &started_at, rowid)? {
        Ok(QueuedTurnPosition::BehindHeld)
    } else {
        Ok(QueuedTurnPosition::Runnable)
    }
}

fn queued_message_position_on_conn(
    conn: &Connection,
    session_id: &str,
    message_id: &str,
) -> Result<QueuedTurnPosition, DbError> {
    let row: Option<(Option<String>, String, i64)> = conn
        .query_row(
            "SELECT held_state, created_at, rowid
             FROM queued_messages
             WHERE session_id = ?1 AND id = ?2
             LIMIT 1",
            params![session_id, message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((held_state, created_at, rowid)) = row else {
        return Ok(QueuedTurnPosition::NotFound);
    };
    if held_state.as_deref() == Some(HELD_STATE_HELD) {
        return Ok(QueuedTurnPosition::Held);
    }
    if has_earlier_held_item_for_queued_message_on_conn(conn, session_id, &created_at, rowid)? {
        Ok(QueuedTurnPosition::BehindHeld)
    } else {
        Ok(QueuedTurnPosition::Runnable)
    }
}

pub(crate) fn resolve_held_inbox_if_empty_on_tx(
    tx: &Connection,
    session_id: &str,
    now: &str,
) -> Result<bool, DbError> {
    if has_held_messages_in_session_on_conn(tx, session_id)? {
        return Ok(false);
    }
    let inbox_id = held_inbox_id(session_id);
    let resolution = json!({
        "by": "codeden",
        "note": HELD_INBOX_RESOLVED_NOTE
    });
    let changed = tx.execute(
        "UPDATE inbox_items
         SET status = 'resolved', resolution = ?2, resolved_at = ?3, updated_at = ?3
         WHERE id = ?1 AND status = 'open'",
        params![inbox_id, resolution.to_string(), now],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    let item = get_inbox_item_on_conn(tx, &inbox_id)?;
    append_event_on_conn(
        tx,
        Some(session_id),
        "inbox.updated",
        &json!({ "id": inbox_id, "status": "resolved", "item": item }),
    )?;
    Ok(true)
}

fn load_session_role_and_archived_on_tx(
    tx: &Connection,
    sid: &str,
) -> Result<(String, bool), DbError> {
    let session: Option<(String, String, Option<String>)> = tx
        .query_row(
            "SELECT role, status, archived_at FROM sessions WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
            [sid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((role, session_status, archived_at)) = session else {
        return Err(DbError::NotFound {
            code: "session_not_found",
            message: format!("Session {sid} not found"),
        });
    };
    crate::models::validate_session_role(&role)?;
    Ok((
        role,
        crate::write_sessions::is_session_archived_state(archived_at.as_deref(), &session_status),
    ))
}

fn session_archived_error(role: &str, sid: &str) -> DbError {
    if matches!(role, "orchestrator" | "pm") {
        DbError::Conflict {
            code: "role_session_archived",
            message: format!("Role session {sid} is archived"),
        }
    } else {
        DbError::Conflict {
            code: "session_archived",
            message: format!("Session {sid} is archived"),
        }
    }
}

pub(crate) fn queued_owner_item_checked_on_tx(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
    is_owner: bool,
    is_delete: bool,
) -> Result<(String, Value, bool), DbError> {
    let (role, is_archived) = load_session_role_and_archived_on_tx(tx, sid)?;
    let row: Option<(String, Option<String>, String, String)> = tx
        .query_row(
            "SELECT t.status, t.held_state, i.id, i.data FROM turns t JOIN items i
             ON i.session_id = t.session_id AND i.turn_id = t.id
             WHERE t.session_id = ?1 AND t.id = ?2 AND t.kind = 'messages'
             AND i.kind = 'user_message' ORDER BY i.position, i.rowid LIMIT 1",
            params![sid, turn_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let missing = || DbError::NotFound {
        code: "queue_item_not_found",
        message: "Queued message not found".to_string(),
    };
    let (status, held_state, item_id, data) = row.ok_or_else(missing)?;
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
    let is_held = held_state.as_deref() == Some(HELD_STATE_HELD);
    if !is_owner && is_held {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: OWNER_REQUIRED_HELD_MESSAGE.to_string(),
        });
    }
    let allowed_archived_held_delete = is_owner && is_delete && is_held;
    let allowed_archived_role_delete =
        is_delete && !is_held && matches!(role.as_str(), "orchestrator" | "pm");
    if is_archived && !allowed_archived_held_delete && !allowed_archived_role_delete {
        return Err(session_archived_error(&role, sid));
    }
    Ok((item_id, item, is_held))
}

pub(crate) fn guard_send_now_owner_turn_on_tx(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
    is_owner: bool,
) -> Result<bool, DbError> {
    let pos = queued_turn_position_on_conn(tx, sid, turn_id)?;
    if !is_owner
        && matches!(
            pos,
            QueuedTurnPosition::Held | QueuedTurnPosition::BehindHeld
        )
    {
        let message = if pos == QueuedTurnPosition::Held {
            OWNER_REQUIRED_HELD_MESSAGE
        } else {
            OWNER_REQUIRED_BEHIND_HELD_MESSAGE
        };
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: message.to_string(),
        });
    }
    let (_, _, is_held) = queued_owner_item_checked_on_tx(tx, sid, turn_id, is_owner, false)?;
    Ok(is_held)
}

pub(crate) fn release_held_turn_for_send_now_on_tx(
    tx: &Connection,
    sid: &str,
    turn_id: &str,
    now: &str,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE turns SET held_state = NULL, held_reason = NULL
         WHERE session_id = ?1 AND id = ?2 AND status = 'queued'",
        params![sid, turn_id],
    )?;
    resolve_held_inbox_if_empty_on_tx(tx, sid, now)?;
    Ok(())
}

pub(crate) fn ensure_queued_message_editable_on_tx(
    tx: &Connection,
    sid: &str,
    mid: &str,
    is_owner: bool,
) -> Result<(), DbError> {
    let held_state: Option<Option<String>> = tx
        .query_row(
            "SELECT held_state FROM queued_messages WHERE id = ?1 AND session_id = ?2 LIMIT 1",
            params![mid, sid],
            |r| r.get(0),
        )
        .optional()?;
    if held_state.flatten().as_deref() != Some(HELD_STATE_HELD) {
        return Ok(());
    }
    if !is_owner {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: OWNER_REQUIRED_EDIT_MESSAGE.to_string(),
        });
    }
    let (role, is_archived) = load_session_role_and_archived_on_tx(tx, sid)?;
    if is_archived {
        return Err(session_archived_error(&role, sid));
    }
    Ok(())
}

pub(crate) fn guard_queued_message_action_on_tx(
    tx: &Connection,
    sid: &str,
    mid: &str,
    existing: Option<QueuedMessageRecord>,
    send_now: bool,
    is_owner: bool,
) -> Result<QueuedMessageRecord, DbError> {
    let Some(popped) = existing else {
        return Err(DbError::NotFound {
            code: "queue_item_not_found",
            message: format!("Queued message {mid} not found"),
        });
    };
    if send_now && !is_owner {
        let pos = queued_message_position_on_conn(tx, sid, mid)?;
        if pos == QueuedTurnPosition::Held {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: OWNER_REQUIRED_HELD_MESSAGE.to_string(),
            });
        }
        if pos == QueuedTurnPosition::BehindHeld {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: OWNER_REQUIRED_BEHIND_HELD_MESSAGE.to_string(),
            });
        }
    }
    if popped.state.as_deref() != Some(HELD_STATE_HELD) {
        return Ok(popped);
    }
    if !is_owner {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: OWNER_REQUIRED_HELD_MESSAGE.to_string(),
        });
    }
    let (role, is_archived) = load_session_role_and_archived_on_tx(tx, sid)?;
    if is_archived && send_now {
        return Err(session_archived_error(&role, sid));
    }
    Ok(popped)
}

pub(crate) fn guard_queued_message_for_send_now_on_tx(
    tx: &Connection,
    sid: &str,
    mid: &str,
    is_owner: bool,
) -> Result<(), DbError> {
    let pos = queued_message_position_on_conn(tx, sid, mid)?;
    match pos {
        QueuedTurnPosition::NotFound | QueuedTurnPosition::NotQueued => Err(DbError::NotFound {
            code: "queue_item_not_found",
            message: format!("Queued message {mid} not found"),
        }),
        QueuedTurnPosition::Held if !is_owner => Err(DbError::Forbidden {
            code: "owner_required",
            message: OWNER_REQUIRED_HELD_MESSAGE.to_string(),
        }),
        QueuedTurnPosition::BehindHeld if !is_owner => Err(DbError::Forbidden {
            code: "owner_required",
            message: OWNER_REQUIRED_BEHIND_HELD_MESSAGE.to_string(),
        }),
        QueuedTurnPosition::Held => {
            let (role, is_archived) = load_session_role_and_archived_on_tx(tx, sid)?;
            if is_archived {
                return Err(session_archived_error(&role, sid));
            }
            Ok(())
        }
        QueuedTurnPosition::BehindHeld | QueuedTurnPosition::Runnable => Ok(()),
    }
}

pub(crate) fn ensure_sender_device_active_on_tx(
    tx: &Connection,
    sender_device_id: Option<&str>,
) -> Result<(), DbError> {
    let Some(device_id) = sender_device_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let row: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT state, revoked_at FROM mobile_device_state WHERE device_id = ?1 LIMIT 1",
            [device_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((state, revoked_at)) = row
        && (state != "active" || revoked_at.is_some())
    {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: "연결이 끊긴 휴대폰의 요청은 실행할 수 없어요.".to_string(),
        });
    }
    Ok(())
}

pub(crate) fn recompute_session_status_after_remove_on_tx(
    tx: &Connection,
    session_id: &str,
    now: &str,
) -> Result<(), DbError> {
    let row: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT status, archived_at FROM sessions WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((status, archived_at)) = row else {
        return Ok(());
    };
    if crate::write_sessions::is_session_archived_state(archived_at.as_deref(), &status)
        || status == "stopped"
    {
        return Ok(());
    }
    let has_running: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting'))",
        [session_id],
        |r| r.get(0),
    )?;
    let next_status = if has_running {
        "running"
    } else if has_runnable_queued_turn_on_conn(tx, session_id)? {
        "queued"
    } else {
        "idle"
    };
    tx.execute(
        "UPDATE sessions SET status = ?2, updated_at = ?3 WHERE id = ?1",
        params![session_id, next_status, now],
    )?;
    Ok(())
}

fn upsert_or_reopen_held_inbox_on_tx(
    tx: &Connection,
    session_id: &str,
    now: &str,
) -> Result<(), DbError> {
    let session_meta: Option<(Option<String>, String, Option<String>)> = tx
        .query_row(
            "SELECT title, purpose, project_id FROM sessions WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((title, purpose, project_id)) = session_meta else {
        return Ok(());
    };
    let label = title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let trimmed = purpose.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        })
        .unwrap_or("대화");
    let inbox_title = format!("멈춘 말이 있어요 · {label}");
    let inbox_id = held_inbox_id(session_id);
    let existing_status: Option<String> = tx
        .query_row(
            "SELECT status FROM inbox_items WHERE id = ?1 LIMIT 1",
            [&inbox_id],
            |r| r.get(0),
        )
        .optional()?;
    match existing_status.as_deref() {
        Some("open") => return Ok(()),
        Some(_) => {
            tx.execute(
                "UPDATE inbox_items
                 SET status = 'open', priority = 'high', notify = 'needs_you',
                     title = ?2, body = NULL, project_id = ?3, session_id = ?4,
                     attempts = attempts + 1, resolved_at = NULL, resolution = NULL,
                     updated_at = ?5
                 WHERE id = ?1",
                params![inbox_id, inbox_title, project_id, session_id, now],
            )?;
        }
        None => {
            tx.execute(
                "INSERT INTO inbox_items (
                    id, kind, status, priority, notify, title, body, project_id, session_id,
                    attempts, created_at, updated_at, resolved_at, resolution
                 ) VALUES (?1, 'message', 'open', 'high', 'needs_you', ?2, NULL, ?3, ?4, 1, ?5, ?5, NULL, NULL)",
                params![inbox_id, inbox_title, project_id, session_id, now],
            )?;
        }
    }
    let item = get_inbox_item_on_conn(tx, &inbox_id)?;
    append_event_on_conn(
        tx,
        Some(session_id),
        "inbox.created",
        &json!({ "item": item }),
    )?;
    Ok(())
}

fn emit_held_message_queued_on_tx(
    tx: &Connection,
    session_id: &str,
    turn_id: Option<&str>,
    message_id: Option<&str>,
) -> Result<(), DbError> {
    let message = if let Some(tid) = turn_id {
        let row: Option<(String, Option<String>, bool)> = tx
            .query_row(
                "SELECT t.started_at,
                        (SELECT u.data FROM items u
                         WHERE u.session_id = t.session_id AND u.turn_id = t.id AND u.kind = 'user_message'
                         ORDER BY u.position ASC, u.rowid ASC LIMIT 1),
                        EXISTS(SELECT 1 FROM desk_flags df
                               WHERE df.key = 'home_bound_turn:' || t.session_id || ':' || t.id)
                 FROM turns t
                 WHERE t.session_id = ?1 AND t.id = ?2
                 LIMIT 1",
                params![session_id, tid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
            )
            .optional()?;
        let Some((created_at, Some(raw_item), is_bound)) = row else {
            return Ok(());
        };
        let item: Value = serde_json::from_str(&raw_item)?;
        let Some(input) = item.get("input") else {
            return Ok(());
        };
        let mut msg = json!({
            "id": queued_owner_message_id(tid),
            "sessionId": session_id,
            "input": input,
            "from": "user",
            "createdAt": created_at,
            "state": HELD_STATE_HELD,
            "heldReason": HELD_REASON_PHONE_ACCESS_CHANGED
        });
        if is_bound {
            msg["editable"] = json!(false);
        }
        msg
    } else if let Some(mid) = message_id {
        let row: Option<(String, Option<String>, String)> = tx
            .query_row(
                "SELECT input, sender, created_at FROM queued_messages WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![session_id, mid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((raw_input, sender, created_at)) = row else {
            return Ok(());
        };
        let input = serde_json::from_str::<Value>(&raw_input).unwrap_or(Value::String(raw_input));
        let from = sender
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("user");
        json!({
            "id": mid,
            "sessionId": session_id,
            "input": input,
            "from": from,
            "createdAt": created_at,
            "state": HELD_STATE_HELD,
            "heldReason": HELD_REASON_PHONE_ACCESS_CHANGED
        })
    } else {
        return Ok(());
    };
    append_event_on_conn(
        tx,
        Some(session_id),
        "message.queued",
        &json!({ "message": message }),
    )?;
    Ok(())
}

type SessionItemTarget = (String, String);
type DeviceHoldTargets = (Vec<SessionItemTarget>, Vec<SessionItemTarget>);
type TurnPreStartRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    i64,
);

fn collect_unheld_device_targets_on_tx(
    tx: &Connection,
    device_id: Option<&str>,
) -> Result<DeviceHoldTargets, DbError> {
    let mut turn_stmt = tx.prepare(
        "SELECT t.session_id, t.id
         FROM turns t
         JOIN sessions s ON s.id = t.session_id AND s.deleted_at IS NULL
         WHERE ((?1 IS NULL AND t.sender_device_id IS NOT NULL) OR t.sender_device_id = ?1)
           AND t.status = 'queued'
           AND (t.held_state IS NULL OR t.held_state = ?2)
           AND COALESCE(t.kind, '') = 'messages'
         ORDER BY t.session_id ASC, t.started_at ASC, t.rowid ASC",
    )?;
    let turns = turn_stmt
        .query_map(params![device_id, HELD_STATE_ARCHIVED_LEFTOVER], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(turn_stmt);
    let mut msg_stmt = tx.prepare(
        "SELECT q.session_id, q.id
         FROM queued_messages q
         JOIN sessions s ON s.id = q.session_id AND s.deleted_at IS NULL
         WHERE ((?1 IS NULL AND q.sender_device_id IS NOT NULL) OR q.sender_device_id = ?1)
           AND (q.held_state IS NULL OR q.held_state = ?2)
         ORDER BY q.session_id ASC, q.created_at ASC, q.rowid ASC",
    )?;
    let msgs = msg_stmt
        .query_map(params![device_id, HELD_STATE_ARCHIVED_LEFTOVER], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((turns, msgs))
}

const OWNER_QUEUED_TURN_PREDICATE_SQL: &str = "\
    status = 'queued' \
    AND COALESCE(kind, '') = 'messages' \
    AND EXISTS ( \
        SELECT 1 FROM items u \
        WHERE u.rowid = ( \
            SELECT i2.rowid FROM items i2 \
            WHERE i2.session_id = turns.session_id \
              AND i2.turn_id = turns.id \
              AND i2.kind = 'user_message' \
            ORDER BY i2.position, i2.rowid \
            LIMIT 1 \
        ) \
        AND json_extract(u.data, '$.input.origin') = 'owner' \
    )";

fn interrupt_non_owner_queued_turns_in_scope_on_tx(
    tx: &Connection,
    scope_sql: &str,
    scope_param: &str,
    now: &str,
) -> Result<BTreeSet<String>, DbError> {
    let sql = format!(
        "UPDATE turns \
         SET status = 'interrupted', \
             completed_at = COALESCE(completed_at, ?2), \
             stop_reason = ?3, \
             held_state = NULL, \
             held_reason = NULL \
         WHERE {scope_sql} \
           AND status = 'queued' \
           AND (held_state IS NULL OR held_state = ?4) \
           AND COALESCE(kind, '') <> ?5 \
           AND NOT ({OWNER_QUEUED_TURN_PREDICATE_SQL}) \
         RETURNING session_id, id, thread_id"
    );
    let mut stmt = tx.prepare(&sql)?;
    let ended: Vec<(String, String, String)> = stmt
        .query_map(
            params![
                scope_param,
                now,
                TURN_STOP_REASON_SYSTEM_INTERRUPTED,
                HELD_STATE_ARCHIVED_LEFTOVER,
                COMPLETION_CHECK_TURN_KIND
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut touched_sessions = BTreeSet::new();
    for (session_id, turn_id, thread_id) in ended {
        clear_home_bound_turn_flag_on_tx(tx, &session_id, &turn_id)?;
        append_event_on_conn(
            tx,
            Some(&session_id),
            "agent.turn.cancelled",
            &json!({
                "type": "turn.cancelled",
                "sessionId": session_id,
                "threadId": thread_id,
                "turnId": turn_id,
                "stopReason": TURN_STOP_REASON_SYSTEM_INTERRUPTED,
                "turn": {
                    "id": turn_id,
                    "sessionId": session_id,
                    "threadId": thread_id,
                    "status": "interrupted",
                    "stopReason": TURN_STOP_REASON_SYSTEM_INTERRUPTED,
                    "completedAt": now
                }
            }),
        )?;
        touched_sessions.insert(session_id);
    }
    for session_id in &touched_sessions {
        finalize_aborted_subagents_on_conn(tx, Some(session_id), now)?;
    }
    Ok(touched_sessions)
}

pub(crate) fn park_queued_for_archive_on_tx(
    tx: &Connection,
    session_id: &str,
    now: &str,
) -> Result<(), DbError> {
    let park_sql = format!(
        "UPDATE turns SET held_state = ?2, held_reason = ?3 \
         WHERE session_id = ?1 \
           AND held_state IS NULL \
           AND ({OWNER_QUEUED_TURN_PREDICATE_SQL})"
    );
    tx.execute(
        &park_sql,
        params![
            session_id,
            HELD_STATE_ARCHIVED_LEFTOVER,
            HELD_REASON_SESSION_ARCHIVED
        ],
    )?;
    let _ =
        interrupt_non_owner_queued_turns_in_scope_on_tx(tx, "session_id = ?1", session_id, now)?;
    tx.execute(
        "UPDATE queued_messages SET held_state = ?2, held_reason = ?3
         WHERE session_id = ?1
           AND held_state IS NULL",
        params![
            session_id,
            HELD_STATE_ARCHIVED_LEFTOVER,
            HELD_REASON_SESSION_ARCHIVED
        ],
    )?;
    Ok(())
}

pub(crate) fn park_queued_for_archive_in_project_on_tx(
    tx: &Connection,
    project_id: &str,
    now: &str,
) -> Result<(), DbError> {
    let scope_sql =
        "session_id IN (SELECT id FROM sessions WHERE project_id = ?1 AND deleted_at IS NULL)";
    let park_sql = format!(
        "UPDATE turns SET held_state = ?2, held_reason = ?3 \
         WHERE {scope_sql} \
           AND held_state IS NULL \
           AND ({OWNER_QUEUED_TURN_PREDICATE_SQL}) \
         RETURNING session_id"
    );
    let mut park_stmt = tx.prepare(&park_sql)?;
    let mut touched: BTreeSet<String> = park_stmt
        .query_map(
            params![
                project_id,
                HELD_STATE_ARCHIVED_LEFTOVER,
                HELD_REASON_SESSION_ARCHIVED
            ],
            |r| r.get::<_, String>(0),
        )?
        .collect::<Result<BTreeSet<_>, _>>()?;
    drop(park_stmt);
    touched.extend(interrupt_non_owner_queued_turns_in_scope_on_tx(
        tx, scope_sql, project_id, now,
    )?);
    tx.execute(
        "UPDATE queued_messages SET held_state = ?2, held_reason = ?3
         WHERE session_id IN (
             SELECT id FROM sessions WHERE project_id = ?1 AND deleted_at IS NULL
         )
           AND held_state IS NULL",
        params![
            project_id,
            HELD_STATE_ARCHIVED_LEFTOVER,
            HELD_REASON_SESSION_ARCHIVED
        ],
    )?;
    for session_id in touched {
        recompute_session_status_after_remove_on_tx(tx, &session_id, now)?;
    }
    Ok(())
}

pub(crate) fn hold_turns_and_messages_on_tx(
    tx: &Connection,
    turn_targets: Vec<(String, String)>,
    msg_targets: Vec<(String, String)>,
    now: &str,
) -> Result<bool, DbError> {
    let mut affected = BTreeSet::new();
    for (session_id, turn_id) in turn_targets {
        let changed = tx.execute(
            "UPDATE turns SET held_state = ?3, held_reason = ?4
             WHERE session_id = ?1 AND id = ?2 AND status = 'queued'
               AND (held_state IS NULL OR held_state = ?5)",
            params![
                session_id,
                turn_id,
                HELD_STATE_HELD,
                HELD_REASON_PHONE_ACCESS_CHANGED,
                HELD_STATE_ARCHIVED_LEFTOVER
            ],
        )?;
        if changed > 0 {
            emit_held_message_queued_on_tx(tx, &session_id, Some(&turn_id), None)?;
            affected.insert(session_id);
        }
    }
    for (session_id, message_id) in msg_targets {
        let changed = tx.execute(
            "UPDATE queued_messages SET held_state = ?3, held_reason = ?4
             WHERE session_id = ?1 AND id = ?2
               AND (held_state IS NULL OR held_state = ?5)",
            params![
                session_id,
                message_id,
                HELD_STATE_HELD,
                HELD_REASON_PHONE_ACCESS_CHANGED,
                HELD_STATE_ARCHIVED_LEFTOVER
            ],
        )?;
        if changed > 0 {
            emit_held_message_queued_on_tx(tx, &session_id, None, Some(&message_id))?;
            affected.insert(session_id);
        }
    }
    for session_id in &affected {
        let session_meta: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT status, archived_at FROM sessions WHERE id = ?1 AND deleted_at IS NULL LIMIT 1",
                [session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((status, archived_at)) = session_meta
            && archived_at.is_none()
            && status == "queued"
        {
            let has_running: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting'))",
                [session_id],
                |r| r.get(0),
            )?;
            if !has_running && !has_runnable_queued_turn_on_conn(tx, session_id)? {
                tx.execute(
                    "UPDATE sessions SET status = 'idle', updated_at = ?2 WHERE id = ?1",
                    params![session_id, now],
                )?;
            }
        }
        upsert_or_reopen_held_inbox_on_tx(tx, session_id, now)?;
        let updated = get_session_on_conn(tx, session_id)?;
        let updated_val = serialize_session_record_value(&updated)?;
        append_event_on_conn(
            tx,
            Some(session_id),
            "session.updated",
            &json!({ "session": updated_val }),
        )?;
    }
    Ok(!affected.is_empty())
}

fn should_hold_on_upgrade(raw: Option<&str>) -> bool {
    let Some((grant, attended)) = raw.and_then(|s| s.split_once(':')) else {
        return true;
    };
    if !matches!(attended, "0" | "1") {
        return true;
    }
    let grant_lower = grant.trim().to_ascii_lowercase();
    grant_lower == "mobile_standard"
        || !matches!(
            grant_lower.as_str(),
            "owner" | "bot_or_session_token" | "request_body" | "absent"
        )
}

fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let mut bytes = prefix.as_bytes().to_vec();
    while let Some(last) = bytes.pop() {
        if last < 0x7f {
            bytes.push(last + 1);
            return String::from_utf8(bytes).ok();
        }
    }
    None
}

impl DeskDb {
    pub fn register_mobile_device_state(&self, device_id: &str) -> Result<(), DbError> {
        let did = device_id.trim();
        if did.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_device_id",
                message: "Device id is required".to_string(),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO mobile_device_state (device_id, state, revoked_at)
                     VALUES (?1, 'active', NULL)
                     ON CONFLICT(device_id) DO NOTHING",
                    [did],
                )?;
                Ok(())
            })
        })
    }

    pub fn list_revoked_mobile_device_ids(&self) -> Result<HashSet<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT device_id FROM mobile_device_state WHERE state = 'revoked'")?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<HashSet<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn hold_mobile_device_queued_work(&self, device_ids: &[String]) -> Result<bool, DbError> {
        let normalized: Vec<String> = device_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if normalized.is_empty() {
            return Ok(false);
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut turn_targets = Vec::new();
                let mut msg_targets = Vec::new();
                for device_id in &normalized {
                    let (turns, msgs) = collect_unheld_device_targets_on_tx(tx, Some(device_id))?;
                    turn_targets.extend(turns);
                    msg_targets.extend(msgs);
                }
                hold_turns_and_messages_on_tx(tx, turn_targets, msg_targets, &now)
            })
        })
    }

    pub fn disconnect_mobile_devices_and_hold(
        &self,
        device_ids: &[String],
    ) -> Result<bool, DbError> {
        let normalized: Vec<String> = device_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if normalized.is_empty() {
            return Ok(false);
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut turn_targets = Vec::new();
                let mut msg_targets = Vec::new();
                for device_id in &normalized {
                    tx.execute(
                        "INSERT INTO mobile_device_state (device_id, state, revoked_at)
                         VALUES (?1, 'revoked', ?2)
                         ON CONFLICT(device_id) DO UPDATE SET
                            state = 'revoked',
                            revoked_at = COALESCE(mobile_device_state.revoked_at, excluded.revoked_at)",
                        params![device_id, now],
                    )?;
                    let (turns, msgs) = collect_unheld_device_targets_on_tx(tx, Some(device_id))?;
                    turn_targets.extend(turns);
                    msg_targets.extend(msgs);
                }
                hold_turns_and_messages_on_tx(tx, turn_targets, msg_targets, &now)
            })
        })
    }

    pub fn disconnect_all_mobile_devices_and_hold(
        &self,
        known_device_ids: &[String],
    ) -> Result<bool, DbError> {
        self.disconnect_all_mobile_devices_except_and_hold(known_device_ids, &[])
    }

    pub fn disconnect_all_mobile_devices_except_and_hold(
        &self,
        known_device_ids: &[String],
        preserve_device_ids: &[String],
    ) -> Result<bool, DbError> {
        let preserve: BTreeSet<String> = preserve_device_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .collect();
        let normalized: Vec<String> = known_device_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty() && !preserve.contains(*id))
            .map(ToString::to_string)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for device_id in &normalized {
                    tx.execute(
                        "INSERT INTO mobile_device_state (device_id, state, revoked_at)
                         VALUES (?1, 'revoked', ?2)
                         ON CONFLICT(device_id) DO UPDATE SET
                            state = 'revoked',
                            revoked_at = COALESCE(mobile_device_state.revoked_at, excluded.revoked_at)",
                        params![device_id, now],
                    )?;
                }
                if preserve.is_empty() {
                    tx.execute(
                        "UPDATE mobile_device_state
                         SET state = 'revoked',
                             revoked_at = COALESCE(revoked_at, ?1)
                         WHERE state <> 'revoked' OR revoked_at IS NULL",
                        [&now],
                    )?;
                    let (turn_targets, msg_targets) =
                        collect_unheld_device_targets_on_tx(tx, None)?;
                    return hold_turns_and_messages_on_tx(tx, turn_targets, msg_targets, &now);
                }
                let mut existing_stmt = tx.prepare(
                    "SELECT device_id
                     FROM mobile_device_state
                     WHERE state <> 'revoked' OR revoked_at IS NULL",
                )?;
                let to_revoke: Vec<String> = existing_stmt
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|id| !preserve.contains(id))
                    .collect();
                drop(existing_stmt);
                for device_id in &to_revoke {
                    tx.execute(
                        "UPDATE mobile_device_state
                         SET state = 'revoked',
                             revoked_at = COALESCE(revoked_at, ?1)
                         WHERE device_id = ?2",
                        params![&now, device_id],
                    )?;
                }
                let mut turn_stmt = tx.prepare(
                    "SELECT t.session_id, t.id, t.sender_device_id
                     FROM turns t
                     JOIN sessions s ON s.id = t.session_id AND s.deleted_at IS NULL
                     WHERE t.sender_device_id IS NOT NULL
                       AND t.status = 'queued'
                       AND (t.held_state IS NULL OR t.held_state = ?1)
                       AND COALESCE(t.kind, '') = 'messages'
                     ORDER BY t.session_id ASC, t.started_at ASC, t.rowid ASC",
                )?;
                let turn_targets: Vec<(String, String)> = turn_stmt
                    .query_map([HELD_STATE_ARCHIVED_LEFTOVER], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|(_, _, dev_id)| !preserve.contains(dev_id))
                    .map(|(sid, tid, _)| (sid, tid))
                    .collect();
                drop(turn_stmt);
                let mut msg_stmt = tx.prepare(
                    "SELECT q.session_id, q.id, q.sender_device_id
                     FROM queued_messages q
                     JOIN sessions s ON s.id = q.session_id AND s.deleted_at IS NULL
                     WHERE q.sender_device_id IS NOT NULL
                       AND (q.held_state IS NULL OR q.held_state = ?1)
                     ORDER BY q.session_id ASC, q.created_at ASC, q.rowid ASC",
                )?;
                let msg_targets: Vec<(String, String)> = msg_stmt
                    .query_map([HELD_STATE_ARCHIVED_LEFTOVER], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|(_, _, dev_id)| !preserve.contains(dev_id))
                    .map(|(sid, mid, _)| (sid, mid))
                    .collect();
                drop(msg_stmt);
                hold_turns_and_messages_on_tx(tx, turn_targets, msg_targets, &now)
            })
        })
    }

    pub fn backfill_held_queued_turns_on_startup(&self) -> Result<bool, DbError> {
        let now = now_iso();
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let already_done: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM desk_flags WHERE key = ?1 LIMIT 1",
                        [HELD_PHONE_BACKFILL_FLAG_KEY],
                        |r| r.get(0),
                    )
                    .optional()?;
                if already_done.is_some() {
                    return Ok(false);
                }
                let mut stmt = tx.prepare(
                    "SELECT t.session_id, t.id
                     FROM turns t
                     JOIN sessions s ON s.id = t.session_id AND s.deleted_at IS NULL
                     JOIN items i ON i.rowid = (
                         SELECT u.rowid FROM items u
                         WHERE u.session_id = t.session_id AND u.turn_id = t.id
                           AND u.kind = 'user_message'
                         ORDER BY u.position, u.rowid LIMIT 1
                     )
                     WHERE t.status = 'queued'
                       AND t.held_state IS NULL
                       AND t.sender_device_id IS NULL
                       AND t.kind = 'messages'
                       AND json_extract(i.data, '$.input.origin') = 'owner'
                     ORDER BY t.session_id ASC, t.started_at ASC, t.rowid ASC",
                )?;
                let candidates: Vec<(String, String)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut turn_targets = Vec::new();
                for (session_id, turn_id) in candidates {
                    let queued_key =
                        format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{turn_id}");
                    let sender_key = format!("{TURN_SENDER_PREFIX}{session_id}:{turn_id}");
                    let prov: Option<String> = tx
                        .query_row(
                            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                            [&queued_key],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let raw = if prov.is_some() {
                        prov
                    } else {
                        tx.query_row(
                            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                            [&sender_key],
                            |r| r.get(0),
                        )
                        .optional()?
                    };
                    if should_hold_on_upgrade(raw.as_deref()) {
                        turn_targets.push((session_id, turn_id));
                    }
                }
                let mut msg_stmt = tx.prepare(
                    "SELECT q.session_id, q.id
                     FROM queued_messages q
                     JOIN sessions s ON s.id = q.session_id AND s.deleted_at IS NULL
                     WHERE q.held_state IS NULL
                       AND q.sender_device_id IS NULL
                     ORDER BY q.session_id ASC, q.created_at ASC, q.rowid ASC",
                )?;
                let msg_candidates: Vec<(String, String)> = msg_stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(msg_stmt);

                let mut msg_targets = Vec::new();
                for (session_id, msg_id) in msg_candidates {
                    let sender_key = format!("{TURN_SENDER_PREFIX}{session_id}:{msg_id}");
                    let queued_key =
                        format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:{msg_id}");
                    let sender_raw: Option<String> = tx
                        .query_row(
                            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                            [&sender_key],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let raw = if sender_raw.is_some() {
                        sender_raw
                    } else {
                        tx.query_row(
                            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                            [&queued_key],
                            |r| r.get(0),
                        )
                        .optional()?
                    };
                    if should_hold_on_upgrade(raw.as_deref()) {
                        msg_targets.push((session_id, msg_id));
                    }
                }
                let changed = hold_turns_and_messages_on_tx(tx, turn_targets, msg_targets, &now)?;
                set_policy_flag_on_tx(tx, HELD_PHONE_BACKFILL_FLAG_KEY, "1", now_ms)?;
                Ok(changed)
            })
        })
    }

    pub fn start_queued_session_turn_checked(
        &self,
        target: (&str, &str, &str),
        calls_bot: bool,
        connected_standard_device_ids: &HashSet<String>,
        allow_held: bool,
        provenance: Option<&crate::write_sessions::QueuedTurnProvenanceMove<'_>>,
    ) -> Result<(PreStartTurnOutcome, bool), DbError> {
        self.start_queued_session_turn_checked_with_leftover(
            target,
            calls_bot,
            connected_standard_device_ids,
            allow_held,
            false,
            provenance,
        )
    }

    pub fn start_queued_session_turn_checked_with_leftover(
        &self,
        target: (&str, &str, &str),
        calls_bot: bool,
        connected_standard_device_ids: &HashSet<String>,
        allow_held: bool,
        allow_archived_leftover: bool,
        provenance: Option<&crate::write_sessions::QueuedTurnProvenanceMove<'_>>,
    ) -> Result<(PreStartTurnOutcome, bool), DbError> {
        self.start_queued_session_turn_checked_with_tier_validator(
            target,
            calls_bot,
            connected_standard_device_ids,
            (allow_held, allow_archived_leftover),
            provenance,
            None,
        )
    }

    pub fn start_queued_session_turn_checked_with_tier_validator(
        &self,
        (session_id, thread_id, turn_id): (&str, &str, &str),
        calls_bot: bool,
        connected_standard_device_ids: &HashSet<String>,
        (allow_held, allow_archived_leftover): (bool, bool),
        provenance: Option<&crate::write_sessions::QueuedTurnProvenanceMove<'_>>,
        service_tier_supported: Option<&dyn Fn(&str, Option<&str>, &str) -> bool>,
    ) -> Result<(PreStartTurnOutcome, bool), DbError> {
        let now = now_iso();
        let team_turn_limit = self.team_turn_limit();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<TurnPreStartRow> = tx
                    .query_row(
                        "SELECT status, kind, held_state, sender_device_id, started_at, rowid
                         FROM turns
                         WHERE session_id = ?1 AND id = ?2
                         LIMIT 1",
                        params![session_id, turn_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((status, kind, held_state, sender_device_id, started_at, rowid)) = row else {
                    return Ok((PreStartTurnOutcome::NotQueued, false));
                };
                if status != "queued"
                    || kind.as_deref().unwrap_or("") == COMPLETION_CHECK_TURN_KIND
                {
                    return Ok((PreStartTurnOutcome::NotQueued, false));
                }
                let session = get_session_on_conn(tx, session_id)?;
                if crate::session_todos::is_session_or_project_archived_on_conn(tx, &session)? {
                    return Ok((PreStartTurnOutcome::BlockedByHeld, false));
                }
                if !allow_held {
                    if held_state.as_deref() == Some(HELD_STATE_HELD) {
                        return Ok((PreStartTurnOutcome::Held, false));
                    }
                    if held_state.as_deref() == Some(HELD_STATE_ARCHIVED_LEFTOVER)
                        && !allow_archived_leftover
                    {
                        return Ok((PreStartTurnOutcome::BlockedByHeld, false));
                    }
                    if !allow_archived_leftover && (session.status == "stopped" || crate::write_sessions::mid_turn::has_unsure(tx,session_id)?) {
                        return Ok((PreStartTurnOutcome::BlockedByHeld, false));
                    }
                    if has_earlier_held_item_for_turn_on_conn(tx, session_id, &started_at, rowid)? {
                        return Ok((PreStartTurnOutcome::BlockedByHeld, false));
                    }
                    if let Some(ref device_id) = sender_device_id {
                        let revoked: bool = tx
                            .query_row(
                                "SELECT state, revoked_at FROM mobile_device_state WHERE device_id = ?1 LIMIT 1",
                                [device_id],
                                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
                            )
                            .optional()?
                            .is_some_and(|(st, revoked_at)| st != "active" || revoked_at.is_some());
                        if revoked || !connected_standard_device_ids.contains(device_id) {
                            let changed = hold_turns_and_messages_on_tx(
                                tx,
                                vec![(session_id.to_string(), turn_id.to_string())],
                                Vec::new(),
                                &now,
                            )?;
                            return Ok((PreStartTurnOutcome::Held, changed));
                        }
                    }
                }
                if !crate::restart_continue::lets_line_start_on_conn(tx, session_id)?
                    || crate::team_budget::holds_back_line_on_conn(tx, session_id)?
                {
                    return Ok((PreStartTurnOutcome::BlockedByHeld, false));
                }
                if team_slot_on_conn(tx, session_id, Some(turn_id), team_turn_limit)?
                    == TeamSlot::Full
                {
                    return Ok((PreStartTurnOutcome::WaitsForTeamSlot, false));
                }
                if matches!(
                    held_state.as_deref(),
                    Some(HELD_STATE_HELD) | Some(HELD_STATE_ARCHIVED_LEFTOVER)
                ) {
                    tx.execute(
                        "UPDATE turns SET held_state = NULL, held_reason = NULL
                         WHERE session_id = ?1 AND id = ?2",
                        params![session_id, turn_id],
                    )?;
                }
                if crate::team_budget::is_team_spent_on_conn(tx, session_id)? {
                    crate::team_budget::renew_team_to_continue_on_conn(tx, session_id)?;
                }
                if crate::restart_continue::holds_back_host_on_conn(tx, session_id)? {
                    crate::restart_continue::close_restart_continue_on_conn(
                        tx, session_id, crate::restart_continue::RestartContinueReason::Replaced,
                    )?;
                }
                let started = DeskDb::start_queued_turn_on_tx(
                    tx,
                    (session_id, thread_id, turn_id),
                    calls_bot,
                    provenance,
                    &now,
                    service_tier_supported,
                )?;
                if !started {
                    return Err(DbError::Conflict {
                        code: "queued_turn_missing",
                        message: format!("Queued turn {turn_id} is no longer waiting"),
                    });
                }
                let resolved = if allow_held {
                    resolve_held_inbox_if_empty_on_tx(tx, session_id, &now)?
                } else {
                    false
                };
                Ok((PreStartTurnOutcome::Ready, resolved))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn has_held_messages_in_session(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| has_held_messages_in_session_on_conn(conn, session_id))
    }

    pub fn ensure_session_archivable_no_held(&self, session_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| ensure_session_archivable_no_held_on_tx(conn, session_id))
    }

    pub fn ensure_role_sessions_archivable_no_held(
        &self,
        role: &str,
        project_id: Option<&str>,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| ensure_role_sessions_archivable_no_held_on_tx(conn, role, project_id))
    }

    pub fn ensure_project_archivable_no_held(&self, project_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| ensure_project_archivable_no_held_on_tx(conn, project_id))
    }

    pub fn queued_turn_position(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<QueuedTurnPosition, DbError> {
        self.with_conn(|conn| queued_turn_position_on_conn(conn, session_id, turn_id))
    }

    pub fn queued_message_position(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> Result<QueuedTurnPosition, DbError> {
        self.with_conn(|conn| queued_message_position_on_conn(conn, session_id, message_id))
    }

    pub fn is_queued_message_held(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let state: Option<Option<String>> = conn
                .query_row(
                    "SELECT held_state FROM queued_messages WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                    params![session_id, message_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(state.flatten().as_deref() == Some(HELD_STATE_HELD))
        })
    }

    pub fn unaccepted_turn_ids(&self, session_id: &str) -> Result<HashSet<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT id FROM turns WHERE session_id = ?1 AND status = 'queued'")?;
            Ok(stmt
                .query_map([session_id], |r| r.get::<_, String>(0))?
                .collect::<Result<HashSet<_>, _>>()?)
        })
    }

    pub fn archived_leftover_turn_ids(&self, session_id: &str) -> Result<HashSet<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM turns
                 WHERE session_id = ?1 AND status = 'queued' AND held_state = ?2",
            )?;
            let ids = stmt
                .query_map(params![session_id, HELD_STATE_ARCHIVED_LEFTOVER], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<Result<HashSet<_>, _>>()?;
            Ok(ids)
        })
    }

    pub fn list_non_held_queued_turn_ids(&self, session_id: &str) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id FROM turns
                 WHERE session_id = ?1 AND status = 'queued' AND held_state IS NULL AND delivery_state IS NULL
                   AND COALESCE(kind, '') <> ?2
                 ORDER BY started_at ASC, rowid ASC",
            )?;
            let ids = stmt
                .query_map(params![session_id, COMPLETION_CHECK_TURN_KIND], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(ids)
        })
    }

    pub fn clear_non_held_queued_turn_provenance(
        &self,
        session_id: &str,
    ) -> Result<usize, DbError> {
        let prefix = format!("{QUEUED_TURN_PROVENANCE_PREFIX}{session_id}:");
        let upper = prefix_upper_bound(&prefix);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let keys: Vec<String> = match upper {
                    Some(ref hi) => {
                        let mut stmt = tx.prepare(
                            "SELECT key FROM desk_flags WHERE key >= ?1 AND key < ?2",
                        )?;
                        let rows = stmt.query_map(params![prefix, hi], |r| r.get::<_, String>(0))?;
                        rows.collect::<Result<Vec<_>, _>>()?
                    }
                    None => {
                        let mut stmt =
                            tx.prepare("SELECT key FROM desk_flags WHERE key >= ?1")?;
                        let rows = stmt.query_map([&prefix], |r| r.get::<_, String>(0))?;
                        rows.collect::<Result<Vec<_>, _>>()?
                    }
                };
                let mut removed = 0usize;
                for key in keys {
                    let Some(turn_id) = key.strip_prefix(&prefix) else {
                        continue;
                    };
                    let is_held: bool = tx.query_row(
                        "SELECT EXISTS (
                            SELECT 1 FROM turns
                            WHERE session_id = ?1 AND id = ?2 AND status = 'queued' AND (held_state = ?3 OR delivery_state='unsure')
                        ) OR EXISTS (SELECT 1 FROM queued_messages WHERE session_id=?1 AND id=?2 AND delivery_state='unsure')",
                        params![session_id, turn_id, HELD_STATE_HELD],
                        |r| r.get(0),
                    )?;
                    if !is_held {
                        removed += tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?;
                    }
                }
                Ok(removed)
            })
        })
    }
}
