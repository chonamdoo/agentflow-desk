use af_desk_db_core::models::{
    SessionRecord, TURN_STOP_REASON_POLICY_STOP, TURN_STOP_REASON_SERVER_RESTART,
    TURN_STOP_REASON_USER_STOP,
};
use af_desk_db_core::{DbError, estop_epoch_on_conn, has_table, now_iso, with_write_tx};
use af_desk_db_sessions::pm_swarm::work::{
    PmWorkTask, attempts::is_prior_work_attempt_on_conn, pm_work_task_for_session_on_conn,
};
use af_desk_db_sessions::session_read::get_session_on_conn;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::completion_checks::COMPLETION_CHECK_TURN_KIND;
use crate::migrate::DeskDb;
use crate::pm_swarm::SliceState;
use crate::team_budget::holds_back_line_on_conn;

pub const MAX_STARTS: i64 = 3;
pub use af_desk_db_core::team_budget::RECOVERY_TURN_KIND;
pub const GONE_CODE: &str = "restart_continue_gone";
const WAITING_FOR_PERSON: &str = RestartContinueReason::WaitingForPerson.as_str();
const START_LIMIT: &str = RestartContinueReason::StartLimit.as_str();
const MAX_PARENT_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartContinueReason {
    WaitingForPerson,
    StartLimit,
    Stopped,
    Replaced,
    AccountChanged,
    DeviceRemoved,
    SettingOff,
    PolicyDenied,
    Budget,
    Unavailable,
}

impl RestartContinueReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WaitingForPerson => "waiting_for_person",
            Self::StartLimit => "start_limit",
            Self::Stopped => "stopped",
            Self::Replaced => "replaced",
            Self::AccountChanged => "account_changed",
            Self::DeviceRemoved => "device_removed",
            Self::SettingOff => "setting_off",
            Self::PolicyDenied => "policy_denied",
            Self::Budget => "budget",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CutWork {
    Chat,
    Pm,
    WorkTask,
    Bot,
    Automation,
    AfRun,
}

const fn continues_after_restart(work: CutWork) -> bool {
    match work {
        CutWork::Chat | CutWork::Pm | CutWork::WorkTask | CutWork::Bot | CutWork::Automation => {
            true
        }
        CutWork::AfRun => false,
    }
}

fn started_by(session: &SessionRecord) -> &str {
    session
        .started_by
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn is_pm(role: &str) -> bool {
    matches!(role, "pm" | "orchestrator")
}

fn cut_work(session: &SessionRecord, task: Option<&PmWorkTask>) -> CutWork {
    if session.is_af_bound() {
        CutWork::AfRun
    } else if task.is_some() {
        CutWork::WorkTask
    } else if is_pm(&session.role) {
        CutWork::Pm
    } else if session.automation_run_id.is_some() || started_by(session) == "automation" {
        CutWork::Automation
    } else if started_by(session) == "bot" {
        CutWork::Bot
    } else {
        CutWork::Chat
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartContinue {
    pub session_id: String,
    pub cut_turn_id: String,
    pub estop_epoch: i64,
}

#[derive(Debug)]
pub enum RestartContinueCheck {
    Ready,
    LineFirst,
    Held,
    Refused(RestartContinueReason),
    Gone,
}

pub(crate) struct CutTurn {
    session_id: String,
    turn_id: String,
    sender_device_id: Option<String>,
    never_sent: bool,
}

pub(crate) fn cut_turns_on_conn(conn: &Connection) -> Vec<CutTurn> {
    read_cut_turns(conn).unwrap_or_else(|err| {
        eprintln!("the cut turns cannot continue after the restart: {err}");
        Vec::new()
    })
}

fn read_cut_turns(conn: &Connection) -> Result<Vec<CutTurn>, DbError> {
    if !has_table(conn, "session_restart_continues")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT session_id, id, sender_device_id, status = 'queued' FROM turns \
         WHERE (status IN ('running', 'starting') AND stop_reason IS NULL \
                AND COALESCE(kind, '') NOT IN (?1, 'compact')) \
            OR (status = 'queued' AND kind = ?2 AND held_state IS NULL) \
         ORDER BY started_at ASC, rowid ASC",
    )?;
    let cut = stmt
        .query_map(
            params![COMPLETION_CHECK_TURN_KIND, RECOVERY_TURN_KIND],
            |r| {
                Ok(CutTurn {
                    session_id: r.get(0)?,
                    turn_id: r.get(1)?,
                    sender_device_id: r.get(2)?,
                    never_sent: r.get(3)?,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cut)
}

pub(crate) fn reserve_cut_turns_on_tx(tx: &Connection, cut: &[CutTurn], now: &str) {
    for turn in cut {
        if let Err(err) = in_savepoint(tx, |tx| reserve_on_tx(tx, turn, now)) {
            eprintln!(
                "{}:{} cannot continue after the restart: {err}",
                turn.session_id, turn.turn_id
            );
            if let Err(err) = in_savepoint(tx, |tx| reserve_unavailable_on_tx(tx, turn, now)) {
                eprintln!("the reason was not saved for {}: {err}", turn.session_id);
            }
        }
    }
}

fn in_savepoint(
    tx: &Connection,
    change: impl FnOnce(&Connection) -> Result<(), DbError>,
) -> Result<(), DbError> {
    tx.execute_batch("SAVEPOINT restart_continue_item")?;
    let changed = change(tx);
    if changed.is_err() {
        tx.execute_batch("ROLLBACK TO SAVEPOINT restart_continue_item")?;
    }
    tx.execute_batch("RELEASE SAVEPOINT restart_continue_item")?;
    changed
}

fn reserve_unavailable_on_tx(tx: &Connection, cut: &CutTurn, now: &str) -> Result<(), DbError> {
    tx.execute(
        "INSERT OR REPLACE INTO session_restart_continues \
         (session_id, cut_turn_id, state, reason, provider, estop_epoch, created_at) \
         SELECT id, ?2, 'pending', ?3, provider, 0, ?4 FROM sessions WHERE id = ?1",
        params![
            cut.session_id,
            cut.turn_id,
            RestartContinueReason::Unavailable.as_str(),
            now
        ],
    )?;
    Ok(())
}

fn reserve_on_tx(tx: &Connection, cut: &CutTurn, now: &str) -> Result<(), DbError> {
    let session = match get_session_on_conn(tx, &cut.session_id) {
        Ok(session) => session,
        Err(DbError::NotFound { .. }) => return Ok(()),
        Err(err) => return Err(err),
    };
    let earlier: Option<(i64, Option<String>)> = tx
        .query_row(
            "SELECT starts, sender_device_id FROM session_restart_continues \
             WHERE session_id = ?1 AND turn_id = ?2",
            params![cut.session_id, cut.turn_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    tx.execute(
        "DELETE FROM session_restart_continues WHERE session_id = ?1",
        [&cut.session_id],
    )?;
    let task = pm_work_task_for_session_on_conn(tx, &cut.session_id)?;
    if !continues_after_restart(cut_work(&session, task.as_ref()))
        || crate::session_todos::is_session_or_project_archived_on_conn(tx, &session)?
    {
        return Ok(());
    }
    let (starts, earlier_device) = earlier.unwrap_or_default();
    let reason = if waited_for_person_on_conn(tx, cut)? {
        Some(RestartContinueReason::WaitingForPerson)
    } else if starts >= MAX_STARTS {
        Some(RestartContinueReason::StartLimit)
    } else {
        None
    };
    tx.execute(
        "INSERT INTO session_restart_continues \
         (session_id, cut_turn_id, turn_id, state, starts, provider, account_id, \
          sender_device_id, estop_epoch, created_at, reason) \
         VALUES (?1, ?2, ?3, 'pending', ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            cut.session_id,
            cut.turn_id,
            cut.never_sent.then_some(&cut.turn_id),
            starts,
            session.provider,
            session.account_id,
            cut.sender_device_id.clone().or(earlier_device),
            estop_epoch_on_conn(tx)?,
            now,
            reason.map(RestartContinueReason::as_str),
        ],
    )?;
    if is_project_stopped_on_conn(tx, &session)? {
        stop_waiting_session_on_conn(tx, &cut.session_id)?;
    } else if crate::write_sessions::mid_turn::has_unsure(tx, &cut.session_id)? {
        close_restart_continue_on_conn(
            tx,
            &cut.session_id,
            RestartContinueReason::WaitingForPerson,
        )?;
    }
    Ok(())
}

fn waited_for_person_on_conn(conn: &Connection, cut: &CutTurn) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS( \
             SELECT 1 FROM session_tool_approvals \
             WHERE session_id = ?1 AND turn_id = ?2 AND status = 'pending' \
         ) OR EXISTS( \
             SELECT 1 FROM session_secret_requests \
             WHERE session_id = ?1 AND turn_id = ?2 AND status = 'pending' \
         ) OR EXISTS( \
             SELECT 1 FROM inbox_items \
             JOIN items ON items.session_id = inbox_items.session_id \
                       AND items.id = inbox_items.item_id \
             WHERE inbox_items.session_id = ?1 AND items.turn_id = ?2 \
               AND inbox_items.kind = 'question' AND inbox_items.status = 'open' \
         )",
        params![cut.session_id, cut.turn_id],
        |r| r.get(0),
    )?)
}

pub(crate) fn close_restart_continue_on_conn(
    conn: &Connection,
    session_id: &str,
    reason: RestartContinueReason,
) -> Result<bool, DbError> {
    let unstarted: Option<Option<String>> = conn
        .query_row(
            "SELECT turn_id FROM session_restart_continues \
             WHERE session_id = ?1 AND state = 'pending'",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    if reason == RestartContinueReason::Replaced {
        conn.execute(
            "UPDATE session_restart_continues SET reason = ?2 \
             WHERE session_id = ?1 AND state = 'closed'",
            params![session_id, reason.as_str()],
        )?;
    }
    let Some(unstarted) = unstarted else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE session_restart_continues SET state = 'closed', reason = ?2 \
         WHERE session_id = ?1 AND state = 'pending'",
        params![session_id, reason.as_str()],
    )?;
    if let Some(turn_id) = unstarted {
        let (error, stop_reason) = if reason == RestartContinueReason::Stopped {
            (None, TURN_STOP_REASON_USER_STOP)
        } else {
            (
                Some(crate::write_sessions::SERVER_RESTARTED_ERROR),
                TURN_STOP_REASON_SERVER_RESTART,
            )
        };
        let now = now_iso();
        conn.execute(
            "UPDATE turns SET status = 'interrupted', completed_at = ?3, error = ?4, \
             stop_reason = COALESCE(stop_reason, ?5) \
             WHERE session_id = ?1 AND id = ?2 AND status = 'queued'",
            params![session_id, turn_id, now, error, stop_reason],
        )?;
        set_idle_without_open_turns_on_conn(conn, session_id, &now)?;
    }
    Ok(true)
}

fn stop_waiting_session_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE turns SET stop_reason = ?2 WHERE status = 'queued' AND session_id = ?1 \
         AND id = (SELECT turn_id FROM session_restart_continues \
                   WHERE session_id = ?1 AND state = 'pending')",
        params![session_id, TURN_STOP_REASON_POLICY_STOP],
    )?;
    close_restart_continue_on_conn(conn, session_id, RestartContinueReason::Stopped)?;
    Ok(())
}

pub(crate) fn stop_waiting_on_conn(
    conn: &Connection,
    project_id: Option<&str>,
) -> Result<(), DbError> {
    let waiting = conn
        .prepare(
            "SELECT r.session_id FROM session_restart_continues r \
             JOIN sessions s ON s.id = r.session_id \
             WHERE r.state = 'pending' AND s.deleted_at IS NULL \
               AND (?1 IS NULL OR s.project_id = ?1) \
             ORDER BY r.session_id",
        )?
        .query_map([project_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for session_id in waiting {
        stop_waiting_session_on_conn(conn, &session_id)?;
        crate::limit_resume::emit_session_updated_on_conn(conn, &session_id)?;
    }
    let _ = crate::bot_restart_continue::close_pending_for_project_on_conn(
        conn,
        project_id,
        crate::bot_restart_continue::BotRestartContinueReason::Stopped,
    )?;
    Ok(())
}

pub(crate) fn stop_work_of_paused_project_on_conn(
    conn: &Connection,
    project_id: &str,
    now: &str,
) -> Result<(), DbError> {
    crate::completion_checks::record_stop_for_project_on_conn(
        conn,
        project_id,
        crate::completion_checks::STOP_PROJECT_PAUSED,
        Some(crate::completion_checks::STOP_PROJECT_PAUSED),
        now,
    )?;
    stop_waiting_on_conn(conn, Some(project_id))
}

fn device_removed_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS( \
             SELECT 1 FROM session_restart_continues r \
             LEFT JOIN mobile_device_state d ON d.device_id = r.sender_device_id \
             WHERE r.session_id = ?1 AND r.sender_device_id IS NOT NULL \
               AND (d.device_id IS NULL OR d.state <> 'active' OR d.revoked_at IS NOT NULL))",
        [session_id],
        |r| r.get(0),
    )?)
}

pub(crate) fn stop_open_turns_on_estop_on_conn(conn: &Connection) -> Result<(), DbError> {
    let open = conn
        .prepare(
            "SELECT DISTINCT session_id FROM turns \
             WHERE status IN ('running', 'starting') AND stop_reason IS NULL",
        )?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for session_id in open {
        let bound = match get_session_on_conn(conn, &session_id) {
            Ok(session) => session.is_af_bound(),
            Err(DbError::NotFound { .. }) => false,
            Err(err) => return Err(err),
        };
        if !bound {
            conn.execute(
                "UPDATE turns SET stop_reason = ?2 WHERE session_id = ?1 \
                 AND status IN ('running', 'starting') AND stop_reason IS NULL",
                params![session_id, TURN_STOP_REASON_POLICY_STOP],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn close_queued_recovery_turns_on_conn(conn: &Connection) -> Result<(), DbError> {
    let queued = conn
        .prepare(
            "SELECT session_id, id FROM turns \
             WHERE status = 'queued' AND kind = ?1 AND held_state IS NULL \
             ORDER BY session_id, id",
        )?
        .query_map([RECOVERY_TURN_KIND], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<(String, String)>, _>>()?;
    let now = now_iso();
    for (session_id, turn_id) in queued {
        match get_session_on_conn(conn, &session_id) {
            Ok(session) if session.is_af_bound() => continue,
            Ok(_) => {}
            Err(DbError::NotFound { .. }) => continue,
            Err(err) => return Err(err),
        }
        conn.execute(
            "UPDATE turns SET status = 'interrupted', completed_at = ?3, \
             stop_reason = COALESCE(stop_reason, ?4) \
             WHERE session_id = ?1 AND id = ?2",
            params![session_id, turn_id, now, TURN_STOP_REASON_POLICY_STOP],
        )?;
        conn.execute(
            "DELETE FROM desk_flags WHERE key = ?1",
            [format!("queued_recovery:{session_id}")],
        )?;
        set_idle_without_open_turns_on_conn(conn, &session_id, &now)?;
        crate::limit_resume::emit_session_updated_on_conn(conn, &session_id)?;
    }
    Ok(())
}

fn set_idle_without_open_turns_on_conn(
    conn: &Connection,
    session_id: &str,
    now: &str,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE sessions SET status = 'idle', updated_at = ?2 \
         WHERE id = ?1 AND status = 'queued' AND NOT EXISTS( \
             SELECT 1 FROM turns WHERE session_id = ?1 \
             AND status IN ('running', 'starting', 'queued'))",
        params![session_id, now],
    )?;
    Ok(())
}

fn is_project_stopped_on_conn(conn: &Connection, session: &SessionRecord) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND kill_switch <> 0)",
        [&session.project_id],
        |r| r.get(0),
    )?)
}

fn stopped_with_parent_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    cut_started_at: &str,
) -> Result<bool, DbError> {
    if matches!(started_by(session), "user" | "") {
        return Ok(false);
    }
    let mut parent = session.parent_session_id.clone();
    for _ in 0..MAX_PARENT_DEPTH {
        let Some(id) = parent else {
            return Ok(false);
        };
        let stopped: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
             AND stop_reason IN (?2, ?3) AND completed_at >= ?4)",
            params![
                id,
                TURN_STOP_REASON_USER_STOP,
                TURN_STOP_REASON_POLICY_STOP,
                cut_started_at
            ],
            |r| r.get(0),
        )?;
        if stopped {
            return Ok(true);
        }
        parent = conn
            .query_row(
                "SELECT parent_session_id FROM sessions WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
    }
    Ok(true)
}

fn is_stopped_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    task: Option<&PmWorkTask>,
    cut_started_at: &str,
) -> Result<bool, DbError> {
    match task {
        Some(task) => Ok(task.is_paused_by_user()
            || task.is_accepted()
            || !task.plan_approved
            || task.slice.state == SliceState::Withdrawn
            || is_prior_work_attempt_on_conn(conn, &session.id)?),
        None => stopped_with_parent_on_conn(conn, session, cut_started_at),
    }
}

fn is_pm_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn
        .query_row(
            "SELECT role FROM sessions WHERE id = ?1",
            [session_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .is_some_and(|role| is_pm(&role)))
}

fn is_line_waiting_on_conn(
    conn: &Connection,
    session_id: &str,
    until: Option<&str>,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS( \
             SELECT 1 FROM queued_messages \
             WHERE session_id = ?1 AND held_state IS NULL AND (?5 IS NULL OR created_at <= ?5) \
               AND delivery_state IS NULL \
         ) OR EXISTS( \
             SELECT 1 FROM turns \
             WHERE session_id = ?1 AND status = 'queued' AND held_state IS NULL AND delivery_state IS NULL \
               AND COALESCE(kind, '') NOT IN (?2, ?3) AND (?5 IS NULL OR started_at <= ?5) \
               AND (?4 = 0 OR EXISTS( \
                   SELECT 1 FROM items \
                   WHERE items.session_id = turns.session_id AND items.turn_id = turns.id \
                     AND items.kind = 'user_message' \
                     AND json_extract(items.data, '$.input.origin') = 'owner')))",
        params![
            session_id,
            COMPLETION_CHECK_TURN_KIND,
            RECOVERY_TURN_KIND,
            is_pm_on_conn(conn, session_id)?,
            until
        ],
        |r| r.get(0),
    )?)
}

pub(crate) fn holds_back_host_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_restart_continues WHERE session_id = ?1 \
         AND (state = 'pending' OR (?2 AND state = 'closed' AND reason <> ?3)))",
        params![
            session_id,
            is_pm_on_conn(conn, session_id)?,
            RestartContinueReason::Replaced.as_str()
        ],
        |r| r.get(0),
    )?)
}

pub(crate) fn only_wakes_wait_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    if !is_pm_on_conn(conn, session_id)?
        || !holds_back_host_on_conn(conn, session_id)?
        || is_line_waiting_on_conn(conn, session_id, None)?
    {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
         AND (status IN ('running', 'starting') \
              OR (status = 'queued' AND (held_state IS NOT NULL OR delivery_state IS NOT NULL OR kind = ?2))))",
        params![session_id, COMPLETION_CHECK_TURN_KIND],
        |r| r.get(0),
    )?)
}

pub(crate) fn lets_line_start_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(!holds_back_host_on_conn(conn, session_id)?
        || is_line_waiting_on_conn(conn, session_id, None)?)
}

type WaitingRow = (Option<String>, String, Option<String>, Option<String>);

fn check_on_conn(
    conn: &Connection,
    session_id: &str,
    cut_turn_id: &str,
) -> Result<RestartContinueCheck, DbError> {
    use RestartContinueCheck::{Gone, Held, LineFirst, Ready, Refused};
    let row: Option<WaitingRow> = conn
        .query_row(
            "SELECT turn_id, provider, account_id, reason FROM session_restart_continues \
             WHERE session_id = ?1 AND cut_turn_id = ?2 AND state = 'pending'",
            params![session_id, cut_turn_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((unstarted, provider, account_id, reason)) = row else {
        return Ok(Gone);
    };
    let session = get_session_on_conn(conn, session_id)?;
    if crate::session_todos::is_session_or_project_archived_on_conn(conn, &session)?
        || is_project_stopped_on_conn(conn, &session)?
    {
        return Ok(Refused(RestartContinueReason::Stopped));
    }
    let cut: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT started_at, status, stop_reason FROM turns \
             WHERE session_id = ?1 AND id = ?2",
            params![session_id, cut_turn_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((cut_started_at, status, stop_reason)) = cut else {
        return Ok(Gone);
    };
    let waits_to_start = status == "queued" && unstarted.as_deref() == Some(cut_turn_id);
    let was_cut =
        status == "interrupted" && stop_reason.as_deref() == Some(TURN_STOP_REASON_SERVER_RESTART);
    let task = pm_work_task_for_session_on_conn(conn, session_id)?;
    if !(waits_to_start || was_cut)
        || is_stopped_on_conn(conn, &session, task.as_ref(), &cut_started_at)?
    {
        return Ok(Refused(RestartContinueReason::Stopped));
    }
    let running: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
         AND status IN ('running', 'starting'))",
        [session_id],
        |r| r.get(0),
    )?;
    if running {
        return Ok(Refused(RestartContinueReason::Replaced));
    }
    if crate::write_sessions::mid_turn::has_unsure(conn, session_id)? {
        return Ok(Refused(RestartContinueReason::WaitingForPerson));
    }
    if holds_back_line_on_conn(conn, session_id)? {
        return Ok(Refused(RestartContinueReason::Budget));
    }
    let old_run_is_gone =
        crate::session_cli_processes::ensure_no_unverified_cli_process_on_conn(conn, session_id)
            .is_ok();
    if is_line_waiting_on_conn(conn, session_id, None)? {
        return Ok(if old_run_is_gone { LineFirst } else { Held });
    }
    match reason.as_deref() {
        Some(WAITING_FOR_PERSON) => return Ok(Refused(RestartContinueReason::WaitingForPerson)),
        Some(START_LIMIT) => return Ok(Refused(RestartContinueReason::StartLimit)),
        Some(_) => return Ok(Refused(RestartContinueReason::Unavailable)),
        None => {}
    }
    if session.provider != provider || session.account_id != account_id {
        return Ok(Refused(RestartContinueReason::AccountChanged));
    }
    if device_removed_on_conn(conn, session_id)? {
        return Ok(Refused(RestartContinueReason::DeviceRemoved));
    }
    if task.is_some_and(|task| task.request.is_some()) {
        return Ok(Refused(RestartContinueReason::WaitingForPerson));
    }
    Ok(if old_run_is_gone { Ready } else { Held })
}

pub(crate) fn claim_on_tx(
    tx: &Connection,
    session_id: &str,
    cut_turn_id: &str,
    new_turn_id: &str,
) -> Result<String, DbError> {
    if !matches!(
        check_on_conn(tx, session_id, cut_turn_id)?,
        RestartContinueCheck::Ready
    ) {
        return Err(DbError::Conflict {
            code: GONE_CODE,
            message: "The cut turn is no longer waiting to continue".to_string(),
        });
    }
    let turn_id: String = tx.query_row(
        "UPDATE session_restart_continues \
         SET state = 'started', turn_id = COALESCE(turn_id, ?3), starts = starts + 1 \
         WHERE session_id = ?1 AND cut_turn_id = ?2 AND state = 'pending' RETURNING turn_id",
        params![session_id, cut_turn_id, new_turn_id],
        |r| r.get(0),
    )?;
    crate::session_schedules::follow_resumed_turn_on_conn(tx, session_id, cut_turn_id, &turn_id)?;
    Ok(turn_id)
}

pub(crate) fn is_open_automatic_turn_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_restart_continues r \
         JOIN turns t ON t.session_id = r.session_id AND t.id = r.turn_id \
         WHERE r.session_id = ?1 AND r.state = 'started' \
           AND t.status IN ('running', 'starting'))",
        [session_id],
        |r| r.get(0),
    )?)
}

pub(crate) fn no_answer_keeps_provider_session_on_conn(
    conn: &Connection,
    session_id: &str,
    error_code: &str,
) -> Result<bool, DbError> {
    Ok(is_no_answer(error_code) && is_open_automatic_turn_on_conn(conn, session_id)?)
}

fn is_no_answer(error_code: &str) -> bool {
    matches!(
        error_code,
        "cli_missing_result" | "cli_startup_timeout" | "cli_wait_failed"
    )
}

pub(crate) fn kept_provider_session_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
    error_code: &str,
) -> Result<bool, DbError> {
    Ok(is_no_answer(error_code)
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM session_restart_continues r \
             JOIN sessions s ON s.id = r.session_id \
             WHERE r.session_id = ?1 AND r.turn_id = ?2 AND r.state = 'started' \
               AND s.resume_token IS NOT NULL)",
            params![session_id, failed_turn_id],
            |r| r.get(0),
        )?)
}

impl DeskDb {
    pub fn next_restart_continue_except(
        &self,
        skipped: &[(String, String)],
    ) -> Result<Option<RestartContinue>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT session_id, cut_turn_id, estop_epoch FROM session_restart_continues \
                 WHERE state = 'pending' ORDER BY created_at ASC, session_id ASC",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let found = RestartContinue {
                    session_id: row.get(0)?,
                    cut_turn_id: row.get(1)?,
                    estop_epoch: row.get(2)?,
                };
                if !skipped.iter().any(|(session_id, turn_id)| {
                    *session_id == found.session_id && *turn_id == found.cut_turn_id
                }) {
                    return Ok(Some(found));
                }
            }
            Ok(None)
        })
    }

    pub fn check_restart_continue(
        &self,
        session_id: &str,
        cut_turn_id: &str,
    ) -> Result<RestartContinueCheck, DbError> {
        self.with_conn(|conn| check_on_conn(conn, session_id, cut_turn_id))
    }

    pub fn close_restart_continue(
        &self,
        session_id: &str,
        reason: RestartContinueReason,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let reserved_at: Option<String> = tx
                    .query_row(
                        "SELECT created_at FROM session_restart_continues WHERE session_id = ?1",
                        [session_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let line_came_later = is_line_waiting_on_conn(tx, session_id, None)?
                    && !is_line_waiting_on_conn(tx, session_id, reserved_at.as_deref())?;
                Ok(close_restart_continue_on_conn(tx, session_id, reason)?
                    && line_came_later
                    && reason != RestartContinueReason::Stopped)
            })
        })
    }

    pub fn forget_restart_continues(&self) -> Result<(), DbError> {
        self.close_all_restart_continues(RestartContinueReason::SettingOff)?;
        self.with_conn(|conn| {
            conn.execute("DELETE FROM session_restart_continues", [])?;
            Ok(())
        })
    }

    pub fn close_all_restart_continues(
        &self,
        reason: RestartContinueReason,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let pending = tx
                    .prepare(
                        "SELECT session_id FROM session_restart_continues WHERE state = 'pending'",
                    )?
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                for session_id in pending {
                    close_restart_continue_on_conn(tx, &session_id, reason)?;
                }
                Ok(())
            })
        })
    }
}
