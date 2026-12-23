use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::models::SessionRecord;
use crate::pm_swarm::work::{DeleteWork, delete_work_on_conn};
use crate::projection::ProjectionReader;
use crate::read::get_session_on_conn;
use crate::write::{append_event_on_conn, now_millis, with_write_tx};

const SESSION_OWNED_TABLES: [&str; 13] = [
    "events",
    "item_search",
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
    "session_limit_resumes",
];

const SESSION_BACKGROUND_TABLES: [&str; 5] = [
    "turns",
    "threads",
    "session_event_head",
    "session_account_versions",
    "approved_recall_injections",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedSession {
    pub id: String,
    pub project_id: Option<String>,
    pub worktree_path: Option<String>,
}

impl DeskDb {
    pub fn delete_session(
        &self,
        session_id: &str,
        has_open_work: impl FnOnce(DeleteWork) -> bool,
    ) -> Result<DeletedSession, DbError> {
        let now = now_millis();
        let data_dir = self.data_dir();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session = get_session_on_conn(tx, session_id)?;
                session.validate_wire_role()?;
                if has_open_work(delete_work_on_conn(tx, session_id)?) {
                    return Err(refused(
                        "session_has_open_work",
                        "PM 작업이 끝나지 않았어요. 작업 결과를 승인해 끝내야 지울 수 있어요. 그 전에는 보관할 수 있어요",
                    ));
                }
                if let Some((code, message)) = unfinished_session_reason(tx, session_id)? {
                    return Err(refused(code, message));
                }
                match run_gate(tx, data_dir, &session)? {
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
                    worktree_path: session.worktree_path,
                })
            })
        })
    }

    pub fn pending_session_purges(&self) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT owner_id FROM history_purge WHERE kind = 'session' AND done = 0",
            )?;
            let ids = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(ids)
        })
    }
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
    conn: &Connection,
    data_dir: Option<&Path>,
    session: &SessionRecord,
) -> Result<RunGate, DbError> {
    let run = session
        .af_run_compat
        .as_deref()
        .map(str::trim)
        .filter(|run| !run.is_empty());
    let Some(run) = run else {
        return Ok(if session.is_af_bound() {
            RunGate::Unverified
        } else {
            RunGate::Over
        });
    };
    let project_path = match session.project_id.as_deref() {
        Some(id) => conn
            .query_row("SELECT path FROM projects WHERE id = ?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?,
        None => None,
    };
    let runs = data_dir
        .map(|dir| ProjectionReader::for_data_dir(dir).read_run_completion_map())
        .unwrap_or_default();
    let state = runs
        .lookup(session.project_id.as_deref(), project_path.as_deref(), run)
        .and_then(|run| run.state.as_deref());
    Ok(match state {
        Some("done" | "aborted") => RunGate::Over,
        Some(_) => RunGate::Running,
        None => RunGate::Unverified,
    })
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
                 SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('queued', 'running')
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
            "SELECT EXISTS(
                 SELECT 1 FROM sessions WHERE parent_session_id = ?1 AND deleted_at IS NULL
             )",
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
        if conn.query_row(sql, [session_id], |r| r.get::<_, bool>(0))? {
            return Ok(Some((code, message)));
        }
    }
    Ok(None)
}

pub(crate) fn hide_deleted_session_on_conn(
    conn: &Connection,
    session_id: &str,
    requested_ms: i64,
) -> Result<(), DbError> {
    let at = DateTime::<Utc>::from_timestamp_millis(requested_ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339();
    conn.execute(
        "UPDATE sessions
         SET deleted_at = COALESCE(deleted_at, ?2), archived_at = COALESCE(archived_at, ?3),
             ended_at = COALESCE(ended_at, ?3), status = 'archived', updated_at = ?3,
             title = NULL, purpose = '', work_key = '', scope = '{}', progress = NULL,
             issue = NULL, resume_token = NULL, forked_from = NULL, start_meta = NULL,
             result = NULL, start_error = NULL, checks = NULL, mcp_servers = NULL
         WHERE id = ?1",
        params![session_id, requested_ms, at],
    )?;
    delete_session_rows(conn, session_id, &SESSION_OWNED_TABLES)?;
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
) -> Result<(usize, bool), DbError> {
    let deleted = conn.execute(
        "DELETE FROM items
         WHERE rowid IN (SELECT rowid FROM items WHERE session_id = ?1 LIMIT ?2)",
        params![session_id, cap as i64],
    )?;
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

#[cfg(test)]
mod tests {
    use crate::migrate::DeskDb;
    use crate::test_support::migrations_dir;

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

        db.delete_session("s-gone", |_| false)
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
}
