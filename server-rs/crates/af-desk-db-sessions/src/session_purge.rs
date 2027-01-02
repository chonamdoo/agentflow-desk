use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::SessionsDb;
use crate::pm_swarm::work::{DeleteWork, delete_work_on_conn};
use crate::session_read::{get_session_on_conn, parse_forked_from};
use crate::session_schedules::{
    DeleteSchedules, check_delete_on_tx, settle_runs_of_deleted_session_on_tx,
};
use af_desk_db_core::DbError;
use af_desk_db_core::models::SessionRecord;
use af_desk_db_core::{MAINTENANCE_BATCH_ROWS, append_event_on_conn, now_millis, with_write_tx};

const SESSION_OWNED_TABLES: [&str; 30] = [
    "mid_turn_deliveries",
    "pm_board_wake_claims",
    "session_context_handoffs",
    "session_schedules",
    "session_schedule_drafts",
    "session_schedule_requests",
    "session_restart_continues",
    "session_limit_resumes",
    "session_limit_notifications",
    "session_cli_processes",
    "events",
    "queued_messages",
    "notices",
    "session_tool_approvals",
    "inbox_items",
    "mcp_tokens",
    "subagent_stop_requests",
    "session_work_items",
    "session_work_item_history",
    "session_work_item_mutations",
    "session_todos",
    "session_todo_history",
    "session_todo_plans",
    "session_flows",
    "personal_reply_drafts",
    "session_human_check_results",
    "session_human_checks",
    "session_human_check_requests",
    "session_secret_refs",
    "session_secret_requests",
];

const SESSION_BACKGROUND_TABLES: [&str; 5] = [
    "turns",
    "threads",
    "session_event_head",
    "session_account_versions",
    "approved_recall_injections",
];

const SESSION_FLAG_NAMES: [&str; 14] = [
    "queued_recovery",
    "context_handoff_note",
    "session_resume_account",
    "session_resume_anchor",
    "session_account_reseed",
    "session_compact_counts",
    "session_material_started",
    "last_turn_prov",
    "work_items_compact_pending",
    "session_fork_cutoff",
    "agy_session_identity",
    "limit_resume_started",
    "pm_delegation_isolated_v1",
    "pm_pending_wake_keys",
];

const SESSION_SCOPED_FLAG_NAMES: [&str; 9] = [
    "session_login",
    "bot_turn_login",
    "home_bound_turn",
    "queued_turn_prov",
    "turn_sender",
    "recovery_source_turn",
    "queued_msg_artifacts",
    "usage_open_turn",
    crate::pm_swarm::work::WORK_REQUEST_TURN_FLAG_NAME,
];

const PERMISSION_START_META_KEYS: [&str; 7] = [
    "elevationGrant",
    "autonomyExplicit",
    "blackbox",
    "nodeKind",
    "node_kind",
    "executionKind",
    "execution_kind",
];

const PERMISSION_ORIGIN_KEYS: [&str; 2] = ["sessionId", "kind"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedSession {
    pub id: String,
    pub project_id: Option<String>,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub project_path: Option<String>,
    pub checkpoint_refs: Vec<String>,
    pub has_shared_ref_component: bool,
    pub secret_request_file_paths: Vec<String>,
    pub secret_request_vault_keys: Vec<String>,
}

pub fn legacy_ref_component(session_id: &str) -> String {
    let cleaned: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "_".to_string()
    } else {
        cleaned
    }
}

pub fn checkpoint_ref_component(session_id: &str) -> String {
    if !session_id.is_empty()
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !session_id.contains("--x")
    {
        return session_id.to_string();
    }
    let sanitized = legacy_ref_component(session_id);
    let digest = Sha256::digest(session_id.as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{sanitized}--x{hex}")
}

fn has_shared_checkpoint_component(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    let target_current = checkpoint_ref_component(session_id);
    let mut stmt = conn.prepare("SELECT id FROM sessions WHERE id <> ?1 AND deleted_at IS NULL")?;
    let rows = stmt.query_map([session_id], |row| row.get::<_, String>(0))?;
    for row in rows {
        let other = row?;
        if checkpoint_ref_component(&other) == target_current
            || legacy_ref_component(&other) == target_current
        {
            return Ok(true);
        }
    }
    Ok(false)
}

impl SessionsDb<'_> {
    pub fn delete_session(
        &self,
        session_id: &str,
        schedules: DeleteSchedules<'_>,
        open_work: impl FnOnce(DeleteWork) -> Option<(&'static str, &'static str)>,
        run_state_lookup: impl FnOnce(&Path, Option<&str>, Option<&str>, &str) -> Option<String>,
    ) -> Result<DeletedSession, DbError> {
        let now = now_millis();
        let data_dir = self.data_dir();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                session.validate_wire_role()?;
                if let Some((code, message)) = open_work(delete_work_on_conn(tx, session_id)?) {
                    return Err(refused(code, message));
                }
                if let Some((code, message)) = unfinished_session_reason(tx, session_id)? {
                    return Err(refused(code, message));
                }
                check_delete_on_tx(tx, session_id, schedules)?;
                let project_path = match session.project_id.as_deref() {
                    Some(id) => tx
                        .query_row("SELECT path FROM projects WHERE id = ?1", [id], |row| {
                            row.get::<_, String>(0)
                        })
                        .optional()?,
                    None => None,
                };
                match run_gate(data_dir, &session, project_path.as_deref(), run_state_lookup) {
                    RunGate::Over => {}
                    RunGate::Running => {
                        return Err(refused(
                            "session_has_af_run",
                            "이 대화에 묶인 작업이 끝나지 않았어요. 끝나거나 중단한 뒤 지울 수 있어요. 그 전에는 보관할 수 있어요",
                        ));
                    }
                    RunGate::Unverified => {
                        return Err(refused(
                            "session_af_run_unverified",
                            "작업이 끝났는지 확인하지 못했어요. 보관은 할 수 있어요",
                        ));
                    }
                }
                let checkpoint_refs = {
                    let mut cp_stmt = tx.prepare(
                        "SELECT ref FROM checkpoints WHERE session_id = ?1 ORDER BY idx ASC",
                    )?;
                    let rows = cp_stmt.query_map([session_id], |row| row.get::<_, String>(0))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                let has_shared_ref_component = has_shared_checkpoint_component(tx, session_id)?;
                tx.execute(
                    "INSERT INTO history_purge (kind, owner_id, cursor_seq, requested_ms, done, finished_ms)
                     VALUES ('session', ?1, -1, ?2, 0, NULL)
                     ON CONFLICT(kind, owner_id) DO NOTHING",
                    params![session_id, now],
                )?;
                let secret_request_file_paths = {
                    let mut sr_file_stmt = tx.prepare(
                        "SELECT file_path FROM session_secret_refs
                         WHERE session_id = ?1 AND file_path IS NOT NULL AND TRIM(file_path) <> ''",
                    )?;
                    let rows = sr_file_stmt.query_map([session_id], |row| row.get::<_, String>(0))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                let secret_request_vault_keys = {
                    let mut sr_key_stmt = tx.prepare(
                        "SELECT vault_key FROM session_secret_refs
                         WHERE session_id = ?1 AND consumed_at IS NULL AND TRIM(vault_key) <> ''",
                    )?;
                    let rows = sr_key_stmt.query_map([session_id], |row| row.get::<_, String>(0))?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                hide_deleted_session_on_conn(tx, session_id, now)?;
                append_event_on_conn(
                    tx,
                    None,
                    "session.deleted",
                    &json!({ "sessionId": session_id, "projectId": session.project_id }),
                )?;
                Ok(DeletedSession {
                    id: session_id.to_string(),
                    project_id: session.project_id,
                    cwd: session.cwd,
                    worktree_path: session.worktree_path,
                    project_path,
                    checkpoint_refs,
                    has_shared_ref_component,
                    secret_request_file_paths,
                    secret_request_vault_keys,
                })
            })
        })
    }

    pub fn pending_session_purges(&self) -> Result<Vec<String>, DbError> {
        self.with_conn(pending_session_purges_on_conn)
    }

    pub fn try_pending_session_purges(&self) -> Result<Option<Vec<String>>, DbError> {
        self.try_with_conn_maintenance(pending_session_purges_on_conn)
    }

    pub fn try_run_session_purge_batch(
        &self,
        session_id: &str,
        batch_limit: usize,
    ) -> Result<Option<(usize, bool)>, DbError> {
        let cap = batch_limit.clamp(1, MAINTENANCE_BATCH_ROWS);
        self.try_with_conn_maintenance(|conn| {
            with_write_tx(conn, |tx| {
                let pending: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM history_purge
                     WHERE kind = 'session' AND owner_id = ?1 AND done = 0)",
                    [session_id],
                    |r| r.get(0),
                )?;
                if !pending {
                    return Ok((0, true));
                }
                purge_session_batch_on_conn(tx, session_id, cap, now_millis())
            })
        })
    }
}

fn pending_session_purges_on_conn(conn: &Connection) -> Result<Vec<String>, DbError> {
    let mut stmt =
        conn.prepare("SELECT owner_id FROM history_purge WHERE kind = 'session' AND done = 0")?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

fn refused(code: &'static str, message: &str) -> DbError {
    DbError::Conflict {
        code,
        message: message.to_string(),
    }
}

enum RunGate {
    Over,
    Running,
    Unverified,
}

fn run_gate(
    data_dir: Option<&Path>,
    session: &SessionRecord,
    project_path: Option<&str>,
    run_state_lookup: impl FnOnce(&Path, Option<&str>, Option<&str>, &str) -> Option<String>,
) -> RunGate {
    if !session.is_af_bound() {
        return RunGate::Over;
    }
    let run = session
        .af_run
        .as_deref()
        .map(str::trim)
        .filter(|run| !run.is_empty());
    let Some(run) = run else {
        return RunGate::Unverified;
    };
    let state = data_dir
        .and_then(|dir| run_state_lookup(dir, session.project_id.as_deref(), project_path, run));
    match state.as_deref() {
        Some("done" | "aborted") => RunGate::Over,
        Some(_) => RunGate::Running,
        None => RunGate::Unverified,
    }
}

fn unfinished_session_reason(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<(&'static str, &'static str)>, DbError> {
    const CHECKS: [(&str, &str, &str); 6] = [
        (
            "session_busy",
            "답하는 중이에요. 멈춘 뒤 지울 수 있어요",
            "SELECT EXISTS(
                 SELECT 1 FROM sessions
                 WHERE id = ?1 AND status IN ('queued', 'starting', 'running', 'waiting')
             ) OR EXISTS(
                 SELECT 1 FROM turns
                 WHERE session_id = ?1 AND status IN ('queued', 'starting', 'running', 'waiting') AND (status <> 'queued' OR delivery_state IS NULL)
             )",
        ),
        (
            "session_has_queued_messages",
            "대기 중인 말이 있어요. 보내거나 지운 뒤 지울 수 있어요",
            "SELECT EXISTS(SELECT 1 FROM queued_messages WHERE session_id = ?1)
             OR EXISTS(SELECT 1 FROM turns WHERE session_id=?1 AND status='queued' AND delivery_state='unsure')",
        ),
        (
            "session_has_pending_approval",
            "답하지 않은 승인이나 질문이 있어요. 답한 뒤 지울 수 있어요",
            "SELECT EXISTS(
                 SELECT 1 FROM session_tool_approvals WHERE session_id = ?1 AND status = 'pending'
             ) OR EXISTS(
                 SELECT 1 FROM inbox_items
                 WHERE session_id = ?1 AND status = 'open' AND request_id IS NOT NULL
             )",
        ),
        (
            "session_has_children",
            "남은 작업 대화가 있어요. 작업 대화를 먼저 지워 주세요",
            "SELECT forked_from FROM sessions WHERE parent_session_id = ?1 AND deleted_at IS NULL",
        ),
        (
            "session_has_running_check",
            "완료 검사가 돌고 있어요. 멈춘 뒤 지울 수 있어요",
            "SELECT EXISTS(
                 SELECT 1 FROM completion_check_chains
                 WHERE session_id = ?1
                   AND (state = 'check_running' OR (state <> 'reported' AND stopped_by IS NULL))
             )",
        ),
        (
            "session_has_scheduled_resume",
            "예약한 이어 하기가 있어요. 보관하면 예약이 취소돼요. 그다음 지울 수 있어요",
            "SELECT EXISTS(
                 SELECT 1 FROM session_limit_resumes
                 WHERE session_id = ?1 AND resume_at IS NOT NULL
             ) OR EXISTS(
                 SELECT 1 FROM session_limit_notifications
                 WHERE session_id = ?1 AND notify_at IS NOT NULL
             )",
        ),
    ];
    for (code, message, sql) in CHECKS {
        let held = if code == "session_has_children" {
            has_task_child(conn, sql, session_id)?
        } else {
            conn.query_row(sql, [session_id], |r| r.get::<_, bool>(0))?
        };
        if held {
            return Ok(Some((code, message)));
        }
    }
    Ok(None)
}

fn has_task_child(conn: &Connection, sql: &str, session_id: &str) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(sql)?;
    let origins = stmt
        .query_map([session_id], |r| r.get::<_, Option<String>>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(origins.into_iter().any(|raw| {
        !matches!(
            parse_forked_from(raw)
                .as_ref()
                .and_then(|origin| origin.get("kind"))
                .and_then(serde_json::Value::as_str),
            Some("fork" | "side_chat")
        )
    }))
}

fn keep_keys(value: Option<Value>, keys: &[&str]) -> Option<String> {
    let Some(Value::Object(mut map)) = value else {
        return None;
    };
    map.retain(|key, _| keys.contains(&key.as_str()));
    (!map.is_empty()).then(|| Value::Object(map).to_string())
}

pub fn hide_deleted_session_on_conn(
    conn: &Connection,
    session_id: &str,
    requested_ms: i64,
) -> Result<(), DbError> {
    let at = DateTime::<Utc>::from_timestamp_millis(requested_ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339();
    let (start_meta, forked_from) = conn
        .query_row(
            "SELECT start_meta, forked_from FROM sessions WHERE id = ?1",
            [session_id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .optional()?
        .unwrap_or_default();
    let start_meta = keep_keys(
        start_meta.and_then(|raw| serde_json::from_str(&raw).ok()),
        &PERMISSION_START_META_KEYS,
    );
    let forked_from = keep_keys(parse_forked_from(forked_from), &PERMISSION_ORIGIN_KEYS);
    conn.execute(
        "UPDATE sessions
         SET deleted_at = COALESCE(deleted_at, ?2), archived_at = COALESCE(archived_at, ?3),
             ended_at = COALESCE(ended_at, ?3), status = 'archived', pinned_at = NULL, updated_at = ?3,
             title = NULL, purpose = '', work_key = '', scope = '{}', progress = NULL,
             issue = NULL, resume_token = NULL, forked_from = ?4, start_meta = ?5,
             result = NULL, start_error = NULL, checks = NULL, mcp_servers = NULL
         WHERE id = ?1",
        params![session_id, requested_ms, at, forked_from, start_meta],
    )?;
    settle_runs_of_deleted_session_on_tx(conn, session_id)?;
    delete_session_rows(conn, session_id, &SESSION_OWNED_TABLES)?;
    delete_session_flags(conn, session_id)?;
    conn.execute(
        "UPDATE completion_check_chains
         SET state = 'reported', status = COALESCE(status, 'not_run'),
             stopped_by = COALESCE(stopped_by, 'cancel'),
             reported_at = COALESCE(reported_at, ?2), updated_at = ?2
         WHERE session_id = ?1 AND state <> 'reported'",
        params![session_id, at],
    )?;
    conn.execute(
        "UPDATE pm_swarm_slices SET stopped_at = ?2, stop_reason = ?3
         WHERE session_id = ?1 AND stopped_at IS NULL",
        params![session_id, at, crate::pm_swarm::work::PAUSED_BY_USER],
    )?;
    conn.execute(
        "UPDATE pm_swarm_slices SET outbox_json = NULL, request_json = NULL WHERE session_id = ?1",
        [session_id],
    )?;
    conn.execute(
        "DELETE FROM blob_pin WHERE kind = 'chat_message' AND owner_id = ?1",
        [session_id],
    )?;
    conn.execute("DELETE FROM artifacts WHERE session_id = ?1", [session_id])?;
    conn.execute(
        "DELETE FROM prompt_checkpoint WHERE scope_id = ?1",
        [session_id],
    )?;
    conn.execute(
        "DELETE FROM bot_genui_blocks WHERE conversation_id = ?1",
        [session_id],
    )?;
    let mut active_memory_ids = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT memory_id FROM approved_recall_memories
             WHERE source_session_id = ?1 AND status = 'active'",
        )?;
        let rows = stmt.query_map([session_id], |r| r.get::<_, String>(0))?;
        for row in rows {
            active_memory_ids.push(row?);
        }
    }
    for memory_id in &active_memory_ids {
        crate::approved_recall::write_tombstone_on_conn(
            conn,
            memory_id,
            crate::approved_recall::TOMBSTONE_REV_INVALIDATED,
        )?;
    }
    conn.execute(
        "UPDATE approved_recall_memories
         SET status = 'invalidated', status_reason = 'source_deleted', updated_at = ?2
         WHERE source_session_id = ?1 AND status = 'active'",
        params![session_id, at],
    )?;
    Ok(())
}

pub fn purge_session_batch_on_conn(
    conn: &Connection,
    session_id: &str,
    cap: usize,
    now_ms: i64,
) -> Result<(usize, bool), DbError> {
    let has_bigram = af_desk_db_core::has_bigram_index_on_conn(conn)?;
    let mut del_search_stmt = conn.prepare(
        "DELETE FROM item_search
         WHERE rowid IN (SELECT rowid FROM item_search WHERE session_id = ?1 LIMIT ?2)
         RETURNING item_id",
    )?;
    let deleted_search = del_search_stmt
        .query_map(params![session_id, cap as i64], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(del_search_stmt);
    if !deleted_search.is_empty() {
        if has_bigram {
            let mut item_rowid_stmt = conn.prepare_cached(
                "SELECT rowid FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            )?;
            for item_id in &deleted_search {
                if let Some(rowid) = item_rowid_stmt
                    .query_row(params![session_id, item_id], |r| r.get::<_, i64>(0))
                    .optional()?
                {
                    af_desk_db_core::delete_bigram_row_on_conn(conn, rowid)?;
                }
            }
        }
        return Ok((deleted_search.len(), false));
    }
    let mut stmt = conn.prepare(
        "DELETE FROM items
         WHERE rowid IN (SELECT rowid FROM items WHERE session_id = ?1 LIMIT ?2)
         RETURNING rowid, id",
    )?;
    let deleted_items = stmt
        .query_map(params![session_id, cap as i64], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let deleted = deleted_items.len();
    for (item_rowid, item_id) in &deleted_items {
        if has_bigram {
            af_desk_db_core::delete_bigram_row_on_conn(conn, *item_rowid)?;
        }
        conn.execute(
            "DELETE FROM tool_output_blobs
             WHERE owner_kind = 'item' AND owner_id = ?1
               AND NOT EXISTS (SELECT 1 FROM items WHERE id = ?1)",
            [item_id],
        )?;
    }
    let remaining: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM items WHERE session_id = ?1)",
        [session_id],
        |r| r.get(0),
    )?;
    if remaining {
        return Ok((deleted, false));
    }
    delete_session_rows(conn, session_id, &SESSION_BACKGROUND_TABLES)?;
    delete_session_rows(conn, session_id, &SESSION_OWNED_TABLES)?;
    delete_session_flags(conn, session_id)?;
    delete_scoped_session_flag(conn, "codex_cum", session_id)?;
    af_desk_db_core::team_budget::forget_session_team_on_conn(conn, session_id)?;
    conn.execute(
        "UPDATE history_purge SET done = 1, finished_ms = ?1
         WHERE kind = 'session' AND owner_id = ?2",
        params![now_ms, session_id],
    )?;
    Ok((deleted, true))
}

fn delete_session_rows(
    conn: &Connection,
    session_id: &str,
    tables: &[&str],
) -> Result<(), DbError> {
    for table in tables {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |r| r.get(0),
        )?;
        if exists {
            conn.execute(
                &format!("DELETE FROM {table} WHERE session_id = ?1"),
                [session_id],
            )?;
        }
    }
    Ok(())
}

fn delete_session_flags(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    for name in SESSION_FLAG_NAMES {
        conn.execute(
            "DELETE FROM desk_flags WHERE key = ?1",
            [format!("{name}:{session_id}")],
        )?;
    }
    for name in SESSION_SCOPED_FLAG_NAMES {
        delete_scoped_session_flag(conn, name, session_id)?;
    }
    conn.execute(
        "DELETE FROM desk_flags WHERE key IN (
             SELECT 'completion_check_meta:' || id FROM completion_check_chains
             WHERE session_id = ?1
         )",
        [session_id],
    )?;
    Ok(())
}

fn delete_scoped_session_flag(
    conn: &Connection,
    name: &str,
    session_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM desk_flags
         WHERE key >= ?1 AND key < ?2 AND instr(substr(key, length(?1) + 1), ':') = 0",
        [
            format!("{name}:{session_id}:"),
            format!("{name}:{session_id};"),
        ],
    )?;
    Ok(())
}
