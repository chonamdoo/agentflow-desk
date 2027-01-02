use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

mod board;
use crate::migrate::{DbError, DeskDb};
use crate::models::serialize_session_record_value;
use crate::read::get_session_on_conn;
use crate::restart_cut::CUT_BY_RESTART_SQL;
use crate::write::{append_event_on_conn, new_uuid, now_iso, set_policy_flag_on_tx};
pub(crate) use board::retire_board_wakes;
pub use board::{BoardNotice, BoardWake, BoardWakes, ReconciledBoard};

pub const PM_WAKE_TURN_KIND: &str = "pm_wake";
pub const PM_WAKE_NOT_NOW: &str = "pm_wake_not_now";
pub const MAX_PM_WAKES: i64 = 6;
pub const MAX_PENDING_WAKE_KEYS: usize = 256;
pub const PM_PENDING_WAKE_COUNT_FIELD: &str = "pmPendingWakeCount";
const UNOBSERVED: &str = "unobserved";
const PM_PENDING_WAKE_KEYS_PREFIX: &str = "pm_pending_wake_keys:";
const PM_BOARD_WAKE_BASELINE_PREFIX: &str = "pm_board_wake_baseline:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmWakeReadiness {
    Ready,
    Capped,
    Blocked,
}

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
     AND status <> 'cancelled' AND json_extract(data, '$.input.origin') = 'owner' \
     AND NOT EXISTS(SELECT 1 FROM turns t WHERE t.session_id = ?1 \
         AND t.id = items.turn_id AND t.status = 'queued') \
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

fn pm_pending_wake_flag_key(session_id: &str) -> String {
    format!("{PM_PENDING_WAKE_KEYS_PREFIX}{session_id}")
}

fn pm_wake_count_on_conn(conn: &Connection, session_id: &str) -> Result<i64, DbError> {
    Ok(conn.query_row(
        &format!(
            "SELECT COUNT(*) FROM turns WHERE session_id = ?1 AND kind = ?2 \
             AND started_at > {OWNER_SPOKE_AT_SQL}"
        ),
        params![session_id, PM_WAKE_TURN_KIND],
        |r| r.get(0),
    )?)
}

fn read_pending_wake_keys_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Vec<String>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [pm_pending_wake_flag_key(session_id)],
            |r| r.get(0),
        )
        .optional()?;
    Ok(seen_keys(raw.as_deref()))
}

fn pm_board_wake_baseline_key(project_id: &str) -> String {
    format!("{PM_BOARD_WAKE_BASELINE_PREFIX}{project_id}")
}

pub(crate) fn set_pm_board_wake_baseline_on_conn(
    tx: &Connection,
    project_id: &str,
) -> Result<(), DbError> {
    set_policy_flag_on_tx(
        tx,
        &pm_board_wake_baseline_key(project_id),
        "1",
        chrono::Utc::now().timestamp_millis(),
    )
}

fn save_pending_on_tx(tx: &Connection, session_id: &str, stored: &[String]) -> Result<(), DbError> {
    let flag_key = pm_pending_wake_flag_key(session_id);
    if stored.is_empty() {
        tx.execute("DELETE FROM desk_flags WHERE key = ?1", [flag_key])?;
    } else {
        set_policy_flag_on_tx(
            tx,
            &flag_key,
            &serde_json::to_string(&stored)?,
            chrono::Utc::now().timestamp_millis(),
        )?;
    }
    let updated = get_session_on_conn(tx, session_id)?;
    let mut value = serialize_session_record_value(&updated)?;
    enrich_session_value_pm_pending_wake_on_conn(tx, &updated, &mut value)?;
    append_event_on_conn(
        tx,
        Some(session_id),
        "session.updated",
        &json!({"session":value}),
    )?;
    Ok(())
}

fn mark_pm_wake_seen_on_tx(
    tx: &Connection,
    task_id: &str,
    keys: &[&String],
    parent_session_id: Option<&str>,
) -> Result<bool, DbError> {
    let stored = tx
        .query_row(
            "SELECT wake_seen, parent_session_id FROM pm_swarm_slices WHERE slice_id = ?1
             AND (?2 IS NULL OR parent_session_id = ?2)",
            params![task_id, parent_session_id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            },
        )
        .optional()?;
    let Some((stored, parent)) = stored else {
        return Ok(false);
    };
    let mut seen = seen_keys(stored.as_deref());
    let mut changed = stored.is_none();
    if keys.is_empty() || keys.iter().any(|k| !k.starts_with("board:")) {
        let before = seen.len();
        seen.retain(|k| k != UNOBSERVED);
        changed |= before != seen.len();
    } else if stored.is_none() {
        seen.push(UNOBSERVED.to_owned());
    }
    for key in keys {
        if !seen.contains(*key) {
            seen.push((*key).clone());
            changed = true;
        }
    }
    if changed {
        tx.execute(
            "UPDATE pm_swarm_slices SET wake_seen = ?2 WHERE slice_id = ?1",
            params![task_id, serde_json::to_string(&seen)?],
        )?;
    }
    if let Some(parent) = parent
        && !keys.is_empty()
    {
        let mut pending = read_pending_wake_keys_on_conn(tx, &parent)?;
        let before = pending.len();
        pending.retain(|key| !keys.contains(&key));
        if pending.len() != before {
            save_pending_on_tx(tx, &parent, &pending)?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn retire_session_wakes_on_tx(tx: &Connection, session_id: &str) -> Result<(), DbError> {
    tx.execute(
        "DELETE FROM pm_board_wake_claims WHERE session_id=?1",
        [session_id],
    )?;
    tx.execute(
        "DELETE FROM desk_flags WHERE key=?1",
        [pm_pending_wake_flag_key(session_id)],
    )?;
    Ok(())
}

pub(crate) fn clear_pm_pending_wake_keys_on_conn(
    tx: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    let pending = read_pending_wake_keys_on_conn(tx, session_id)?;
    let mut by_slice: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for key in pending {
        if let Some(rest) = key.strip_prefix("board:")
            && let Some((slice_id, _)) = rest.split_once(':')
            && !slice_id.is_empty()
            && slice_id != "run"
        {
            by_slice.entry(slice_id.to_string()).or_default().push(key);
        }
    }
    tx.execute(
        "DELETE FROM desk_flags WHERE key = ?1",
        [pm_pending_wake_flag_key(session_id)],
    )?;
    for (slice_id, keys) in &by_slice {
        let refs: Vec<&String> = keys.iter().collect();
        mark_pm_wake_seen_on_tx(tx, slice_id, &refs, Some(session_id))?;
    }
    Ok(())
}

pub(crate) fn pm_pending_wake_count_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<usize, DbError> {
    if pm_wake_count_on_conn(conn, session_id)? < MAX_PM_WAKES {
        return Ok(0);
    }
    Ok(read_pending_wake_keys_on_conn(conn, session_id)?.len())
}

pub(crate) fn enrich_session_value_pm_pending_wake_on_conn(
    conn: &Connection,
    session: &crate::models::SessionRecord,
    value: &mut Value,
) -> Result<(), DbError> {
    if !session.role.eq_ignore_ascii_case("pm") {
        return Ok(());
    }
    if let Some(obj) = value.as_object_mut() {
        let count = pm_pending_wake_count_on_conn(conn, &session.id)?;
        obj.insert(PM_PENDING_WAKE_COUNT_FIELD.to_string(), json!(count));
    }
    Ok(())
}

fn readiness_on_conn(
    conn: &Connection,
    session_id: &str,
    only_failures: bool,
) -> Result<PmWakeReadiness, DbError> {
    if is_archived_on_conn(conn, session_id)?
        || crate::held_queue::has_held_messages_in_session_on_conn(conn, session_id)?
        || crate::team_budget::is_team_spent_on_conn(conn, session_id)?
    {
        return Ok(PmWakeReadiness::Blocked);
    }
    let blocked: bool = conn.query_row(
        &format!(
            "SELECT {CUT_BY_RESTART_SQL} \
             OR EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
                AND status IN ('running', 'starting', 'queued') \
                AND (status <> 'queued' OR COALESCE(held_state, '') <> ?2)) \
             OR EXISTS(SELECT 1 FROM session_limit_resumes \
                WHERE session_id = ?1 AND resume_at IS NOT NULL) \
             FROM sessions WHERE id = ?1"
        ),
        params![session_id, crate::held_queue::HELD_STATE_ARCHIVED_LEFTOVER],
        |r| r.get(0),
    )?;
    if blocked {
        return Ok(PmWakeReadiness::Blocked);
    }
    if pm_wake_count_on_conn(conn, session_id)? >= MAX_PM_WAKES {
        return Ok(PmWakeReadiness::Capped);
    }
    if only_failures && has_failed_wake_on_conn(conn, session_id)? {
        return Ok(PmWakeReadiness::Blocked);
    }
    Ok(PmWakeReadiness::Ready)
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

pub(crate) fn require_ready_on_conn(
    conn: &Connection,
    session_id: &str,
    only_failures: bool,
) -> Result<(), DbError> {
    if readiness_on_conn(conn, session_id, only_failures)? == PmWakeReadiness::Ready {
        return Ok(());
    }
    Err(DbError::Conflict {
        code: PM_WAKE_NOT_NOW,
        message: "This PM conversation cannot be woken now".to_string(),
    })
}

impl DeskDb {
    pub fn is_pm_wake_ready(&self, session_id: &str, only_failures: bool) -> Result<bool, DbError> {
        Ok(self.pm_wake_readiness(session_id, only_failures)? == PmWakeReadiness::Ready)
    }

    pub fn pm_wake_readiness(
        &self,
        session_id: &str,
        only_failures: bool,
    ) -> Result<PmWakeReadiness, DbError> {
        self.with_conn(|conn| readiness_on_conn(conn, session_id, only_failures))
    }

    pub fn record_pm_pending_wake_keys(
        &self,
        session_id: &str,
        keys: &[String],
    ) -> Result<bool, DbError> {
        if keys.is_empty() {
            return Ok(false);
        }
        self.with_write_tx(|tx| {
            if readiness_on_conn(tx, session_id, false)? != PmWakeReadiness::Capped {
                return Ok(false);
            }
            let mut stored = read_pending_wake_keys_on_conn(tx, session_id)?;
            let before = stored.len();
            for key in keys {
                if stored.len() >= MAX_PENDING_WAKE_KEYS {
                    break;
                }
                if !key.is_empty() && !stored.contains(key) {
                    stored.push(key.clone());
                }
            }
            if stored.len() == before {
                return Ok(false);
            }
            save_pending_on_tx(tx, session_id, &stored)?;
            Ok(true)
        })
    }

    pub fn enrich_session_value_pm_pending_wake(
        &self,
        session_id: &str,
        value: &mut Value,
    ) -> Result<(), DbError> {
        let Some(obj) = value.as_object_mut() else {
            return Ok(());
        };
        if !obj
            .get("role")
            .and_then(Value::as_str)
            .is_some_and(|r| r.eq_ignore_ascii_case("pm"))
        {
            return Ok(());
        }
        let count = self.with_conn(|conn| pm_pending_wake_count_on_conn(conn, session_id))?;
        obj.insert(PM_PENDING_WAKE_COUNT_FIELD.to_string(), json!(count));
        Ok(())
    }

    pub fn enrich_sessions_array_pm_pending_wake(
        &self,
        sessions_value: &mut Value,
    ) -> Result<(), DbError> {
        let Some(arr) = sessions_value.as_array_mut() else {
            return Ok(());
        };
        let pm_ids: Vec<String> = arr
            .iter()
            .filter(|v| {
                v.get("role")
                    .and_then(Value::as_str)
                    .is_some_and(|r| r.eq_ignore_ascii_case("pm"))
            })
            .filter_map(|v| v.get("id").and_then(Value::as_str).map(ToString::to_string))
            .collect();
        if pm_ids.is_empty() {
            return Ok(());
        }
        let counts: BTreeMap<String, usize> = self.with_conn(|conn| {
            let mut out = BTreeMap::new();
            for id in &pm_ids {
                out.insert(id.clone(), pm_pending_wake_count_on_conn(conn, id)?);
            }
            Ok(out)
        })?;
        for entry in arr {
            let Some(obj) = entry.as_object_mut() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(count) = counts.get(id) {
                obj.insert(PM_PENDING_WAKE_COUNT_FIELD.to_string(), json!(count));
            }
        }
        Ok(())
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
                let keys = seen_keys(seen.as_deref());
                if seen.is_none() || keys.iter().any(|key| key == UNOBSERVED) {
                    state.unobserved.insert(task_id.clone());
                }
                state
                    .seen
                    .extend(keys.into_iter().filter(|k| k != UNOBSERVED));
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

    pub fn mark_pm_wake_seen(&self, marks: &[PmWakeMark]) -> Result<bool, DbError> {
        let mut by_task: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
        for mark in marks {
            by_task.entry(&mark.task_id).or_default().extend(&mark.keys);
        }
        self.with_write_tx(|tx| {
            let mut pending_changed = false;
            for (task_id, keys) in &by_task {
                pending_changed |= mark_pm_wake_seen_on_tx(tx, task_id, keys, None)?;
            }
            Ok(pending_changed)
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
        self.with_conn(|conn| pm_turn_hearing_on_conn(conn, session_id, turn_id))
    }

    pub fn record_failed_pm_wake(
        &self,
        session_id: &str,
        code: &str,
        message: &str,
    ) -> Result<bool, DbError> {
        self.with_write_tx(|tx| {
            if readiness_on_conn(tx, session_id, false)? != PmWakeReadiness::Ready {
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

fn pm_turn_hearing_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<PmTurnHearing, DbError> {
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
}
