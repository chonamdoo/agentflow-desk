use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

use crate::migrate::DeskDb;
use crate::turn_results::{TurnNoticeInput, record_turn_notice_on_tx};
use crate::write_usage::UsageStage;
use af_desk_db_core::models::TURN_STOP_REASON_POLICY_STOP;
use af_desk_db_core::{DbError, now_iso, with_write_tx};
use af_desk_db_sessions::pm_swarm::work::{
    pause_spent_team_on_conn, renew_spent_plan_team_on_conn,
};

pub use af_desk_db_core::team_budget::*;

pub const TEAM_SLOT_FULL: &str = "team_slot_full";
const TEAM_SLOT_FULL_MESSAGE: &str = "도는 팀이 정한 수만큼 있어요. 자리가 나면 이어 해요.";
const WARNING_MESSAGE: &str = "이 팀이 정한 양의 80%를 썼어요.";
const OLD_THREAD_MESSAGE: &str = "옛 대화라 실제보다 많게 셌을 수 있어요.";

const OWNER_TURN_SQL: &str = "EXISTS(SELECT 1 FROM items i WHERE i.session_id = t.session_id \
     AND i.turn_id = t.id AND i.kind = 'user_message' \
     AND json_extract(i.data, '$.input.origin') = 'owner')";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamSlot {
    Free,
    Full,
}

fn counts_an_old_thread_on_conn(conn: &Connection, team_key: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM usage_ledger u JOIN desk_flags f \
           ON substr(f.key, 1, length('codex_cum:' || u.session_id || ':')) \
              = 'codex_cum:' || u.session_id || ':' \
         WHERE u.team_key = ?1 AND json_valid(f.value) \
           AND json_extract(f.value, '$.baseline') = 'missing' \
           AND json_extract(f.value, '$.missingTurnId') = u.turn_id)",
        [team_key],
        |r| r.get(0),
    )?)
}

pub fn check_team_budget_on_tx(
    tx: &Connection,
    session_id: &str,
    ledger_turn_id: &str,
    stage: UsageStage,
) -> Result<(), DbError> {
    let Some(team_key) = recorded_team_key_on_conn(tx, session_id, ledger_turn_id)? else {
        return Ok(());
    };
    let used_tokens = team_tokens_on_conn(tx, &team_key)?;
    if used_tokens < TEAM_LIMIT_TOKENS / 100 * TEAM_WARNING_PERCENT {
        return Ok(());
    }
    let turn_id = ledger_turn_id
        .split_once(':')
        .map_or(ledger_turn_id, |(turn_id, _)| turn_id);
    let is_over_counted = counts_an_old_thread_on_conn(tx, &team_key)?;
    let tell = |code: &str, text: &str| {
        let message = if is_over_counted {
            format!("{text} {OLD_THREAD_MESSAGE}")
        } else {
            text.to_string()
        };
        let mut data = json!({ "usedTokens": used_tokens, "limitTokens": TEAM_LIMIT_TOKENS });
        if is_over_counted {
            data["baseline"] = json!("missing");
        }
        record_turn_notice_on_tx(
            tx,
            &TurnNoticeInput {
                session_id,
                turn_id,
                thread_id: None,
                level: "warning",
                code,
                message: &message,
                data: Some(data),
            },
        )
    };
    if claim_team_warning_on_conn(tx, &team_key)? {
        tell(TEAM_BUDGET_WARNING, WARNING_MESSAGE)?;
    }
    if used_tokens < TEAM_LIMIT_TOKENS {
        return Ok(());
    }
    if claim_team_stop_notice_on_conn(tx, &team_key)? {
        tell(TEAM_BUDGET_SPENT, TEAM_BUDGET_SPENT_MESSAGE)?;
    }
    let finished_turn = (stage != UsageStage::Running).then_some(turn_id);
    mark_open_turns_on_tx(tx, &team_key, finished_turn)?;
    pause_spent_team_on_conn(tx, &team_key)?;
    Ok(())
}

pub(crate) fn pause_if_spent_on_conn(tx: &Connection, session_id: &str) -> Result<bool, DbError> {
    if let Some(key) = current_team_key_on_conn(tx, session_id)?
        && is_key_spent_on_conn(tx, &key)?
    {
        pause_spent_team_on_conn(tx, &key)?;
        return Ok(true);
    }
    Ok(false)
}

fn mark_open_turns_on_tx(
    tx: &Connection,
    team_key: &str,
    finished_turn: Option<&str>,
) -> Result<(), DbError> {
    let error = json!({ "code": TEAM_BUDGET_SPENT, "message": TEAM_BUDGET_SPENT_MESSAGE });
    tx.execute(
        "UPDATE turns SET stop_reason = ?2, error = ?3 \
         WHERE status IN ('running', 'starting') AND stop_reason IS NULL \
           AND (?4 IS NULL OR id <> ?4) \
           AND team_key = ?1",
        params![
            team_key,
            TURN_STOP_REASON_POLICY_STOP,
            error.to_string(),
            finished_turn
        ],
    )?;
    Ok(())
}

pub(crate) fn renew_team_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    if task_team_key_on_conn(conn, session_id)?.is_some() {
        renew_spent_plan_team_on_conn(conn, session_id)?;
        return Ok(());
    }
    end_session_team_period_on_conn(conn, session_id)
}

pub(crate) fn renew_team_to_continue_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    if task_team_key_on_conn(conn, session_id)?.is_some() {
        renew_spent_plan_team_on_conn(conn, session_id)?;
        return Ok(());
    }
    if current_team_key_on_conn(conn, session_id)?.is_some()
        || continues_cut_team_on_conn(conn, session_id, None)?
    {
        start_session_team_period_on_conn(conn, session_id)?;
    }
    Ok(())
}

fn renew_team_for_owner_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<(), DbError> {
    let is_owner_turn: bool = conn.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM turns t \
             WHERE t.session_id = ?1 AND t.id = ?2 AND {OWNER_TURN_SQL})"
        ),
        params![session_id, turn_id],
        |r| r.get(0),
    )?;
    if is_owner_turn {
        renew_team_on_conn(conn, session_id)?;
    }
    Ok(())
}

pub(crate) fn renew_team_for_started_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<(), DbError> {
    if previous_turn_was_cut_by_restart_on_conn(conn, session_id, Some(turn_id))? {
        return Ok(());
    }
    renew_team_for_owner_turn_on_conn(conn, session_id, turn_id)
}

fn person_waits_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM turns t WHERE t.session_id = ?1 \
               AND t.status = 'queued' AND t.held_state IS NULL AND t.delivery_state IS NULL AND {OWNER_TURN_SQL}) \
             OR EXISTS(SELECT 1 FROM queued_messages m WHERE m.session_id = ?1 \
               AND m.held_state IS NULL AND m.delivery_state IS NULL AND COALESCE(\
                   (SELECT value FROM desk_flags \
                    WHERE key = 'queued_turn_prov:' || m.session_id || ':' || m.id), \
                   (SELECT value FROM desk_flags \
                    WHERE key = 'turn_sender:' || m.session_id || ':' || m.id)) LIKE '%:1')"
        ),
        [session_id],
        |r| r.get(0),
    )?)
}

pub(crate) fn holds_back_line_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(is_team_spent_on_conn(conn, session_id)? && !person_waits_on_conn(conn, session_id)?)
}

pub(crate) fn is_running_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
         AND status IN ('running', 'starting'))",
        [session_id],
        |r| r.get(0),
    )?)
}

pub(crate) fn is_running_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND id = ?2 \
         AND status IN ('running', 'starting'))",
        params![session_id, turn_id],
        |r| r.get(0),
    )?)
}

pub(crate) fn is_idle_and_spent_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(!is_running_on_conn(conn, session_id)? && is_team_spent_on_conn(conn, session_id)?)
}

pub(crate) fn is_stopping_at_limit_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
         AND status IN ('running', 'starting') AND stop_reason = ?2 AND json_valid(error) \
         AND json_extract(error, '$.code') = ?3)",
        params![session_id, TURN_STOP_REASON_POLICY_STOP, TEAM_BUDGET_SPENT],
        |r| r.get(0),
    )?)
}

fn continues_team_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: Option<&str>,
    before_turn: Option<&str>,
) -> Result<bool, DbError> {
    if let Some(turn_id) = turn_id {
        let (wakes_pm, is_owner_turn): (bool, bool) = conn.query_row(
            &format!(
                "SELECT COALESCE(t.kind, '') = ?3, {OWNER_TURN_SQL} \
                 FROM turns t WHERE t.session_id = ?1 AND t.id = ?2"
            ),
            params![session_id, turn_id, crate::pm_wake::PM_WAKE_TURN_KIND],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let keeps_its_team = !is_owner_turn
            || previous_turn_was_cut_by_restart_on_conn(conn, session_id, before_turn)?;
        if wakes_pm || !keeps_its_team {
            return Ok(false);
        }
    }
    continues_cut_team_on_conn(conn, session_id, before_turn)
}

pub(crate) fn pin_started_turn_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id: &str,
) -> Result<(), DbError> {
    let continues_provider =
        continues_team_on_conn(conn, session_id, Some(turn_id), Some(turn_id))?;
    pin_turn_team_on_conn(conn, session_id, turn_id, continues_provider)
}

fn running_team_turns_on_conn(conn: &Connection) -> Result<usize, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT session_id, id FROM turns WHERE status IN ('running', 'starting')",
    )?;
    let running = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut teams = 0;
    for (session_id, turn_id) in running {
        if has_teammate_on_conn(conn, &session_id, &turn_id)?
            || continues_team_on_conn(conn, &session_id, Some(&turn_id), Some(&turn_id))?
        {
            teams += 1;
        }
    }
    Ok(teams)
}

pub(crate) fn team_slot_on_conn(
    conn: &Connection,
    session_id: &str,
    next_turn: Option<&str>,
    limit: usize,
) -> Result<TeamSlot, DbError> {
    if continues_team_on_conn(conn, session_id, next_turn, None)?
        && running_team_turns_on_conn(conn)? >= limit
    {
        Ok(TeamSlot::Full)
    } else {
        Ok(TeamSlot::Free)
    }
}

pub(crate) fn require_team_slot_on_conn(
    conn: &Connection,
    session_id: &str,
    limit: usize,
) -> Result<(), DbError> {
    match team_slot_on_conn(conn, session_id, None, limit)? {
        TeamSlot::Free => Ok(()),
        TeamSlot::Full => Err(DbError::Conflict {
            code: TEAM_SLOT_FULL,
            message: TEAM_SLOT_FULL_MESSAGE.to_string(),
        }),
    }
}

pub(crate) fn refuse_spent_team_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    if is_team_spent_on_conn(conn, session_id)? {
        return Err(DbError::Conflict {
            code: TEAM_BUDGET_SPENT,
            message: TEAM_BUDGET_SPENT_MESSAGE.to_string(),
        });
    }
    Ok(())
}

impl DeskDb {
    pub(crate) fn team_turn_limit(&self) -> usize {
        let settings = self.data_dir().map(crate::settings::read_settings_json);
        crate::settings::read_team_turn_limit(settings.as_ref().unwrap_or(&serde_json::Value::Null))
    }

    pub fn is_turn_stopped_by_team_budget(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT stop_reason = ?3 AND json_valid(error) \
                     AND json_extract(error, '$.code') = ?4 \
                     FROM turns WHERE session_id = ?1 AND id = ?2",
                    params![
                        session_id,
                        turn_id,
                        TURN_STOP_REASON_POLICY_STOP,
                        TEAM_BUDGET_SPENT
                    ],
                    |r| r.get::<_, Option<bool>>(0),
                )
                .optional()?
                .flatten()
                .unwrap_or(false))
        })
    }

    pub fn waits_since_team_was_renewed(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            if crate::write_sessions::mid_turn::has_unsure(conn, session_id)? {
                return Ok(false);
            }
            let plan_team: Option<(String, String)> = conn
                .query_row(
                    "SELECT plan_id, team_key FROM pm_swarm_slices \
                     WHERE session_id = ?1 AND plan_id IS NOT NULL AND team_key IS NOT NULL \
                       AND EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
                           AND status = 'queued' AND held_state IS NULL AND delivery_state IS NULL \
                           AND COALESCE(kind, '') <> ?2) \
                     ORDER BY rowid DESC LIMIT 1",
                    params![
                        session_id,
                        crate::completion_checks::COMPLETION_CHECK_TURN_KIND
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match plan_team {
                Some((plan_id, key)) if key != plan_team_key(&plan_id) => Ok(
                    !is_key_spent_on_conn(conn, &key)? && !is_running_on_conn(conn, session_id)?,
                ),
                _ => Ok(false),
            }
        })
    }

    pub fn is_turn_team_spent(&self, session_id: &str, turn_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| is_turn_team_spent_on_conn(conn, session_id, turn_id))
    }

    pub fn counts_tokens_before_its_team(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(has_teammate_on_conn(conn, session_id, turn_id)?
                && used_tokens_outside_a_team_on_conn(conn, session_id, turn_id)?)
        })
    }

    pub fn is_team_spent(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| is_team_spent_on_conn(conn, session_id))
    }

    pub fn person_waits(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| person_waits_on_conn(conn, session_id))
    }

    pub fn pause_spent_team(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| with_write_tx(conn, |tx| pause_if_spent_on_conn(tx, session_id)))
    }

    pub fn team_slot(&self, session_id: &str) -> Result<TeamSlot, DbError> {
        let limit = self.team_turn_limit();
        self.with_conn(|conn| team_slot_on_conn(conn, session_id, None, limit))
    }

    pub fn waits_for_team_slot(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| self.waits_for_team_slot_on_conn(conn, session_id))
    }

    pub fn waits_for_team_slot_on_conn(
        &self,
        conn: &Connection,
        session_id: &str,
    ) -> Result<bool, DbError> {
        let limit = self.team_turn_limit();
        if holds_back_line_on_conn(conn, session_id)? {
            return Ok(false);
        }
        let next_turn: Option<(String, bool)> = conn
            .query_row(
                "SELECT id, COALESCE(kind, '') = ?3 FROM turns WHERE session_id = ?1 \
                       AND status = 'queued' AND held_state IS NULL AND delivery_state IS NULL AND COALESCE(kind, '') <> ?2 \
                     ORDER BY started_at, rowid LIMIT 1",
                params![
                    session_id,
                    crate::completion_checks::COMPLETION_CHECK_TURN_KIND,
                    crate::pm_wake::PM_WAKE_TURN_KIND
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((turn_id, false)) = next_turn {
            let session = crate::read::get_session_on_conn(conn, session_id)?;
            if session.status == "stopped"
                || crate::session_todos::is_session_or_project_archived_on_conn(conn, &session)?
                || !crate::held_queue::has_runnable_queued_turn_on_conn(conn, session_id)?
                || !crate::restart_continue::lets_line_start_on_conn(conn, session_id)?
            {
                return Ok(false);
            }
            return Ok(
                team_slot_on_conn(conn, session_id, Some(&turn_id), limit)? == TeamSlot::Full
            );
        }
        let waits_to_continue: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM session_restart_continues \
                     WHERE session_id = ?1 AND state = 'pending') \
                 OR EXISTS(SELECT 1 FROM session_limit_resumes \
                     WHERE session_id = ?1 AND resume_at <= ?2)",
            params![session_id, now_iso()],
            |r| r.get(0),
        )?;
        Ok(
            waits_to_continue
                && team_slot_on_conn(conn, session_id, None, limit)? == TeamSlot::Full,
        )
    }
}
