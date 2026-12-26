use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::migrate::{DbError, DeskDb};
use crate::models::SessionRecord;
use crate::pm_swarm::work::{DeleteWork, delete_work_on_conn};
use crate::projection::ProjectionReader;
use crate::read::{get_session_on_conn, parse_forked_from};
use crate::storage_maintenance::MAINTENANCE_BATCH_ROWS;
use crate::write::{append_event_on_conn, now_millis, with_write_tx};

const SESSION_OWNED_TABLES: [&str; 13] = [
    "session_limit_resumes",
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
    "personal_reply_drafts",
];

const SESSION_BACKGROUND_TABLES: [&str; 5] = [
    "turns",
    "threads",
    "session_event_head",
    "session_account_versions",
    "approved_recall_injections",
];

const SESSION_FLAG_NAMES: [&str; 7] = [
    "session_resume_account",
    "session_resume_anchor",
    "session_account_reseed",
    "session_compact_counts",
    "session_material_started",
    "last_turn_prov",
    "work_items_compact_pending",
];

const SESSION_SCOPED_FLAG_NAMES: [&str; 6] = [
    "session_login",
    "bot_turn_login",
    "home_bound_turn",
    "queued_turn_prov",
    "turn_sender",
    "recovery_source_turn",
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

impl DeskDb {
    pub fn delete_session(
        &self,
        session_id: &str,
        open_work: impl FnOnce(DeleteWork) -> Option<(&'static str, &'static str)>,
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
                let project_path = match session.project_id.as_deref() {
                    Some(id) => tx
                        .query_row("SELECT path FROM projects WHERE id = ?1", [id], |row| {
                            row.get::<_, String>(0)
                        })
                        .optional()?,
                    None => None,
                };
                match run_gate(data_dir, &session, project_path.as_deref()) {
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
    let runs = data_dir
        .map(|dir| ProjectionReader::for_data_dir(dir).read_run_completion_map())
        .unwrap_or_default();
    let state = runs
        .lookup(session.project_id.as_deref(), project_path, run)
        .and_then(|run| run.state.as_deref());
    match state {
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
                 WHERE session_id = ?1 AND status IN ('queued', 'starting', 'running', 'waiting')
             )",
        ),
        (
            "session_has_queued_messages",
            "대기 중인 말이 있어요. 보내거나 지운 뒤 지울 수 있어요",
            "SELECT EXISTS(SELECT 1 FROM queued_messages WHERE session_id = ?1)",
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

pub(crate) fn hide_deleted_session_on_conn(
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
             ended_at = COALESCE(ended_at, ?3), status = 'archived', updated_at = ?3,
             title = NULL, purpose = '', work_key = '', scope = '{}', progress = NULL,
             issue = NULL, resume_token = NULL, forked_from = ?4, start_meta = ?5,
             result = NULL, start_error = NULL, checks = NULL, mcp_servers = NULL
         WHERE id = ?1",
        params![session_id, requested_ms, at, forked_from, start_meta],
    )?;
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
        params![session_id, at, crate::PAUSED_BY_USER],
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
    conn.execute(
        "UPDATE approved_recall_memories
         SET status = 'invalidated', status_reason = 'source_deleted', updated_at = ?2
         WHERE source_session_id = ?1 AND status <> 'invalidated'",
        params![session_id, at],
    )?;
    Ok(())
}

pub(crate) fn purge_session_batch_on_conn(
    conn: &Connection,
    session_id: &str,
    cap: usize,
    now_ms: i64,
) -> Result<(usize, bool), DbError> {
    let indexed = conn.execute(
        "DELETE FROM item_search
         WHERE rowid IN (SELECT rowid FROM item_search WHERE session_id = ?1 LIMIT ?2)",
        params![session_id, cap as i64],
    )?;
    if indexed > 0 {
        return Ok((indexed, false));
    }
    let mut stmt = conn.prepare(
        "DELETE FROM items
         WHERE rowid IN (SELECT rowid FROM items WHERE session_id = ?1 LIMIT ?2)
         RETURNING id",
    )?;
    let deleted_ids = stmt
        .query_map(params![session_id, cap as i64], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let deleted = deleted_ids.len();
    for item_id in &deleted_ids {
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

#[cfg(test)]
mod tests {
    use super::{hide_deleted_session_on_conn, purge_session_batch_on_conn};
    use crate::migrate::{DbError, DeskDb};
    use crate::test_support::migrations_dir;
    use crate::write_sessions::TurnOrigin;
    use crate::write_usage::{CodexCumulativeContext, RecordTurnUsageInput};
    use serde_json::json;

    #[test]
    fn worktree_sweep_leaves_deleted_conversations_alone() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO sessions
                     (id, project_id, role, started_by, purpose, work_key, scope, provider,
                      autonomy, status, cwd, worktree_path, worktree_origin, archived_at,
                      created_at, updated_at)
                 VALUES ('s-gone', 'p-1', 'worker', 'user', 'purpose', 'key', 'write',
                         'never-seen-provider', 'standard', 'archived', '/tmp/wt-gone',
                         '/tmp/wt-gone', 'desk_created', '2026-01-01T00:00:00Z',
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )?;
            Ok(())
        })
        .expect("seed archived conversation");

        db.delete_session("s-gone", |_| None)
            .expect("delete conversation");

        assert!(
            !db.begin_worktree_retirement_sweep("9999-01-01T00:00:00Z")
                .expect("sweep")
        );
        assert!(
            db.list_pending_worktree_retirements(10)
                .expect("pending")
                .is_empty()
        );
    }

    #[test]
    fn deleted_conversation_leaves_no_usage_limit_resume_behind() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO sessions
                     (id, project_id, role, started_by, purpose, work_key, scope, provider,
                      autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-gone', 'p-1', 'worker', 'user', 'purpose', 'key', 'write',
                         'never-seen-provider', 'standard', 'idle', '/tmp/s-gone',
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO session_limit_resumes
                     (session_id, failed_turn_id, resume_at, estop_epoch, provider, model,
                      resolved_account_id, auth_generation, provenance)
                 VALUES ('s-gone', 't-1', '2026-01-01T00:00:00Z', 0, 'never-seen-provider',
                         'model', 'account', 0, 'provenance');",
            )?;
            Ok(())
        })
        .expect("seed scheduled resume");
        let refused = db
            .delete_session("s-gone", |_| None)
            .expect_err("a scheduled resume holds the delete");
        assert!(matches!(
            refused,
            DbError::Conflict {
                code: "session_has_scheduled_resume",
                ..
            }
        ));
        assert!(
            db.next_limit_resume_except(&[])
                .expect("scheduled")
                .is_some()
        );

        db.with_conn(|conn| hide_deleted_session_on_conn(conn, "s-gone", 1_767_225_600_000))
            .expect("hide a restored conversation again");

        assert_eq!(db.next_limit_resume_except(&[]).expect("next resume"), None);
        db.set_estop(true).expect("emergency stop");
    }

    #[test]
    fn deleted_work_conversation_leaves_nothing_in_the_task_view() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO sessions
                     (id, project_id, role, parent_session_id, started_by, purpose, work_key,
                      scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES
                     ('s-pm', 'p-1', 'pm', NULL, 'user', 'purpose', 'key-pm', 'write',
                      'never-seen-provider', 'standard', 'idle', '/tmp/s-pm',
                      '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('s-task', 'p-1', 'worker', 's-pm', 'user', 'work_task', 'key-task', 'write',
                      'never-seen-provider', 'standard', 'idle', '/tmp/s-task',
                      '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO threads (session_id, id, created_at)
                     VALUES ('s-task', 'main', '2026-01-01T00:00:00Z');
                 INSERT INTO turns (session_id, id, thread_id, status, started_at)
                     VALUES ('s-task', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z');
                 INSERT INTO items
                     (session_id, id, thread_id, turn_id, position, kind, status, data, created_at,
                      updated_at)
                 VALUES
                     ('s-task', 'ask', 'main', 'turn-1', 0, 'user_message', 'completed',
                      '{\"input\":{\"origin\":\"owner\",\"text\":\"SAID\"}}',
                      '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('s-task', 'reply', 'main', 'turn-1', 1, 'assistant_message', 'completed',
                      '{\"text\":\"REPLIED\"}',
                      '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO pm_swarm_notes
                     (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at,
                      created_at, updated_at)
                 VALUES ('note-1', 'p-1', 'plan', '{}', 'plan-1', 'sha', '2026-01-01T00:00:00Z',
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO pm_swarm_slices
                     (slice_id, project_id, mode, state, provenance, declared_owned_paths_json,
                      plan_id, plan_sha, authorized_estop_epoch, request_id, pinned_provider,
                      pinned_model, executor, completion_kind, parent_session_id, session_id,
                      outbox_json, created_at, updated_at)
                 VALUES ('task-1', 'p-1', 'single', 'withdrawn', 'user', '[]', 'plan-1', 'sha', 0,
                         'plan-1:a', 'claude', 'm', 'desk_session', 'human_approval', 's-pm',
                         's-task', '[{\"key\":\"k-1\",\"text\":\"WAITING\"}]', '2026-01-01T00:00:00Z',
                         '2026-01-01T00:00:00Z');",
            )?;
            Ok(())
        })
        .expect("seed finished work task");
        let before = db.pm_work_session_notes("s-task").expect("notes before");
        assert_eq!(before.last_text.as_deref(), Some("REPLIED"));
        let shown = db.list_pm_work_tasks("s-pm").expect("tasks before");
        assert!(shown[0].turn.is_some() && shown[0].owner_message.is_some());
        assert_eq!(shown[0].outbox.len(), 1);

        db.delete_session("s-task", |_| None)
            .expect("delete work conversation");

        let late = json!({ "text": "late" });
        let writes = [
            db.enqueue_session_message("s-task", &late, None, None)
                .map(drop),
            db.update_session("s-task", &json!({ "title": "late" }))
                .map(drop),
            db.append_session_turn_message("s-task", "interrupt", &late, TurnOrigin::Owner)
                .map(drop),
        ];
        for write in writes {
            assert!(
                matches!(
                    write,
                    Err(DbError::NotFound {
                        code: "session_not_found",
                        ..
                    })
                ),
                "{write:?}"
            );
        }
        assert!(
            db.session_owner_messages("s-task")
                .expect("owner messages")
                .is_empty()
        );
        assert_eq!(
            db.pm_work_session_notes("s-task").expect("notes after"),
            Default::default()
        );
        let shown = db.list_pm_work_tasks("s-pm").expect("tasks after");
        assert!(shown[0].turn.is_none() && shown[0].owner_message.is_none());
        let waiting: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM pm_swarm_slices \
                     WHERE outbox_json IS NOT NULL OR request_json IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count waiting messages");
        assert_eq!(waiting, 0);
        assert_eq!(db.list_pm_work_parents().expect("parents"), ["s-pm"]);

        db.delete_session("s-pm", |_| None)
            .expect("delete the PM conversation");

        assert!(db.list_pm_work_parents().expect("parents").is_empty());
    }

    #[test]
    fn accepted_delete_leaves_the_search_index_to_bounded_background_batches() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO sessions
                     (id, role, started_by, purpose, work_key, scope, provider, autonomy, status,
                      cwd, created_at, updated_at)
                 VALUES ('s-long', 'worker', 'user', 'purpose', 'key', 'write',
                         'never-seen-provider', 'standard', 'idle', '/tmp',
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO threads (session_id, id, created_at)
                 VALUES ('s-long', 'main', '2026-01-01T00:00:00Z');
                 INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-long', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z');
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 120)
                 INSERT INTO items
                     (session_id, id, thread_id, turn_id, position, kind, status, data,
                      created_at, updated_at)
                 SELECT 's-long', 'item-' || i, 'main', 'turn-1', i, 'message', 'completed',
                        '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n;
                 INSERT INTO item_search (session_id, item_id, text)
                 SELECT session_id, id, 'BODY' FROM items WHERE session_id = 's-long';",
            )?;
            Ok(())
        })
        .expect("seed long conversation");
        db.delete_session("s-long", |_| None)
            .expect("delete conversation");

        let remaining = |table: &str| -> i64 {
            db.with_conn(|conn| {
                Ok(conn.query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE session_id = 's-long'"),
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count rows")
        };
        assert_eq!(remaining("item_search"), 120);
        let mut left = remaining("item_search") + remaining("items");
        for _ in 0..20 {
            let (_, finished) = db
                .try_run_session_purge_batch("s-long", 50)
                .expect("purge batch")
                .expect("database free");
            let now = remaining("item_search") + remaining("items");
            assert!(left - now <= 50, "{left} -> {now}");
            left = now;
            if finished {
                break;
            }
        }
        assert_eq!(left, 0);
        assert!(db.pending_session_purges().expect("pending").is_empty());
    }

    #[test]
    fn deleted_conversation_leaves_none_of_its_flags_behind() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO completion_check_chains
                     (id, project_id, session_id, origin_turn_id, state, commands_hash,
                      estop_epoch, origin_elevation_grant, origin_autonomy, created_at,
                      updated_at)
                 VALUES
                     ('chain-gone', 'p-1', 's-gone', 't-1', 'check_pending', 'hash', 0, 'owner',
                      'full', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('chain-kept', 'p-1', 's-gone2', 't-1', 'check_pending', 'hash', 0, 'owner',
                      'full', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )?;
            Ok(())
        })
        .expect("seed completion checks");
        let gone = [
            "session_resume_account:s-gone",
            "session_resume_anchor:s-gone",
            "session_account_reseed:s-gone",
            "session_compact_counts:s-gone",
            "session_material_started:s-gone",
            "last_turn_prov:s-gone",
            "work_items_compact_pending:s-gone",
            "session_login:s-gone:never-seen-provider",
            "home_bound_turn:s-gone:turn-1",
            "queued_turn_prov:s-gone:turn-1",
            "turn_sender:s-gone:turn-1",
            "bot_turn_login:s-gone:turn-1",
            "completion_check_meta:chain-gone",
        ];
        let until_purge = ["codex_cum:s-gone:thread-1"];
        let kept = [
            "estop",
            "session_worktree_identity:s-gone",
            "session_resume_account:s-gone2",
            "session_login:s-gone2:never-seen-provider",
            "session_login:s-gone:kept:never-seen-provider",
            "turn_sender:s-gone:kept:turn-1",
            "completion_check_meta:chain-kept",
        ];
        let write = |keys: &[&str]| {
            db.with_conn(|conn| {
                for key in keys {
                    conn.execute(
                        "INSERT OR REPLACE INTO desk_flags (key, value, updated_at)
                         VALUES (?1, '1', 1)",
                        [key],
                    )?;
                }
                Ok(())
            })
            .expect("write flags");
        };
        let present = |key: &str| {
            db.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = ?1)",
                    [key],
                    |row| row.get::<_, bool>(0),
                )?)
            })
            .expect("read flag")
        };
        write(&gone);
        write(&until_purge);
        write(&kept);

        db.with_conn(|conn| hide_deleted_session_on_conn(conn, "s-gone", 1_767_225_600_000))
            .expect("delete conversation");

        for key in gone {
            assert!(!present(key), "{key} outlived the delete");
        }
        for key in until_purge.into_iter().chain(kept) {
            assert!(present(key), "{key} did not survive the delete");
        }

        write(&gone);
        db.with_conn(|conn| purge_session_batch_on_conn(conn, "s-gone", 10, 1))
            .expect("finish the background purge");

        for key in gone.into_iter().chain(until_purge) {
            assert!(!present(key), "{key} outlived the purge");
        }
        for key in kept {
            assert!(present(key), "{key} was taken by the purge");
        }
    }

    #[test]
    fn turn_stopped_before_the_delete_is_not_counted_twice() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
        let record = |turn_id: &str, input_tokens, output_tokens, ts: &str, is_resumed| {
            db.record_turn_usage_and_limits(
                Some(RecordTurnUsageInput {
                    session_id: "s-gone".to_string(),
                    turn_id: turn_id.to_string(),
                    thread_id: "main".to_string(),
                    provider: "never-seen-provider".to_string(),
                    model: "model".to_string(),
                    role: "agent".to_string(),
                    source: "user".to_string(),
                    input_tokens,
                    output_tokens,
                    ts: Some(ts.to_string()),
                    ..Default::default()
                }),
                Some(CodexCumulativeContext {
                    codex_thread_id: "thread-1".to_string(),
                    is_resumed,
                    is_cumulative: true,
                }),
                Vec::new(),
            )
            .expect("record usage");
        };
        record("t-1", 100, 20, "2026-01-01T00:00:00Z", false);
        record("t-2", 160, 45, "2026-01-01T00:01:00Z", true);

        db.with_conn(|conn| hide_deleted_session_on_conn(conn, "s-gone", 1_767_225_600_000))
            .expect("delete conversation");
        record("t-3", 200, 60, "2026-01-01T00:02:00Z", true);

        let totals = db.usage_session("s-gone").expect("usage").totals;
        assert_eq!((totals.input_tokens, totals.output_tokens), (200, 60));
    }

    #[test]
    fn purging_session_deletes_owned_item_tool_output_blobs_and_preserves_shared_or_other_owners() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open desk db");
        let (gone_blob_id, shared_blob_id, keep_blob_id) = db
            .with_conn(|conn| {
                conn.execute_batch(
                    "INSERT INTO sessions
                         (id, role, started_by, purpose, work_key, scope, provider, autonomy, status,
                          cwd, created_at, updated_at)
                     VALUES
                         ('s-blob-gone', 'worker', 'user', 'purpose', 'key-1', 'write',
                          'never-seen-provider', 'standard', 'idle', '/tmp',
                          '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                         ('s-blob-keep', 'worker', 'user', 'purpose', 'key-2', 'write',
                          'never-seen-provider', 'standard', 'idle', '/tmp',
                          '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                     INSERT INTO threads (session_id, id, created_at)
                     VALUES
                         ('s-blob-gone', 'main', '2026-01-01T00:00:00Z'),
                         ('s-blob-keep', 'main', '2026-01-01T00:00:00Z');
                     INSERT INTO turns (session_id, id, thread_id, status, started_at)
                     VALUES
                         ('s-blob-gone', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z'),
                         ('s-blob-keep', 'turn-1', 'main', 'completed', '2026-01-01T00:00:00Z');
                     INSERT INTO items
                         (session_id, id, thread_id, turn_id, position, kind, status, data,
                          created_at, updated_at)
                     VALUES
                         ('s-blob-gone', 'item-only', 'main', 'turn-1', 1, 'tool_call', 'completed',
                          '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                         ('s-blob-gone', 'item-shared', 'main', 'turn-1', 2, 'tool_call', 'completed',
                          '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                         ('s-blob-keep', 'item-shared', 'main', 'turn-1', 1, 'tool_call', 'completed',
                          '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                         ('s-blob-keep', 'item-keep', 'main', 'turn-1', 2, 'tool_call', 'completed',
                          '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
                )?;
                let gone = crate::history_paging::store_tool_output_blob_on_conn(
                    conn,
                    "item",
                    "item-only",
                    "only output",
                )?;
                let shared = crate::history_paging::store_tool_output_blob_on_conn(
                    conn,
                    "item",
                    "item-shared",
                    "shared output",
                )?;
                let keep = crate::history_paging::store_tool_output_blob_on_conn(
                    conn,
                    "item",
                    "item-keep",
                    "keep output",
                )?;
                Ok((gone.blob_id, shared.blob_id, keep.blob_id))
            })
            .expect("seed item blobs");

        db.delete_session("s-blob-gone", |_| None)
            .expect("delete session");
        let (_, finished) = db
            .try_run_session_purge_batch("s-blob-gone", 50)
            .expect("purge batch")
            .expect("database free");
        assert!(finished);

        assert!(db.get_tool_output_blob(&gone_blob_id).is_err());
        assert!(db.get_tool_output_blob(&shared_blob_id).is_ok());
        assert!(db.get_tool_output_blob(&keep_blob_id).is_ok());
    }
}
