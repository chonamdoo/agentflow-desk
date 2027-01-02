use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::restart_cut::CUT_BY_RESTART_SQL;
use crate::write::{new_uuid, now_iso};

pub const PM_WAKE_TURN_KIND: &str = "pm_wake";
pub const PM_WAKE_NOT_NOW: &str = "pm_wake_not_now";
pub const MAX_PM_WAKES: i64 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmWakeMark {
    pub task_id: String,
    pub keys: Vec<String>,
}

#[derive(Debug, Default)]
pub struct PmWakeState {
    pub seen: HashSet<String>,
    pub unobserved: HashSet<String>,
    pub stopped_by_user: HashSet<String>,
    pub pending_restart: HashSet<String>,
    pub archived: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmTurnHearing {
    Pending,
    Heard,
    Missed,
}

const OWNER_SPOKE_AT_SQL: &str = "COALESCE((SELECT created_at FROM items \
     WHERE session_id = ?1 AND kind = 'user_message' \
     AND json_extract(data, '$.input.origin') = 'owner' \
     ORDER BY position DESC LIMIT 1), '')";

fn seen_keys(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default()
}

fn is_archived_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sessions s JOIN projects p ON p.id = s.project_id \
         WHERE s.id = ?1 AND s.role = 'pm' AND s.deleted_at IS NULL \
         AND s.archived_at IS NULL AND s.status <> 'archived' AND p.archived_at IS NULL)",
        [session_id],
        |r| r.get(0),
    )?)
}

fn is_ready_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    if is_archived_on_conn(conn, session_id)?
        || crate::held_queue::has_held_messages_in_session_on_conn(conn, session_id)?
        || crate::team_budget::is_team_spent_on_conn(conn, session_id)?
    {
        return Ok(false);
    }
    let blocked: bool = conn.query_row(
        &format!(
            "SELECT {CUT_BY_RESTART_SQL} \
             OR EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
                AND status IN ('running', 'starting', 'queued') \
                AND (status <> 'queued' OR COALESCE(held_state, '') <> ?2)) \
             OR EXISTS(SELECT 1 FROM session_limit_resumes \
                WHERE session_id = ?1 AND resume_at IS NOT NULL) \
             OR (SELECT COUNT(*) FROM turns WHERE session_id = ?1 AND kind = ?3 \
                AND started_at > {OWNER_SPOKE_AT_SQL}) >= ?4 \
             FROM sessions WHERE id = ?1"
        ),
        params![
            session_id,
            crate::held_queue::HELD_STATE_ARCHIVED_LEFTOVER,
            PM_WAKE_TURN_KIND,
            MAX_PM_WAKES
        ],
        |r| r.get(0),
    )?;
    Ok(!blocked)
}

fn has_failed_wake_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM turns woken WHERE session_id = ?1 AND kind = ?2 \
             AND status = 'failed' AND started_at > {OWNER_SPOKE_AT_SQL} \
             AND NOT EXISTS(SELECT 1 FROM turns later WHERE later.session_id = ?1 \
                AND later.status = 'completed' AND later.rowid > woken.rowid))"
        ),
        [session_id, PM_WAKE_TURN_KIND],
        |r| r.get(0),
    )?)
}

pub(crate) fn require_ready_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    if is_ready_on_conn(conn, session_id)? {
        return Ok(());
    }
    Err(DbError::Conflict {
        code: PM_WAKE_NOT_NOW,
        message: "This PM conversation cannot be woken now".to_string(),
    })
}

impl DeskDb {
    pub fn is_pm_wake_ready(&self, session_id: &str, only_failures: bool) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(is_ready_on_conn(conn, session_id)?
                && !(only_failures && has_failed_wake_on_conn(conn, session_id)?))
        })
    }

    pub fn pm_wake_state(&self, session_id: &str) -> Result<PmWakeState, DbError> {
        self.with_conn(|conn| {
            let mut state = PmWakeState {
                archived: is_archived_on_conn(conn, session_id)?,
                ..PmWakeState::default()
            };
            let mut stmt = conn.prepare(
                "SELECT s.slice_id, s.wake_seen, \
                 (COALESCE((SELECT t.stop_reason FROM turns t \
                 WHERE t.session_id = s.session_id ORDER BY t.started_at DESC, t.rowid DESC \
                 LIMIT 1) IN (?2, ?3), 0) \
                 OR EXISTS(SELECT 1 FROM session_restart_continues r \
                 WHERE r.session_id = s.session_id AND r.state = 'closed' AND r.reason = ?4 \
                 AND r.cut_turn_id = (SELECT t.id FROM turns t \
                 WHERE t.session_id = s.session_id ORDER BY t.started_at DESC, t.rowid DESC \
                 LIMIT 1))), \
                 EXISTS(SELECT 1 FROM session_restart_continues r \
                 WHERE r.session_id = s.session_id AND r.state = 'pending') \
                 FROM pm_swarm_slices s WHERE s.parent_session_id = ?1",
            )?;
            let rows = stmt.query_map(
                params![
                    session_id,
                    af_desk_db_core::models::TURN_STOP_REASON_USER_STOP,
                    af_desk_db_core::models::TURN_STOP_REASON_POLICY_STOP,
                    crate::restart_continue::RestartContinueReason::Stopped.as_str()
                ],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )?;
            for row in rows {
                let (task_id, seen, stopped_by_user, pending_restart) = row?;
                if seen.is_none() {
                    state.unobserved.insert(task_id.clone());
                }
                state.seen.extend(seen_keys(seen.as_deref()));
                if stopped_by_user {
                    state.stopped_by_user.insert(task_id.clone());
                }
                if pending_restart {
                    state.pending_restart.insert(task_id);
                }
            }
            Ok(state)
        })
    }

    pub fn mark_pm_wake_seen(&self, marks: &[PmWakeMark]) -> Result<(), DbError> {
        let mut by_task: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
        for mark in marks {
            by_task.entry(&mark.task_id).or_default().extend(&mark.keys);
        }
        self.with_write_tx(|tx| {
            for (task_id, keys) in &by_task {
                let stored: Option<Option<String>> = tx
                    .query_row(
                        "SELECT wake_seen FROM pm_swarm_slices WHERE slice_id = ?1",
                        [task_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(stored) = stored else {
                    continue;
                };
                let mut seen = seen_keys(stored.as_deref());
                for key in keys {
                    if !seen.contains(key) {
                        seen.push((*key).clone());
                    }
                }
                tx.execute(
                    "UPDATE pm_swarm_slices SET wake_seen = ?2 WHERE slice_id = ?1",
                    params![task_id, serde_json::to_string(&seen)?],
                )?;
            }
            Ok(())
        })
    }

    pub fn running_turn_id(&self, session_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT id FROM turns WHERE session_id = ?1 \
                     AND status IN ('starting', 'running') \
                     ORDER BY started_at DESC, rowid DESC LIMIT 1",
                    [session_id],
                    |r| r.get(0),
                )
                .optional()?)
        })
    }

    pub fn pm_turn_hearing(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<PmTurnHearing, DbError> {
        self.with_conn(|conn| {
            let turn: Option<(String, bool, bool)> = conn
                .query_row(
                    "SELECT status, COALESCE(CASE WHEN json_valid(error) \
                     THEN json_extract(error, '$.code') END, '') = 'server_restarted', \
                     EXISTS(SELECT 1 FROM items WHERE session_id = ?1 AND turn_id = ?2 \
                        AND kind NOT IN ('user_message', 'error')) \
                     FROM turns WHERE session_id = ?1 AND id = ?2",
                    [session_id, turn_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((status, cut, answered)) = turn else {
                return Ok(PmTurnHearing::Missed);
            };
            Ok(match status.as_str() {
                _ if answered => PmTurnHearing::Heard,
                "queued" | "starting" | "running" => PmTurnHearing::Pending,
                "completed" => PmTurnHearing::Heard,
                "interrupted" if !cut => PmTurnHearing::Heard,
                _ => PmTurnHearing::Missed,
            })
        })
    }

    pub fn record_failed_pm_wake(
        &self,
        session_id: &str,
        code: &str,
        message: &str,
    ) -> Result<bool, DbError> {
        self.with_write_tx(|tx| {
            if !is_ready_on_conn(tx, session_id)? {
                return Ok(false);
            }
            let now = now_iso();
            let thread_id: String = tx.query_row(
                "SELECT COALESCE(NULLIF(TRIM(root_thread_id), ''), id) FROM sessions WHERE id = ?1",
                [session_id],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                params![session_id, thread_id, now],
            )?;
            tx.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, \
                 error, kind) VALUES (?1, ?2, ?3, 'failed', ?4, ?4, ?5, ?6)",
                params![
                    session_id,
                    new_uuid(),
                    thread_id,
                    now,
                    json!({ "code": code, "message": message }).to_string(),
                    PM_WAKE_TURN_KIND
                ],
            )?;
            Ok(true)
        })
    }
}
