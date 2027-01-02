use std::collections::BTreeSet;

use af_redact::redact_sensitive_text_untruncated;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{SessionRecord, serialize_session_record_value};
use crate::pm_swarm::work::{
    PAUSED_BY_BUDGET, is_work_task_closed_on_conn, pm_work_task_for_session_on_conn,
};
use crate::read::{get_inbox_item_on_conn, get_session_on_conn};
use crate::settings::normalize_provider_id;
use crate::write::{append_event_on_conn, list_provider_accounts_on_conn, new_uuid, with_write_tx};
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};
use crate::write_sessions::{TurnOrigin, session_login_on_conn};

pub const USAGE_LIMIT_CODE: &str = "usage_limit_reached";
pub const LIMIT_RESET_INBOX_PREFIX: &str = "limit-reset:";
const LIMIT_RESUME_STARTED_FLAG_PREFIX: &str = "limit_resume_started:";
const MAX_CONSECUTIVE_LIMIT_FAILURES: usize = 3;
const MAX_LATENESS: TimeDelta = TimeDelta::hours(24);
const RESERVATION_COLUMNS: &str = "session_id, failed_turn_id, resume_at, estop_epoch, provider, \
     model, account_id, resolved_account_id, auth_generation, provenance, turn_wake, revision, \
     single_exec_grant";
const NOTIFICATION_COLUMNS: &str = "session_id, failed_turn_id, notify_at, estop_epoch, provider, \
     model, account_id, resolved_account_id, auth_generation, provenance, turn_wake, revision, \
     single_notify_grant";

pub use af_desk_db_core::{
    LimitNotificationReason, LimitPolicyAccess, LimitReservationTargetMode, LimitResumeMode,
    LimitResumeReason,
};

pub fn limit_reset_inbox_id(session_id: &str, failed_turn_id: &str) -> String {
    format!("{LIMIT_RESET_INBOX_PREFIX}{session_id}:{failed_turn_id}")
}

fn limit_resume_started_flag_key(session_id: &str) -> String {
    format!("{LIMIT_RESUME_STARTED_FLAG_PREFIX}{session_id}")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LimitResumeAccount {
    pub id: Option<String>,
    pub auth_generation: Option<i64>,
}

pub type AccountOf =
    fn(&SessionRecord, &[Value], Option<Option<String>>) -> Option<LimitResumeAccount>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitResumeTarget {
    pub provider: String,
    pub model: Option<String>,
    pub account_id: Option<String>,
    pub account: LimitResumeAccount,
}

impl LimitResumeTarget {
    pub fn new(session: &SessionRecord, account: LimitResumeAccount) -> Self {
        Self {
            provider: session.provider.clone(),
            model: session.model.clone(),
            account_id: session.account_id.clone(),
            account,
        }
    }

    fn is_selected_in(&self, session: &SessionRecord) -> bool {
        self.provider == session.provider
            && self.model == session.model
            && self.account_id == session.account_id
    }
}

#[derive(Debug, Clone)]
pub struct LimitResumeRequest {
    pub resume_at: Result<DateTime<Utc>, LimitResumeReason>,
    pub target: LimitResumeTarget,
    pub provenance: String,
    pub turn_wake: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LimitNotificationRequest {
    pub notify_at: Result<DateTime<Utc>, LimitNotificationReason>,
    pub target: LimitResumeTarget,
    pub provenance: String,
    pub turn_wake: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LimitFailure {
    pub resets_at: Option<String>,
    pub resume: Option<LimitResumeRequest>,
}

#[derive(Debug, Clone, Default)]
pub enum LimitFailureAction {
    #[default]
    None,
    AutoResume(LimitResumeRequest),
    Notify(LimitNotificationRequest),
}

#[derive(Debug, Clone, Default)]
pub struct LimitFailurePlan {
    pub resets_at: Option<String>,
    pub action: LimitFailureAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitResumeReservation {
    pub session_id: String,
    pub failed_turn_id: String,
    pub resume_at: DateTime<Utc>,
    pub estop_epoch: i64,
    pub target: LimitResumeTarget,
    pub provenance: String,
    pub turn_wake: Option<String>,
    pub revision: String,
    pub single_exec_grant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitNotificationReservation {
    pub session_id: String,
    pub failed_turn_id: String,
    pub notify_at: DateTime<Utc>,
    pub estop_epoch: i64,
    pub target: LimitResumeTarget,
    pub provenance: String,
    pub turn_wake: Option<String>,
    pub revision: String,
    pub single_notify_grant: bool,
}

#[derive(Debug, Clone)]
pub enum LimitResumeCheck {
    Ready(Box<SessionRecord>),
    Refused(LimitResumeReason),
    Gone,
}

#[derive(Debug, Clone)]
pub enum LimitNotificationCheck {
    Ready(Box<SessionRecord>),
    Refused(LimitNotificationReason),
    Gone,
}

#[derive(Debug, Clone)]
pub enum LimitNotificationCompletion {
    Notified {
        session: Box<SessionRecord>,
        inbox_item_id: String,
        inbox_created: bool,
        notified_at: DateTime<Utc>,
    },
    AlreadyNotified {
        inbox_item_id: String,
    },
    Refused(LimitNotificationReason),
    Gone,
    Held,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelLimitReservationOutcome {
    Cancelled { failed_turn_id: String },
    AlreadyCancelled { failed_turn_id: String },
}

#[derive(Debug, Clone)]
pub struct ChangeLimitReservationInput<'a> {
    pub session_id: &'a str,
    pub failed_turn_id: &'a str,
    pub mode: LimitReservationTargetMode,
    pub expected_revision: &'a str,
    pub now: DateTime<Utc>,
    pub account_of: AccountOf,
}

pub struct PendingLimitChange {
    pub source: LimitReservationTargetMode,
    pub revision: String,
    pub estop_epoch: i64,
    pub provenance: String,
    pub attempts_exhausted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangedLimitReservation {
    AutoResume(LimitResumeReservation),
    Notify(LimitNotificationReservation),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LimitReservationsClosed {
    pub closed_resumes: usize,
    pub closed_notifications: usize,
    pub affected_session_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LimitSessionViews {
    pub limit_resume: Value,
    pub limit_notification: Value,
}

#[derive(Debug, Clone)]
pub struct AppendLimitResumeTurnInput<'a> {
    pub session_id: &'a str,
    pub failed_turn_id: &'a str,
    pub prompt: &'a str,
    pub now: DateTime<Utc>,
    pub policy: LimitPolicyAccess,
    pub account_of: AccountOf,
}

pub(crate) struct LimitResumeTakeGuard<'a> {
    pub(crate) failed_turn_id: &'a str,
    pub(crate) now: DateTime<Utc>,
    pub(crate) policy: LimitPolicyAccess,
    pub(crate) account_of: Option<AccountOf>,
}

fn time_text(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_utc_column(row: &Row<'_>, index: usize) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(&row.get::<_, String>(index)?)
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(err)))
        .map(|dt| dt.with_timezone(&Utc))
}

fn parse_utc_text(raw: &str, index: usize) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(err)))
        .map(|dt| dt.with_timezone(&Utc))
}

fn resume_mode_allowed(mode: LimitResumeMode, single_exec_grant: bool) -> bool {
    match mode {
        LimitResumeMode::Manual => false,
        LimitResumeMode::Notify => single_exec_grant,
        LimitResumeMode::AutoResume => true,
    }
}

fn notification_mode_allowed(mode: LimitResumeMode, single_notify_grant: bool) -> bool {
    match mode {
        LimitResumeMode::Manual => false,
        LimitResumeMode::Notify => true,
        LimitResumeMode::AutoResume => single_notify_grant,
    }
}

fn not_pending_conflict() -> DbError {
    DbError::Conflict {
        code: "limit_resume_not_pending",
        message: "No pending usage-limit reservation matches this turn and revision".to_string(),
    }
}

fn already_started_conflict() -> DbError {
    DbError::Conflict {
        code: "limit_resume_already_started",
        message: "The usage-limit resume turn has already started".to_string(),
    }
}

fn already_notified_conflict() -> DbError {
    DbError::Conflict {
        code: "limit_resume_already_notified",
        message: "The usage-limit reset notification has already been sent".to_string(),
    }
}

fn row_to_reservation(row: &Row<'_>) -> rusqlite::Result<LimitResumeReservation> {
    let resume_at = parse_utc_column(row, 2)?;
    Ok(LimitResumeReservation {
        session_id: row.get(0)?,
        failed_turn_id: row.get(1)?,
        resume_at,
        estop_epoch: row.get(3)?,
        target: LimitResumeTarget {
            provider: row.get(4)?,
            model: row.get(5)?,
            account_id: row.get(6)?,
            account: LimitResumeAccount {
                id: row.get(7)?,
                auth_generation: row.get(8)?,
            },
        },
        provenance: row.get(9)?,
        turn_wake: row.get(10)?,
        revision: row.get(11)?,
        single_exec_grant: row.get::<_, i64>(12)? != 0,
    })
}

fn row_to_notification(row: &Row<'_>) -> rusqlite::Result<LimitNotificationReservation> {
    let notify_at = parse_utc_column(row, 2)?;
    Ok(LimitNotificationReservation {
        session_id: row.get(0)?,
        failed_turn_id: row.get(1)?,
        notify_at,
        estop_epoch: row.get(3)?,
        target: LimitResumeTarget {
            provider: row.get(4)?,
            model: row.get(5)?,
            account_id: row.get(6)?,
            account: LimitResumeAccount {
                id: row.get(7)?,
                auth_generation: row.get(8)?,
            },
        },
        provenance: row.get(9)?,
        turn_wake: row.get(10)?,
        revision: row.get(11)?,
        single_notify_grant: row.get::<_, i64>(12)? != 0,
    })
}

pub const RESERVATION_PENDING: &str = "limit_reservation_pending";

pub fn has_pending_reservation(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_limit_resumes \
                       WHERE session_id = ?1 AND resume_at IS NOT NULL) \
             OR EXISTS(SELECT 1 FROM session_limit_notifications \
                       WHERE session_id = ?1 AND notify_at IS NOT NULL)",
        [session_id],
        |r| r.get(0),
    )?)
}

fn reservation_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
) -> Result<Option<LimitResumeReservation>, DbError> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {RESERVATION_COLUMNS} FROM session_limit_resumes \
                 WHERE session_id = ?1 AND failed_turn_id = ?2 AND resume_at IS NOT NULL"
            ),
            params![session_id, failed_turn_id],
            row_to_reservation,
        )
        .optional()?)
}

fn notification_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
) -> Result<Option<LimitNotificationReservation>, DbError> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {NOTIFICATION_COLUMNS} FROM session_limit_notifications \
                 WHERE session_id = ?1 AND failed_turn_id = ?2 AND notify_at IS NOT NULL"
            ),
            params![session_id, failed_turn_id],
            row_to_notification,
        )
        .optional()?)
}

enum NotificationRowState {
    Pending(LimitNotificationReservation),
    Notified(DateTime<Utc>),
    Closed(String),
    None,
}

fn notification_state_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
) -> Result<NotificationRowState, DbError> {
    if let Some(pending) = notification_on_conn(conn, session_id, failed_turn_id)? {
        return Ok(NotificationRowState::Pending(pending));
    }
    let settled: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT notified_at, reason FROM session_limit_notifications \
             WHERE session_id = ?1 AND failed_turn_id = ?2",
            params![session_id, failed_turn_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match settled {
        Some((Some(raw_notified), _)) => Ok(NotificationRowState::Notified(parse_utc_text(
            &raw_notified,
            0,
        )?)),
        Some((None, Some(reason))) => Ok(NotificationRowState::Closed(reason)),
        _ => Ok(NotificationRowState::None),
    }
}

fn mark_limit_resume_started_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![
            limit_resume_started_flag_key(session_id),
            failed_turn_id,
            Utc::now().timestamp_millis(),
        ],
    )?;
    Ok(())
}

fn is_limit_resume_started_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
) -> Result<bool, DbError> {
    let started: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [limit_resume_started_flag_key(session_id)],
            |row| row.get(0),
        )
        .optional()?;
    Ok(started.as_deref() == Some(failed_turn_id))
}

fn is_limit_notification_notified_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
) -> Result<bool, DbError> {
    let inbox_id = limit_reset_inbox_id(session_id, failed_turn_id);
    Ok(conn.query_row(
        "SELECT EXISTS( \
             SELECT 1 FROM session_limit_notifications \
             WHERE session_id = ?1 AND failed_turn_id = ?2 AND notified_at IS NOT NULL \
         ) OR EXISTS( \
             SELECT 1 FROM inbox_items WHERE id = ?3 \
         )",
        params![session_id, failed_turn_id, inbox_id],
        |row| row.get(0),
    )?)
}

struct LimitStreak {
    last_turn_id: String,
    last_resets_at: Option<String>,
    failures: usize,
}

fn limit_streak_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<LimitStreak>, DbError> {
    let mut statement = conn.prepare(
        "SELECT id, status, error FROM turns WHERE session_id = ?1 \
         ORDER BY started_at DESC, rowid DESC",
    )?;
    let mut rows = statement.query([session_id])?;
    let mut streak: Option<LimitStreak> = None;
    while let Some(row) = rows.next()? {
        let status: String = row.get(1)?;
        let error = row
            .get::<_, Option<String>>(2)?
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .filter(|error| status == "failed" && error["code"] == USAGE_LIMIT_CODE);
        let Some(error) = error else { break };
        match streak.as_mut() {
            Some(streak) => streak.failures += 1,
            None => {
                streak = Some(LimitStreak {
                    last_turn_id: row.get(0)?,
                    last_resets_at: error["resetsAt"].as_str().map(ToString::to_string),
                    failures: 1,
                });
            }
        }
    }
    Ok(streak)
}

fn is_session_stopped_for_limit_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    reserved_estop_epoch: i64,
) -> Result<bool, DbError> {
    Ok(
        crate::session_todos::is_session_or_project_archived_on_conn(conn, session)?
            || session.status != "idle"
            || is_estop_on_conn(conn)?
            || (!session.is_af_bound() && estop_epoch_on_conn(conn)? != reserved_estop_epoch)
            || is_work_task_closed_on_conn(conn, &session.id)?,
    )
}

fn account_matches_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    target: &LimitResumeTarget,
    account_of: AccountOf,
) -> Result<bool, DbError> {
    let accounts = list_provider_accounts_on_conn(conn)?;
    let provider = session.provider.trim().to_ascii_lowercase();
    let login_in_use = session_login_on_conn(conn, &session.id, normalize_provider_id(&provider))?;
    Ok(account_of(session, &accounts, login_in_use).as_ref() == Some(&target.account))
}

fn stopped_reason_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<LimitResumeReason, DbError> {
    let task = pm_work_task_for_session_on_conn(conn, session_id)?;
    Ok(
        if task.as_ref().and_then(|t| t.pause()) == Some(PAUSED_BY_BUDGET) {
            LimitResumeReason::PolicyDenied
        } else {
            LimitResumeReason::Stopped
        },
    )
}

fn check_on_conn(
    conn: &Connection,
    reservation: &LimitResumeReservation,
    now: DateTime<Utc>,
) -> Result<LimitResumeCheck, DbError> {
    let Some(streak) = limit_streak_on_conn(conn, &reservation.session_id)?
        .filter(|streak| streak.last_turn_id == reservation.failed_turn_id)
    else {
        return Ok(LimitResumeCheck::Gone);
    };
    let session = get_session_on_conn(conn, &reservation.session_id)?;
    let is_stopped = is_session_stopped_for_limit_on_conn(conn, &session, reservation.estop_epoch)?;
    let refused = if is_stopped {
        Some(stopped_reason_on_conn(conn, &session.id)?)
    } else if now.signed_duration_since(reservation.resume_at) > MAX_LATENESS {
        Some(LimitResumeReason::Expired)
    } else if !reservation.target.is_selected_in(&session) {
        Some(LimitResumeReason::AccountChanged)
    } else if streak.failures > MAX_CONSECUTIVE_LIMIT_FAILURES {
        Some(LimitResumeReason::AttemptsExhausted)
    } else {
        None
    };
    Ok(match refused {
        Some(reason) => LimitResumeCheck::Refused(reason),
        None => LimitResumeCheck::Ready(Box::new(session)),
    })
}

fn check_with_account_on_conn(
    conn: &Connection,
    reservation: &LimitResumeReservation,
    now: DateTime<Utc>,
    account_of: AccountOf,
) -> Result<LimitResumeCheck, DbError> {
    let check = check_on_conn(conn, reservation, now)?;
    if let LimitResumeCheck::Ready(session) = &check
        && !account_matches_on_conn(conn, session, &reservation.target, account_of)?
    {
        return Ok(LimitResumeCheck::Refused(LimitResumeReason::AccountChanged));
    }
    Ok(check)
}

fn check_notification_on_conn(
    conn: &Connection,
    reservation: &LimitNotificationReservation,
    now: DateTime<Utc>,
) -> Result<LimitNotificationCheck, DbError> {
    if !limit_streak_on_conn(conn, &reservation.session_id)?
        .is_some_and(|streak| streak.last_turn_id == reservation.failed_turn_id)
    {
        return Ok(LimitNotificationCheck::Gone);
    }
    let session = get_session_on_conn(conn, &reservation.session_id)?;
    let is_stopped = is_session_stopped_for_limit_on_conn(conn, &session, reservation.estop_epoch)?;
    let refused = if is_stopped {
        Some(LimitNotificationReason::Stopped)
    } else if now.signed_duration_since(reservation.notify_at) > MAX_LATENESS {
        Some(LimitNotificationReason::Expired)
    } else if !reservation.target.is_selected_in(&session) {
        Some(LimitNotificationReason::AccountChanged)
    } else {
        None
    };
    Ok(match refused {
        Some(reason) => LimitNotificationCheck::Refused(reason),
        None => LimitNotificationCheck::Ready(Box::new(session)),
    })
}

fn check_notification_with_account_on_conn(
    conn: &Connection,
    reservation: &LimitNotificationReservation,
    now: DateTime<Utc>,
    account_of: AccountOf,
) -> Result<LimitNotificationCheck, DbError> {
    let check = check_notification_on_conn(conn, reservation, now)?;
    if let LimitNotificationCheck::Ready(session) = &check
        && !account_matches_on_conn(conn, session, &reservation.target, account_of)?
    {
        return Ok(LimitNotificationCheck::Refused(
            LimitNotificationReason::AccountChanged,
        ));
    }
    Ok(check)
}

fn clear_limit_resume_only_on_conn(conn: &Connection, session_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM session_limit_resumes WHERE session_id = ?1",
        [session_id],
    )?;
    Ok(())
}

fn clear_limit_notification_only_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM session_limit_notifications WHERE session_id = ?1",
        [session_id],
    )?;
    Ok(())
}

pub(crate) fn record_limit_failure_action_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    failed_turn_id: &str,
    action: &LimitFailureAction,
) -> Result<(), DbError> {
    match action {
        LimitFailureAction::None => Ok(()),
        LimitFailureAction::AutoResume(request) => {
            record_limit_resume_on_conn(conn, session, failed_turn_id, request)
        }
        LimitFailureAction::Notify(request) => {
            record_limit_notification_on_conn(conn, session, failed_turn_id, request)
        }
    }
}

pub(crate) fn record_limit_resume_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    failed_turn_id: &str,
    request: &LimitResumeRequest,
) -> Result<(), DbError> {
    let Some(streak) = limit_streak_on_conn(conn, &session.id)?
        .filter(|streak| streak.last_turn_id == failed_turn_id)
    else {
        return Ok(());
    };
    let resume_at = if crate::session_todos::is_session_or_project_archived_on_conn(conn, session)?
        || session.status != "idle"
        || is_estop_on_conn(conn)?
        || is_work_task_closed_on_conn(conn, &session.id)?
    {
        Err(stopped_reason_on_conn(conn, &session.id)?)
    } else {
        request.resume_at.and_then(|at| {
            (streak.failures <= MAX_CONSECUTIVE_LIMIT_FAILURES)
                .then_some(at)
                .ok_or(LimitResumeReason::AttemptsExhausted)
        })
    };
    clear_limit_notification_only_on_conn(conn, &session.id)?;
    let revision = new_uuid();
    conn.execute(
        "INSERT OR REPLACE INTO session_limit_resumes \
         (session_id, failed_turn_id, resume_at, reason, estop_epoch, provider, model, \
          account_id, resolved_account_id, auth_generation, provenance, turn_wake, revision, \
          single_exec_grant) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 0)",
        params![
            session.id,
            failed_turn_id,
            resume_at.ok().map(time_text),
            resume_at.err().map(LimitResumeReason::as_str),
            estop_epoch_on_conn(conn)?,
            request.target.provider,
            request.target.model,
            request.target.account_id,
            request.target.account.id,
            request.target.account.auth_generation,
            request.provenance,
            request.turn_wake,
            revision,
        ],
    )?;
    Ok(())
}

pub(crate) fn record_limit_notification_on_conn(
    conn: &Connection,
    session: &SessionRecord,
    failed_turn_id: &str,
    request: &LimitNotificationRequest,
) -> Result<(), DbError> {
    if !limit_streak_on_conn(conn, &session.id)?
        .is_some_and(|streak| streak.last_turn_id == failed_turn_id)
    {
        return Ok(());
    }
    let notify_at = if crate::session_todos::is_session_or_project_archived_on_conn(conn, session)?
        || session.status != "idle"
        || is_estop_on_conn(conn)?
        || is_work_task_closed_on_conn(conn, &session.id)?
    {
        Err(LimitNotificationReason::Stopped)
    } else {
        request.notify_at
    };
    clear_limit_resume_only_on_conn(conn, &session.id)?;
    let revision = new_uuid();
    let single_notify_grant = i64::from(notify_at.is_ok());
    conn.execute(
        "INSERT OR REPLACE INTO session_limit_notifications \
         (session_id, failed_turn_id, notify_at, notified_at, reason, estop_epoch, provider, \
          model, account_id, resolved_account_id, auth_generation, provenance, turn_wake, \
          revision, single_notify_grant) \
         VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            session.id,
            failed_turn_id,
            notify_at.ok().map(time_text),
            notify_at.err().map(LimitNotificationReason::as_str),
            estop_epoch_on_conn(conn)?,
            request.target.provider,
            request.target.model,
            request.target.account_id,
            request.target.account.id,
            request.target.account.auth_generation,
            request.provenance,
            request.turn_wake,
            revision,
            single_notify_grant,
        ],
    )?;
    Ok(())
}

pub(crate) fn take_limit_resume_on_conn(
    conn: &Connection,
    session_id: &str,
    guard: LimitResumeTakeGuard<'_>,
) -> Result<(), DbError> {
    let LimitPolicyAccess::Mode(mode) = guard.policy else {
        return Err(DbError::Conflict {
            code: "limit_resume_policy_unavailable",
            message: "The usage-limit resume policy is currently unavailable".to_string(),
        });
    };
    let is_ready = match reservation_on_conn(conn, session_id, guard.failed_turn_id)? {
        Some(reservation) if resume_mode_allowed(mode, reservation.single_exec_grant) => {
            let check = match guard.account_of {
                Some(account_of) => {
                    check_with_account_on_conn(conn, &reservation, guard.now, account_of)?
                }
                None => check_on_conn(conn, &reservation, guard.now)?,
            };
            matches!(check, LimitResumeCheck::Ready(_))
        }
        _ => false,
    };
    if !is_ready {
        return Err(DbError::Conflict {
            code: "limit_resume_gone",
            message: "The usage-limit resume is no longer scheduled".to_string(),
        });
    }
    clear_limit_resume_on_conn(conn, session_id)?;
    mark_limit_resume_started_on_conn(conn, session_id, guard.failed_turn_id)
}

pub(crate) fn clear_limit_resume_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    clear_limit_resume_only_on_conn(conn, session_id)?;
    clear_limit_notification_only_on_conn(conn, session_id)?;
    Ok(())
}

fn close_limit_resume_only_on_conn(
    conn: &Connection,
    session_id: &str,
    reason: LimitResumeReason,
) -> Result<bool, DbError> {
    let closed = conn.execute(
        "UPDATE session_limit_resumes \
         SET resume_at = NULL, reason = ?2, revision = ?3, single_exec_grant = 0 \
         WHERE session_id = ?1 AND resume_at IS NOT NULL",
        params![session_id, reason.as_str(), new_uuid()],
    )?;
    Ok(closed > 0)
}

fn close_limit_notification_only_on_conn(
    conn: &Connection,
    session_id: &str,
    reason: LimitNotificationReason,
) -> Result<bool, DbError> {
    let closed = conn.execute(
        "UPDATE session_limit_notifications \
         SET notify_at = NULL, notified_at = NULL, reason = ?2, revision = ?3, \
             single_notify_grant = 0 \
         WHERE session_id = ?1 AND notify_at IS NOT NULL",
        params![session_id, reason.as_str(), new_uuid()],
    )?;
    Ok(closed > 0)
}

pub(crate) fn close_limit_resume_on_conn(
    conn: &Connection,
    session_id: &str,
    reason: LimitResumeReason,
) -> Result<bool, DbError> {
    if reason == LimitResumeReason::Stopped {
        crate::restart_continue::close_restart_continue_on_conn(
            conn,
            session_id,
            crate::restart_continue::RestartContinueReason::Stopped,
        )?;
    }
    let closed_resume = close_limit_resume_only_on_conn(conn, session_id, reason)?;
    let closed_notification =
        close_limit_notification_only_on_conn(conn, session_id, reason.to_notification_reason())?;
    Ok(closed_resume || closed_notification)
}

pub(crate) fn close_project_limit_resumes_on_conn(
    conn: &Connection,
    project_id: &str,
    reason: LimitResumeReason,
) -> Result<(), DbError> {
    let session_ids = conn
        .prepare(
            "SELECT DISTINCT s.id FROM sessions s \
             WHERE s.project_id = ?1 \
               AND s.deleted_at IS NULL \
               AND ( \
                   EXISTS ( \
                       SELECT 1 FROM session_limit_resumes r \
                       WHERE r.session_id = s.id AND r.resume_at IS NOT NULL \
                   ) \
                   OR EXISTS ( \
                       SELECT 1 FROM session_limit_notifications n \
                       WHERE n.session_id = s.id AND n.notify_at IS NOT NULL \
                   ) \
               ) \
             ORDER BY s.id",
        )?
        .query_map([project_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for session_id in session_ids {
        end_limit_resume_on_conn(conn, &session_id, reason)?;
    }
    if reason == LimitResumeReason::Stopped {
        crate::restart_continue::stop_waiting_on_conn(conn, Some(project_id))?;
    }
    Ok(())
}

pub(crate) fn emit_session_updated_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    let session = get_session_on_conn(conn, session_id)?;
    append_event_on_conn(
        conn,
        Some(session_id),
        "session.updated",
        &json!({ "session": serialize_session_record_value(&session)? }),
    )?;
    Ok(())
}

pub(crate) fn end_limit_resume_on_conn(
    conn: &Connection,
    session_id: &str,
    reason: LimitResumeReason,
) -> Result<(), DbError> {
    if !close_limit_resume_on_conn(conn, session_id, reason)? {
        return Ok(());
    }
    emit_session_updated_on_conn(conn, session_id)
}

pub(crate) fn stop_limit_resumes_on_estop_on_conn(conn: &Connection) -> Result<(), DbError> {
    crate::restart_continue::stop_open_turns_on_estop_on_conn(conn)?;
    crate::restart_continue::stop_waiting_on_conn(conn, None)?;
    let scheduled = conn
        .prepare(
            "SELECT session_id FROM session_limit_resumes WHERE resume_at IS NOT NULL \
             UNION \
             SELECT session_id FROM session_limit_notifications WHERE notify_at IS NOT NULL",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for session_id in scheduled {
        if !get_session_on_conn(conn, &session_id)?.is_af_bound() {
            close_limit_resume_on_conn(conn, &session_id, LimitResumeReason::Stopped)?;
        }
    }
    Ok(())
}

fn limit_reset_inbox_title(session: &SessionRecord) -> String {
    let raw_label = session
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or("대화");
    let label = redact_sensitive_text_untruncated(raw_label);
    format!("한도가 초기화되었어요 · {label}")
}

fn resume_view_on_conn(
    conn: &Connection,
    session_id: &str,
    policy: LimitPolicyAccess,
    account_of: AccountOf,
) -> Result<Value, DbError> {
    let Some(streak) = limit_streak_on_conn(conn, session_id)? else {
        return Ok(Value::Null);
    };
    let failed_turn_id = streak.last_turn_id;
    let closed_reason: Option<String> = conn
        .query_row(
            "SELECT reason FROM session_limit_resumes \
             WHERE session_id = ?1 AND failed_turn_id = ?2 AND reason IS NOT NULL",
            params![session_id, failed_turn_id],
            |row| row.get(0),
        )
        .optional()?;
    let notification_state = notification_state_on_conn(conn, session_id, &failed_turn_id)?;
    let resume = match (
        reservation_on_conn(conn, session_id, &failed_turn_id)?,
        closed_reason,
    ) {
        (Some(reservation), _) => {
            match check_with_account_on_conn(conn, &reservation, Utc::now(), account_of)? {
                LimitResumeCheck::Ready(_) => match policy {
                    LimitPolicyAccess::Mode(mode)
                        if resume_mode_allowed(mode, reservation.single_exec_grant) =>
                    {
                        Ok((reservation.resume_at, reservation.revision))
                    }
                    LimitPolicyAccess::Mode(_) => {
                        Err(LimitResumeReason::SettingOff.as_str().to_string())
                    }
                    LimitPolicyAccess::Unavailable => {
                        Err(LimitResumeReason::PolicyDenied.as_str().to_string())
                    }
                },
                LimitResumeCheck::Refused(reason) => Err(reason.as_str().to_string()),
                LimitResumeCheck::Gone => return Ok(Value::Null),
            }
        }
        (None, Some(reason)) => Err(reason),
        (None, None) => match notification_state {
            NotificationRowState::Pending(_) | NotificationRowState::Notified(_) => match policy {
                LimitPolicyAccess::Unavailable => {
                    Err(LimitResumeReason::PolicyDenied.as_str().to_string())
                }
                LimitPolicyAccess::Mode(_) => {
                    Err(LimitResumeReason::NotifyOnly.as_str().to_string())
                }
            },
            NotificationRowState::Closed(reason) => {
                if reason == LimitNotificationReason::AutoResumeActive.as_str() {
                    Err(LimitResumeReason::PolicyDenied.as_str().to_string())
                } else {
                    Err(reason)
                }
            }
            NotificationRowState::None => match policy {
                LimitPolicyAccess::Unavailable => {
                    Err(LimitResumeReason::PolicyDenied.as_str().to_string())
                }
                LimitPolicyAccess::Mode(LimitResumeMode::Manual) => {
                    Err(LimitResumeReason::SettingOff.as_str().to_string())
                }
                LimitPolicyAccess::Mode(LimitResumeMode::Notify) => {
                    Err(LimitResumeReason::NotifyOnly.as_str().to_string())
                }
                LimitPolicyAccess::Mode(LimitResumeMode::AutoResume)
                    if streak.last_resets_at.is_some() =>
                {
                    Err(LimitResumeReason::PolicyDenied.as_str().to_string())
                }
                LimitPolicyAccess::Mode(LimitResumeMode::AutoResume) => {
                    Err(LimitResumeReason::ResetUnknown.as_str().to_string())
                }
            },
        },
    };
    Ok(match resume {
        Ok((resume_at, revision)) => {
            let mut value = json!({
                "state": "scheduled",
                "failedTurnId": failed_turn_id,
                "resumeAt": time_text(resume_at),
                "reason": null,
            });
            if !revision.is_empty() {
                value["revision"] = Value::String(revision);
            }
            value
        }
        Err(reason) => json!({
            "state": "not_scheduled",
            "failedTurnId": failed_turn_id,
            "resumeAt": null,
            "reason": reason,
        }),
    })
}

fn notification_view_on_conn(
    conn: &Connection,
    session_id: &str,
    policy: LimitPolicyAccess,
    account_of: AccountOf,
) -> Result<Value, DbError> {
    let Some(streak) = limit_streak_on_conn(conn, session_id)? else {
        return Ok(Value::Null);
    };
    let failed_turn_id = streak.last_turn_id;
    let not_scheduled = |reason: &str| {
        json!({
            "state": "not_scheduled",
            "failedTurnId": failed_turn_id,
            "notifyAt": null,
            "notifiedAt": null,
            "reason": reason,
        })
    };
    match notification_state_on_conn(conn, session_id, &failed_turn_id)? {
        NotificationRowState::Pending(reservation) => {
            match check_notification_with_account_on_conn(
                conn,
                &reservation,
                Utc::now(),
                account_of,
            )? {
                LimitNotificationCheck::Ready(_) => match policy {
                    LimitPolicyAccess::Mode(mode)
                        if notification_mode_allowed(mode, reservation.single_notify_grant) =>
                    {
                        let mut value = json!({
                            "state": "scheduled",
                            "failedTurnId": failed_turn_id,
                            "notifyAt": time_text(reservation.notify_at),
                            "notifiedAt": null,
                            "reason": null,
                        });
                        if !reservation.revision.is_empty() {
                            value["revision"] = Value::String(reservation.revision);
                        }
                        Ok(value)
                    }
                    LimitPolicyAccess::Mode(_) => {
                        Ok(not_scheduled(LimitNotificationReason::SettingOff.as_str()))
                    }
                    LimitPolicyAccess::Unavailable => Ok(not_scheduled(
                        LimitNotificationReason::PolicyDenied.as_str(),
                    )),
                },
                LimitNotificationCheck::Refused(reason) => Ok(not_scheduled(reason.as_str())),
                LimitNotificationCheck::Gone => Ok(Value::Null),
            }
        }
        NotificationRowState::Notified(notified_at) => Ok(json!({
            "state": "notified",
            "failedTurnId": failed_turn_id,
            "notifyAt": null,
            "notifiedAt": time_text(notified_at),
            "reason": null,
        })),
        NotificationRowState::Closed(reason) => Ok(not_scheduled(&reason)),
        NotificationRowState::None => {
            if reservation_on_conn(conn, session_id, &failed_turn_id)?.is_some() {
                if policy == LimitPolicyAccess::Mode(LimitResumeMode::Notify) {
                    return Ok(not_scheduled(
                        LimitNotificationReason::AutoResumeActive.as_str(),
                    ));
                }
                return Ok(Value::Null);
            }
            if policy == LimitPolicyAccess::Mode(LimitResumeMode::Notify) {
                let reason = if streak.last_resets_at.is_some() {
                    LimitNotificationReason::PolicyDenied
                } else {
                    LimitNotificationReason::ResetUnknown
                };
                return Ok(not_scheduled(reason.as_str()));
            }
            Ok(Value::Null)
        }
    }
}

pub(crate) fn close_pending_limit_reservations_on_tx(
    tx: &Connection,
    close_notifications: bool,
) -> Result<LimitReservationsClosed, DbError> {
    let resume_sessions: Vec<String> = tx
        .prepare(
            "SELECT r.session_id FROM session_limit_resumes r \
             JOIN sessions s ON s.id = r.session_id \
             WHERE r.resume_at IS NOT NULL AND s.deleted_at IS NULL \
             ORDER BY r.session_id",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let notification_sessions: Vec<String> = if close_notifications {
        tx.prepare(
            "SELECT n.session_id FROM session_limit_notifications n \
             JOIN sessions s ON s.id = n.session_id \
             WHERE n.notify_at IS NOT NULL AND s.deleted_at IS NULL \
             ORDER BY n.session_id",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };

    let closed_resumes = tx.execute(
        "UPDATE session_limit_resumes \
         SET resume_at = NULL, reason = ?1, revision = lower(hex(randomblob(16))), \
             single_exec_grant = 0 \
         WHERE resume_at IS NOT NULL",
        [LimitResumeReason::SettingOff.as_str()],
    )?;
    let closed_notifications = if close_notifications {
        tx.execute(
            "UPDATE session_limit_notifications \
             SET notify_at = NULL, notified_at = NULL, reason = ?1, \
                 revision = lower(hex(randomblob(16))), single_notify_grant = 0 \
             WHERE notify_at IS NOT NULL",
            [LimitNotificationReason::SettingOff.as_str()],
        )?
    } else {
        0
    };

    let mut affected = BTreeSet::new();
    for session_id in resume_sessions {
        affected.insert(session_id);
    }
    for session_id in notification_sessions {
        affected.insert(session_id);
    }
    let affected_session_ids: Vec<String> = affected.into_iter().collect();
    for session_id in &affected_session_ids {
        emit_session_updated_on_conn(tx, session_id)?;
    }

    Ok(LimitReservationsClosed {
        closed_resumes,
        closed_notifications,
        affected_session_ids,
    })
}

pub(crate) fn close_pending_exec_resumes_only_on_tx(tx: &Connection) -> Result<usize, DbError> {
    Ok(close_pending_limit_reservations_on_tx(tx, false)?.closed_resumes)
}

pub(crate) fn close_unconsented_exec_resumes_for_rollback_on_tx(
    tx: &Connection,
    global_auto_resume: bool,
) -> Result<usize, DbError> {
    if global_auto_resume {
        return Ok(0);
    }
    close_pending_exec_resumes_only_on_tx(tx)
}

impl DeskDb {
    pub fn limit_reservation_settled_conflict(
        &self,
        session_id: &str,
        failed_turn_id: &str,
    ) -> Result<Option<DbError>, DbError> {
        self.with_conn(|conn| {
            if is_limit_resume_started_on_conn(conn, session_id, failed_turn_id)? {
                return Ok(Some(already_started_conflict()));
            }
            if is_limit_notification_notified_on_conn(conn, session_id, failed_turn_id)? {
                return Ok(Some(already_notified_conflict()));
            }
            Ok(None)
        })
    }

    pub fn limit_resume_view(
        &self,
        session_id: &str,
        auto_retry: bool,
        account_of: AccountOf,
    ) -> Result<Value, DbError> {
        let policy = LimitPolicyAccess::Mode(if auto_retry {
            LimitResumeMode::AutoResume
        } else {
            LimitResumeMode::Manual
        });
        self.limit_resume_view_for_policy(session_id, policy, account_of)
    }

    pub fn limit_resume_view_for_policy(
        &self,
        session_id: &str,
        policy: LimitPolicyAccess,
        account_of: AccountOf,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| resume_view_on_conn(conn, session_id, policy, account_of))
    }

    pub fn limit_notification_view_for_policy(
        &self,
        session_id: &str,
        policy: LimitPolicyAccess,
        account_of: AccountOf,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| notification_view_on_conn(conn, session_id, policy, account_of))
    }

    pub fn limit_session_views(
        &self,
        session_id: &str,
        policy: LimitPolicyAccess,
        account_of: AccountOf,
    ) -> Result<LimitSessionViews, DbError> {
        self.with_conn(|conn| {
            Ok(LimitSessionViews {
                limit_resume: resume_view_on_conn(conn, session_id, policy, account_of)?,
                limit_notification: notification_view_on_conn(
                    conn, session_id, policy, account_of,
                )?,
            })
        })
    }

    pub fn next_limit_resume_except(
        &self,
        skipped: &[(String, String)],
    ) -> Result<Option<LimitResumeReservation>, DbError> {
        self.with_conn(|conn| {
            let mut statement = conn.prepare(&format!(
                "SELECT {RESERVATION_COLUMNS} FROM session_limit_resumes \
                 WHERE resume_at IS NOT NULL ORDER BY resume_at, session_id"
            ))?;
            for row in statement.query_map([], row_to_reservation)? {
                let reservation = row?;
                let is_skipped = skipped.iter().any(|(session_id, turn_id)| {
                    *session_id == reservation.session_id && *turn_id == reservation.failed_turn_id
                });
                if !is_skipped {
                    return Ok(Some(reservation));
                }
            }
            Ok(None)
        })
    }

    pub fn next_limit_notification_except(
        &self,
        skipped: &[(String, String)],
    ) -> Result<Option<LimitNotificationReservation>, DbError> {
        self.with_conn(|conn| {
            let mut statement = conn.prepare(&format!(
                "SELECT {NOTIFICATION_COLUMNS} FROM session_limit_notifications \
                 WHERE notify_at IS NOT NULL ORDER BY notify_at, session_id"
            ))?;
            for row in statement.query_map([], row_to_notification)? {
                let reservation = row?;
                let is_skipped = skipped.iter().any(|(session_id, turn_id)| {
                    *session_id == reservation.session_id && *turn_id == reservation.failed_turn_id
                });
                if !is_skipped {
                    return Ok(Some(reservation));
                }
            }
            Ok(None)
        })
    }

    pub fn check_limit_resume(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        now: DateTime<Utc>,
        account_of: AccountOf,
    ) -> Result<LimitResumeCheck, DbError> {
        self.with_conn(
            |conn| match reservation_on_conn(conn, session_id, failed_turn_id)? {
                Some(reservation) => {
                    check_with_account_on_conn(conn, &reservation, now, account_of)
                }
                None => Ok(LimitResumeCheck::Gone),
            },
        )
    }

    pub fn check_limit_resume_for_mode(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        now: DateTime<Utc>,
        mode: LimitResumeMode,
        account_of: AccountOf,
    ) -> Result<LimitResumeCheck, DbError> {
        self.with_conn(
            |conn| match reservation_on_conn(conn, session_id, failed_turn_id)? {
                Some(reservation) => {
                    match check_with_account_on_conn(conn, &reservation, now, account_of)? {
                        LimitResumeCheck::Ready(session)
                            if resume_mode_allowed(mode, reservation.single_exec_grant) =>
                        {
                            Ok(LimitResumeCheck::Ready(session))
                        }
                        LimitResumeCheck::Ready(_) => {
                            Ok(LimitResumeCheck::Refused(LimitResumeReason::SettingOff))
                        }
                        other => Ok(other),
                    }
                }
                None => Ok(LimitResumeCheck::Gone),
            },
        )
    }

    pub fn check_limit_notification_for_mode(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        now: DateTime<Utc>,
        mode: LimitResumeMode,
        account_of: AccountOf,
    ) -> Result<LimitNotificationCheck, DbError> {
        self.with_conn(
            |conn| match notification_on_conn(conn, session_id, failed_turn_id)? {
                Some(reservation) => {
                    match check_notification_with_account_on_conn(
                        conn,
                        &reservation,
                        now,
                        account_of,
                    )? {
                        LimitNotificationCheck::Ready(session)
                            if notification_mode_allowed(mode, reservation.single_notify_grant) =>
                        {
                            Ok(LimitNotificationCheck::Ready(session))
                        }
                        LimitNotificationCheck::Ready(_) => Ok(LimitNotificationCheck::Refused(
                            LimitNotificationReason::SettingOff,
                        )),
                        other => Ok(other),
                    }
                }
                None => Ok(LimitNotificationCheck::Gone),
            },
        )
    }

    pub fn close_limit_resume_for_spent_team(
        &self,
        reservation: &LimitResumeReservation,
    ) -> Result<bool, DbError> {
        let sid = &reservation.session_id;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(current) = reservation_on_conn(tx, sid, &reservation.failed_turn_id)?
                else {
                    return Ok(false);
                };
                if current.revision != reservation.revision
                    || !crate::team_budget::pause_if_spent_on_conn(tx, sid)?
                {
                    return Ok(false);
                }
                if close_limit_resume_only_on_conn(tx, sid, LimitResumeReason::PolicyDenied)? {
                    emit_session_updated_on_conn(tx, sid)?;
                }
                Ok(true)
            })
        })
    }

    pub fn close_limit_resume(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        reason: LimitResumeReason,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if reservation_on_conn(tx, session_id, failed_turn_id)?.is_none() {
                    return Ok(());
                }
                if close_limit_resume_only_on_conn(tx, session_id, reason)? {
                    emit_session_updated_on_conn(tx, session_id)?;
                }
                Ok(())
            })
        })
    }

    pub fn close_limit_notification(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        reason: LimitNotificationReason,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if notification_on_conn(tx, session_id, failed_turn_id)?.is_none() {
                    return Ok(());
                }
                if close_limit_notification_only_on_conn(tx, session_id, reason)? {
                    emit_session_updated_on_conn(tx, session_id)?;
                }
                Ok(())
            })
        })
    }

    pub fn discard_limit_resume(
        &self,
        session_id: &str,
        failed_turn_id: &str,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            if reservation_on_conn(tx, session_id, failed_turn_id)?.is_some() {
                clear_limit_resume_only_on_conn(tx, session_id)?;
            }
            Ok(())
        })
    }

    pub fn discard_limit_notification(
        &self,
        session_id: &str,
        failed_turn_id: &str,
    ) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            if notification_on_conn(tx, session_id, failed_turn_id)?.is_some() {
                clear_limit_notification_only_on_conn(tx, session_id)?;
            }
            Ok(())
        })
    }

    pub fn complete_limit_notification(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        now: DateTime<Utc>,
        policy: LimitPolicyAccess,
        account_of: AccountOf,
    ) -> Result<LimitNotificationCompletion, DbError> {
        let LimitPolicyAccess::Mode(mode) = policy else {
            return Ok(LimitNotificationCompletion::Held);
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let inbox_id = limit_reset_inbox_id(session_id, failed_turn_id);
                match notification_state_on_conn(tx, session_id, failed_turn_id)? {
                    NotificationRowState::Notified(_) => {
                        return Ok(LimitNotificationCompletion::AlreadyNotified {
                            inbox_item_id: inbox_id,
                        });
                    }
                    NotificationRowState::Closed(_) | NotificationRowState::None => {
                        if is_limit_notification_notified_on_conn(tx, session_id, failed_turn_id)? {
                            return Ok(LimitNotificationCompletion::AlreadyNotified {
                                inbox_item_id: inbox_id,
                            });
                        }
                        return Ok(LimitNotificationCompletion::Gone);
                    }
                    NotificationRowState::Pending(reservation) => {
                        let session = match check_notification_with_account_on_conn(
                            tx,
                            &reservation,
                            now,
                            account_of,
                        )? {
                            LimitNotificationCheck::Ready(session) => session,
                            LimitNotificationCheck::Refused(reason) => {
                                return Ok(LimitNotificationCompletion::Refused(reason));
                            }
                            LimitNotificationCheck::Gone => {
                                return Ok(LimitNotificationCompletion::Gone);
                            }
                        };
                        if !notification_mode_allowed(mode, reservation.single_notify_grant) {
                            return Ok(LimitNotificationCompletion::Refused(
                                LimitNotificationReason::SettingOff,
                            ));
                        }
                        let notified_text = time_text(now);
                        let updated = tx.execute(
                            "UPDATE session_limit_notifications \
                             SET notify_at = NULL, notified_at = ?3, reason = NULL, \
                                 revision = ?4, single_notify_grant = 0 \
                             WHERE session_id = ?1 AND failed_turn_id = ?2 \
                               AND notify_at IS NOT NULL",
                            params![session_id, failed_turn_id, notified_text, new_uuid()],
                        )?;
                        if updated == 0 {
                            return Ok(LimitNotificationCompletion::AlreadyNotified {
                                inbox_item_id: inbox_id,
                            });
                        }
                        let title = limit_reset_inbox_title(&session);
                        let inserted = tx.execute(
                            "INSERT INTO inbox_items ( \
                                 id, kind, status, priority, notify, title, body, project_id, \
                                 session_id, attempts, created_at, updated_at, resolved_at, \
                                 resolution \
                             ) \
                             SELECT ?1, 'message', 'open', 'normal', 'needs_you', ?2, NULL, ?3, \
                                    ?4, 1, ?5, ?5, NULL, NULL \
                             WHERE NOT EXISTS (SELECT 1 FROM inbox_items WHERE id = ?1)",
                            params![
                                inbox_id,
                                title,
                                session.project_id,
                                session.id,
                                notified_text
                            ],
                        )?;
                        if inserted > 0 {
                            let item = get_inbox_item_on_conn(tx, &inbox_id)?;
                            append_event_on_conn(
                                tx,
                                Some(session_id),
                                "inbox.created",
                                &json!({ "item": item }),
                            )?;
                        }
                        append_event_on_conn(
                            tx,
                            Some(session_id),
                            "session.updated",
                            &json!({ "session": serialize_session_record_value(&session)? }),
                        )?;
                        Ok(LimitNotificationCompletion::Notified {
                            session,
                            inbox_item_id: inbox_id,
                            inbox_created: inserted > 0,
                            notified_at: now,
                        })
                    }
                }
            })
        })
    }

    pub fn cancel_limit_reservation(
        &self,
        session_id: &str,
        failed_turn_id: &str,
    ) -> Result<CancelLimitReservationOutcome, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_session_on_conn(tx, session_id)?;
                if is_limit_resume_started_on_conn(tx, session_id, failed_turn_id)? {
                    return Err(already_started_conflict());
                }
                if is_limit_notification_notified_on_conn(tx, session_id, failed_turn_id)? {
                    return Err(already_notified_conflict());
                }
                if !limit_streak_on_conn(tx, session_id)?
                    .is_some_and(|streak| streak.last_turn_id == failed_turn_id)
                {
                    return Err(not_pending_conflict());
                }
                let next_rev = new_uuid();
                let closed_resume = tx.execute(
                    "UPDATE session_limit_resumes \
                     SET resume_at = NULL, reason = ?3, revision = ?4, single_exec_grant = 0 \
                     WHERE session_id = ?1 AND failed_turn_id = ?2 AND resume_at IS NOT NULL",
                    params![
                        session_id,
                        failed_turn_id,
                        LimitResumeReason::Cancelled.as_str(),
                        next_rev
                    ],
                )?;
                let closed_notification = tx.execute(
                    "UPDATE session_limit_notifications \
                     SET notify_at = NULL, notified_at = NULL, reason = ?3, revision = ?4, \
                         single_notify_grant = 0 \
                     WHERE session_id = ?1 AND failed_turn_id = ?2 AND notify_at IS NOT NULL",
                    params![
                        session_id,
                        failed_turn_id,
                        LimitNotificationReason::Cancelled.as_str(),
                        new_uuid()
                    ],
                )?;
                if closed_resume > 0 || closed_notification > 0 {
                    emit_session_updated_on_conn(tx, session_id)?;
                    return Ok(CancelLimitReservationOutcome::Cancelled {
                        failed_turn_id: failed_turn_id.to_string(),
                    });
                }
                let already_cancelled: bool = tx.query_row(
                    "SELECT EXISTS( \
                         SELECT 1 FROM session_limit_resumes \
                         WHERE session_id = ?1 AND failed_turn_id = ?2 AND reason = ?3 \
                     ) OR EXISTS( \
                         SELECT 1 FROM session_limit_notifications \
                         WHERE session_id = ?1 AND failed_turn_id = ?2 AND reason = ?4 \
                     )",
                    params![
                        session_id,
                        failed_turn_id,
                        LimitResumeReason::Cancelled.as_str(),
                        LimitNotificationReason::Cancelled.as_str(),
                    ],
                    |row| row.get(0),
                )?;
                if already_cancelled {
                    return Ok(CancelLimitReservationOutcome::AlreadyCancelled {
                        failed_turn_id: failed_turn_id.to_string(),
                    });
                }
                Err(not_pending_conflict())
            })
        })
    }

    pub fn pending_limit_change(
        &self,
        session_id: &str,
        failed_turn_id: &str,
    ) -> Result<Option<PendingLimitChange>, DbError> {
        self.with_conn(|conn| {
            let Some(streak) = limit_streak_on_conn(conn, session_id)?
                .filter(|streak| streak.last_turn_id == failed_turn_id)
            else {
                return Ok(None);
            };
            let (source, revision, estop_epoch, provenance) = match (
                reservation_on_conn(conn, session_id, failed_turn_id)?,
                notification_on_conn(conn, session_id, failed_turn_id)?,
            ) {
                (Some(row), None) => (
                    LimitReservationTargetMode::AutoResume,
                    row.revision,
                    row.estop_epoch,
                    row.provenance,
                ),
                (None, Some(row)) => (
                    LimitReservationTargetMode::Notify,
                    row.revision,
                    row.estop_epoch,
                    row.provenance,
                ),
                _ => return Ok(None),
            };
            Ok(Some(PendingLimitChange {
                source,
                revision,
                estop_epoch,
                provenance,
                attempts_exhausted: streak.failures > MAX_CONSECUTIVE_LIMIT_FAILURES,
            }))
        })
    }

    pub fn change_limit_reservation(
        &self,
        input: ChangeLimitReservationInput<'_>,
    ) -> Result<ChangedLimitReservation, DbError> {
        let ChangeLimitReservationInput {
            session_id,
            failed_turn_id,
            mode,
            expected_revision,
            now,
            account_of,
        } = input;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_session_on_conn(tx, session_id)?;
                if is_limit_resume_started_on_conn(tx, session_id, failed_turn_id)? {
                    return Err(already_started_conflict());
                }
                if is_limit_notification_notified_on_conn(tx, session_id, failed_turn_id)? {
                    return Err(already_notified_conflict());
                }
                if expected_revision.trim().is_empty() {
                    return Err(not_pending_conflict());
                }
                let Some(streak) = limit_streak_on_conn(tx, session_id)?
                    .filter(|streak| streak.last_turn_id == failed_turn_id)
                else {
                    return Err(not_pending_conflict());
                };
                let pending_resume = reservation_on_conn(tx, session_id, failed_turn_id)?;
                let pending_notification = notification_on_conn(tx, session_id, failed_turn_id)?;

                let (scheduled_at, estop_epoch, target, provenance, turn_wake, from_resume) =
                    match (pending_resume, pending_notification) {
                        (Some(res), None) => {
                            if res.revision != expected_revision {
                                return Err(not_pending_conflict());
                            }
                            if !matches!(
                                check_with_account_on_conn(tx, &res, now, account_of)?,
                                LimitResumeCheck::Ready(_)
                            ) {
                                return Err(not_pending_conflict());
                            }
                            (
                                res.resume_at,
                                res.estop_epoch,
                                res.target,
                                res.provenance,
                                res.turn_wake,
                                true,
                            )
                        }
                        (None, Some(notif)) => {
                            if notif.revision != expected_revision {
                                return Err(not_pending_conflict());
                            }
                            if !matches!(
                                check_notification_with_account_on_conn(
                                    tx,
                                    &notif,
                                    now,
                                    account_of,
                                )?,
                                LimitNotificationCheck::Ready(_)
                            ) {
                                return Err(not_pending_conflict());
                            }
                            (
                                notif.notify_at,
                                notif.estop_epoch,
                                notif.target,
                                notif.provenance,
                                notif.turn_wake,
                                false,
                            )
                        }
                        _ => return Err(not_pending_conflict()),
                    };

                match mode {
                    LimitReservationTargetMode::AutoResume => {
                        if streak.failures > MAX_CONSECUTIVE_LIMIT_FAILURES {
                            return Err(DbError::Conflict {
                                code: "attempts_exhausted",
                                message: "Consecutive usage-limit failures exceeded the auto-resume limit"
                                    .to_string(),
                            });
                        }
                        if from_resume {
                            clear_limit_notification_only_on_conn(tx, session_id)?;
                        } else {
                            tx.execute(
                                "UPDATE session_limit_notifications \
                                 SET notify_at = NULL, notified_at = NULL, reason = ?3, \
                                     revision = ?4, single_notify_grant = 0 \
                                 WHERE session_id = ?1 AND failed_turn_id = ?2",
                                params![
                                    session_id,
                                    failed_turn_id,
                                    LimitNotificationReason::AutoResumeActive.as_str(),
                                    new_uuid(),
                                ],
                            )?;
                        }
                        let new_revision = new_uuid();
                        tx.execute(
                            "INSERT OR REPLACE INTO session_limit_resumes \
                             (session_id, failed_turn_id, resume_at, reason, estop_epoch, \
                              provider, model, account_id, resolved_account_id, auth_generation, \
                              provenance, turn_wake, revision, single_exec_grant) \
                             VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1)",
                            params![
                                session_id,
                                failed_turn_id,
                                time_text(scheduled_at),
                                estop_epoch,
                                target.provider,
                                target.model,
                                target.account_id,
                                target.account.id,
                                target.account.auth_generation,
                                provenance,
                                turn_wake,
                                new_revision,
                            ],
                        )?;
                        emit_session_updated_on_conn(tx, session_id)?;
                        Ok(ChangedLimitReservation::AutoResume(
                            LimitResumeReservation {
                                session_id: session_id.to_string(),
                                failed_turn_id: failed_turn_id.to_string(),
                                resume_at: scheduled_at,
                                estop_epoch,
                                target,
                                provenance,
                                turn_wake,
                                revision: new_revision,
                                single_exec_grant: true,
                            },
                        ))
                    }
                    LimitReservationTargetMode::Notify => {
                        if from_resume {
                            tx.execute(
                                "UPDATE session_limit_resumes \
                                 SET resume_at = NULL, reason = ?3, revision = ?4, \
                                     single_exec_grant = 0 \
                                 WHERE session_id = ?1 AND failed_turn_id = ?2",
                                params![
                                    session_id,
                                    failed_turn_id,
                                    LimitResumeReason::NotifyOnly.as_str(),
                                    new_uuid(),
                                ],
                            )?;
                        } else {
                            clear_limit_resume_only_on_conn(tx, session_id)?;
                        }
                        let new_revision = new_uuid();
                        tx.execute(
                            "INSERT OR REPLACE INTO session_limit_notifications \
                             (session_id, failed_turn_id, notify_at, notified_at, reason, \
                              estop_epoch, provider, model, account_id, resolved_account_id, \
                              auth_generation, provenance, turn_wake, revision, \
                              single_notify_grant) \
                             VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, \
                                     ?12, 1)",
                            params![
                                session_id,
                                failed_turn_id,
                                time_text(scheduled_at),
                                estop_epoch,
                                target.provider,
                                target.model,
                                target.account_id,
                                target.account.id,
                                target.account.auth_generation,
                                provenance,
                                turn_wake,
                                new_revision,
                            ],
                        )?;
                        emit_session_updated_on_conn(tx, session_id)?;
                        Ok(ChangedLimitReservation::Notify(
                            LimitNotificationReservation {
                                session_id: session_id.to_string(),
                                failed_turn_id: failed_turn_id.to_string(),
                                notify_at: scheduled_at,
                                estop_epoch,
                                target,
                                provenance,
                                turn_wake,
                                revision: new_revision,
                                single_notify_grant: true,
                            },
                        ))
                    }
                }
            })
        })
    }

    pub fn close_pending_limit_reservations_for_global_downgrade(
        &self,
    ) -> Result<LimitReservationsClosed, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| close_pending_limit_reservations_on_tx(tx, true))
        })
    }

    pub fn close_pending_limit_reservations_for_legacy_auto_retry_off(
        &self,
        keep_notifications: bool,
    ) -> Result<LimitReservationsClosed, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                close_pending_limit_reservations_on_tx(tx, !keep_notifications)
            })
        })
    }

    pub fn append_limit_resume_turn(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        prompt: &str,
    ) -> Result<Value, DbError> {
        self.append_limit_resume_turn_inner(
            session_id,
            prompt,
            LimitResumeTakeGuard {
                failed_turn_id,
                now: Utc::now(),
                policy: LimitPolicyAccess::Mode(LimitResumeMode::AutoResume),
                account_of: None,
            },
        )
    }

    pub fn append_limit_resume_turn_with_access(
        &self,
        input: AppendLimitResumeTurnInput<'_>,
    ) -> Result<Value, DbError> {
        self.append_limit_resume_turn_inner(
            input.session_id,
            input.prompt,
            LimitResumeTakeGuard {
                failed_turn_id: input.failed_turn_id,
                now: input.now,
                policy: input.policy,
                account_of: Some(input.account_of),
            },
        )
    }

    fn append_limit_resume_turn_inner(
        &self,
        session_id: &str,
        prompt: &str,
        guard: LimitResumeTakeGuard<'_>,
    ) -> Result<Value, DbError> {
        let delivery = self.turn_material(session_id, guard.failed_turn_id)?;
        let material = delivery.as_ref().map(|found| &found.material);
        let turn = self.append_session_turn_resuming(
            session_id,
            &json!({ "text": prompt, "materialRef": material }),
            guard,
            TurnOrigin::Host,
        )?;
        if delivery.is_some_and(|found| found.started())
            && let Some(turn_id) = turn["turnId"].as_str()
            && let Some(next) = self.turn_material(session_id, turn_id)?
        {
            self.set_material_started(&next, true)?;
        }
        Ok(turn)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::settings::KNOWN_PROVIDER_IDS;
    use crate::write_sessions::{FailSessionTurnParams, FailSessionTurnWithLimitPlanParams};
    use crate::{
        NewPmSwarmSlice, NewPmWorkTask, PmWorkPlanInput, SliceMode, SliceProvenance,
        UsageInitiatorKind, WorkCompletion, plan_slice_request_id,
    };

    const RESETS_AT: &str = "2026-12-23T10:00:00Z";
    const MIGRATION: &str = "20261223010000_session_limit_resumes";
    const NOTIFICATIONS_MIGRATION: &str = "20261231090000_session_limit_notifications";

    struct Fixture {
        root: PathBuf,
        db: DeskDb,
    }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("af-limit-{}", crate::write::new_uuid()));
            std::fs::create_dir_all(&root).expect("fixture dir");
            let db = Self::open(&root);
            Self { root, db }
        }

        fn open(root: &std::path::Path) -> DeskDb {
            DeskDb::open(
                &root.join("agentflow.db"),
                Some(&crate::test_support::migrations_dir()),
            )
            .expect("open db")
        }

        fn restart(&mut self) {
            self.db.close().expect("close db");
            self.db = Self::open(&self.root);
        }

        fn chat(&self, provider: &str) -> String {
            let id = self
                .db
                .create_session(
                    &json!({ "provider": KNOWN_PROVIDER_IDS[0], "cwd": "/tmp" }),
                    UsageInitiatorKind::Unknown,
                )
                .expect("create chat")
                .0
                .id;
            self.db
                .with_conn(|conn| {
                    Ok(conn.execute(
                        "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                        [id.as_str(), provider],
                    )?)
                })
                .expect("store provider");
            assert_eq!(
                self.db.get_session(&id).expect("read chat").provider,
                provider
            );
            id
        }

        fn send(&self, sid: &str) -> (String, String) {
            let turn = self
                .db
                .append_session_turn_message(
                    sid,
                    "messages",
                    &json!({ "text": "go" }),
                    TurnOrigin::Owner,
                )
                .expect("send");
            let text = |key: &str| turn[key].as_str().expect("turn field").to_string();
            (text("threadId"), text("turnId"))
        }

        fn fail(&self, sid: &str, code: &str, limit: LimitFailure) -> String {
            let turn = self.send(sid);
            self.fail_turn(sid, turn, code, limit)
        }

        fn fail_turn(
            &self,
            sid: &str,
            (thread_id, turn_id): (String, String),
            code: &str,
            limit: LimitFailure,
        ) -> String {
            self.db
                .fail_session_turn_with_params(FailSessionTurnParams {
                    session_id: sid,
                    thread_id: &thread_id,
                    turn_id: &turn_id,
                    error_code: code,
                    error_message: "stopped",
                    file_evidence: None,
                    limit,
                })
                .expect("fail turn");
            turn_id
        }

        fn fail_with_plan(&self, sid: &str, code: &str, limit: LimitFailurePlan) -> String {
            let (thread_id, turn_id) = self.send(sid);
            self.db
                .fail_session_turn_with_limit_plan(FailSessionTurnWithLimitPlanParams {
                    session_id: sid,
                    thread_id: &thread_id,
                    turn_id: &turn_id,
                    error_code: code,
                    error_message: "stopped",
                    file_evidence: None,
                    limit,
                })
                .expect("fail turn with plan");
            turn_id
        }

        fn limit(
            &self,
            sid: &str,
            resume_at: Result<DateTime<Utc>, LimitResumeReason>,
        ) -> LimitFailure {
            let session = self.db.get_session(sid).expect("session");
            LimitFailure {
                resets_at: Some(RESETS_AT.to_string()),
                resume: Some(LimitResumeRequest {
                    resume_at,
                    target: LimitResumeTarget::new(&session, LimitResumeAccount::default()),
                    provenance: "owner:1".to_string(),
                    turn_wake: None,
                }),
            }
        }

        fn notify_plan(
            &self,
            sid: &str,
            notify_at: Result<DateTime<Utc>, LimitNotificationReason>,
        ) -> LimitFailurePlan {
            let session = self.db.get_session(sid).expect("session");
            LimitFailurePlan {
                resets_at: Some(RESETS_AT.to_string()),
                action: LimitFailureAction::Notify(LimitNotificationRequest {
                    notify_at,
                    target: LimitResumeTarget::new(&session, LimitResumeAccount::default()),
                    provenance: "owner:1".to_string(),
                    turn_wake: None,
                }),
            }
        }

        fn hit_limit(
            &self,
            sid: &str,
            resume_at: Result<DateTime<Utc>, LimitResumeReason>,
        ) -> String {
            self.fail(sid, USAGE_LIMIT_CODE, self.limit(sid, resume_at))
        }

        fn hit_limit_notify(
            &self,
            sid: &str,
            notify_at: Result<DateTime<Utc>, LimitNotificationReason>,
        ) -> String {
            self.fail_with_plan(sid, USAGE_LIMIT_CODE, self.notify_plan(sid, notify_at))
        }

        fn change_model(&self, sid: &str, model: Value) {
            self.db
                .update_session(sid, &json!({ "model": model }))
                .expect("change model");
        }

        fn view(&self, sid: &str) -> Value {
            self.db
                .limit_resume_view(sid, true, same_account)
                .expect("view")
        }

        fn check(&self, sid: &str, failed_turn_id: &str, now: DateTime<Utc>) -> LimitResumeCheck {
            self.db
                .check_limit_resume(sid, failed_turn_id, now, same_account)
                .expect("check")
        }

        fn turn_statuses(&self, sid: &str) -> Vec<String> {
            self.db
                .list_turns(sid)
                .expect("turns")
                .into_iter()
                .map(|turn| turn.status)
                .collect()
        }

        fn is_scheduled(&self, sid: &str) -> bool {
            self.view(sid)["state"] == "scheduled"
        }

        fn assert_never_resumes(&self, sid: &str, failed_turn_id: &str, label: &str) {
            let before = self.turn_statuses(sid);
            let refused = self
                .db
                .append_limit_resume_turn(sid, failed_turn_id, "continue");
            assert!(
                matches!(
                    refused,
                    Err(DbError::Conflict {
                        code: "limit_resume_gone" | "session_archived",
                        ..
                    })
                ),
                "{label}: {refused:?}"
            );
            assert_eq!(self.turn_statuses(sid), before, "{label}");
            assert_eq!(
                self.db.next_limit_resume_except(&[]).expect("next"),
                None,
                "{label}"
            );
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn same_account(
        _: &SessionRecord,
        _: &[Value],
        _: Option<Option<String>>,
    ) -> Option<LimitResumeAccount> {
        Some(LimitResumeAccount::default())
    }

    fn in_one_hour() -> DateTime<Utc> {
        Utc::now() + TimeDelta::hours(1)
    }

    #[test]
    fn a_scheduled_resume_survives_restarts_and_starts_one_turn_for_every_provider() {
        let mut fx = Fixture::new();
        for provider in KNOWN_PROVIDER_IDS.iter().copied().chain(["acme-local"]) {
            let sid = fx.chat(provider);
            assert_eq!(fx.view(&sid), Value::Null, "{provider}");
            let resume_at = in_one_hour();
            let failed_turn_id = fx.hit_limit(&sid, Ok(resume_at));
            let initial = fx.view(&sid);
            let revision = initial["revision"]
                .as_str()
                .filter(|rev| !rev.is_empty())
                .expect("revision")
                .to_string();
            let scheduled = json!({
                "state": "scheduled",
                "failedTurnId": failed_turn_id,
                "resumeAt": time_text(resume_at),
                "reason": null,
                "revision": revision,
            });
            assert_eq!(initial, scheduled, "{provider}");

            fx.restart();
            assert_eq!(fx.view(&sid), scheduled, "{provider}");
            let turns = fx.db.list_turns(&sid).expect("turns");
            let error = turns[0].error.as_ref().expect("turn error");
            assert_eq!(error["resetsAt"], RESETS_AT, "{provider}");
            let items = fx.db.list_items(&sid).expect("items");
            let error_item = items
                .iter()
                .find(|record| record.item["kind"] == "error")
                .expect("error item");
            assert_eq!(
                error_item.item["error"]["resetsAt"], RESETS_AT,
                "{provider}"
            );

            let turn = fx
                .db
                .append_limit_resume_turn(&sid, &failed_turn_id, "continue")
                .expect("resume");
            assert_eq!(turn["status"], "running", "{provider}");
            assert_eq!(fx.view(&sid), Value::Null, "{provider}");
            fx.assert_never_resumes(&sid, &failed_turn_id, provider);

            fx.restart();
            assert_eq!(fx.turn_statuses(&sid), ["failed", "interrupted"]);
            fx.assert_never_resumes(&sid, &failed_turn_id, provider);
        }
    }

    #[test]
    fn a_resumed_turn_keeps_the_material_and_whether_it_started() {
        let fx = Fixture::new();
        for started in [false, true] {
            let sid = fx.chat("acme-local");
            let raw =
                json!({ "id": "m-1", "projectId": "p-1", "sha256": "ab", "kind": "document" });
            let sent = fx
                .db
                .append_session_turn_message(
                    &sid,
                    "messages",
                    &json!({ "text": "go", "materialRef": raw }),
                    TurnOrigin::Owner,
                )
                .expect("send");
            let text = |key: &str| sent[key].as_str().expect("turn field").to_string();
            let delivery = fx
                .db
                .turn_material(&sid, &text("turnId"))
                .expect("load")
                .expect("material");
            fx.db
                .set_material_started(&delivery, started)
                .expect("mark start");
            let failed_turn_id = fx.fail_turn(
                &sid,
                (text("threadId"), text("turnId")),
                USAGE_LIMIT_CODE,
                fx.limit(&sid, Ok(in_one_hour())),
            );

            let resumed = fx
                .db
                .append_limit_resume_turn(&sid, &failed_turn_id, "continue")
                .expect("resume");
            let next = fx
                .db
                .turn_material(&sid, resumed["turnId"].as_str().expect("turnId"))
                .expect("load")
                .expect("carried material");
            assert_eq!(next.material, delivery.material, "{started}");
            assert_eq!(next.started(), started);
        }
    }

    #[test]
    fn an_emergency_stop_is_saved_on_running_turns_with_the_stop_itself() {
        let fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let (_, turn_id) = fx.send(&sid);
        fx.db.set_estop_with_expired_approvals(true).expect("estop");
        let stop_reason: Option<String> = fx
            .db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT stop_reason FROM turns WHERE id = ?1",
                    [&turn_id],
                    |r| r.get(0),
                )?)
            })
            .expect("running turn");
        assert_eq!(stop_reason.as_deref(), Some("policy_stop"));
    }

    #[test]
    fn stopping_a_chat_closes_its_resume_for_good() {
        type Step = fn(&DeskDb, &str);
        fn act(db: &DeskDb, sid: &str, action: &str) {
            db.append_session_turn_message(sid, action, &json!({}), TurnOrigin::Owner)
                .expect("control action");
        }
        fn archive(db: &DeskDb, sid: &str, archived: bool) {
            db.set_session_archived(sid, archived).expect("archive");
        }
        fn estop(db: &DeskDb, enabled: bool) {
            db.set_estop_with_expired_approvals(enabled).expect("estop");
        }
        let cases: [(&str, Step, Step); 4] = [
            ("interrupt", |db, sid| act(db, sid, "interrupt"), |_, _| {}),
            ("stop", |db, sid| act(db, sid, "stop"), |_, _| {}),
            (
                "archive",
                |db, sid| archive(db, sid, true),
                |db, sid| archive(db, sid, false),
            ),
            ("estop", |db, _| estop(db, true), |db, _| estop(db, false)),
        ];
        for (label, stop, undo) in cases {
            let fx = Fixture::new();
            let sid = fx.chat("acme-local");
            let failed_turn_id = fx.hit_limit(&sid, Ok(in_one_hour()));
            fx.db
                .update_session(&sid, &json!({ "title": "renamed" }))
                .expect("rename");
            assert!(fx.is_scheduled(&sid), "{label}: a rename is not a stop");

            for step in [stop, undo] {
                step(&fx.db, &sid);
                let view = fx.view(&sid);
                assert_eq!(view["state"], "not_scheduled", "{label}");
                assert_eq!(view["reason"], "stopped", "{label}");
                assert_eq!(view["resumeAt"], Value::Null, "{label}");
                fx.assert_never_resumes(&sid, &failed_turn_id, label);
            }
        }
    }

    #[test]
    fn an_af_run_chat_keeps_its_resume_after_the_emergency_stop_is_lifted() {
        let fx = Fixture::new();
        let bound = fx.chat("acme-local");
        let failed_turn_id = fx.hit_limit(&bound, Ok(in_one_hour()));
        fx.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET af_run = 'run-1' WHERE id = ?1",
                    [&bound],
                )?;
                Ok(())
            })
            .expect("bind run");
        let check = || fx.check(&bound, &failed_turn_id, Utc::now());

        fx.db
            .set_estop_with_expired_approvals(true)
            .expect("estop on");
        assert!(matches!(
            check(),
            LimitResumeCheck::Refused(LimitResumeReason::Stopped)
        ));
        assert_eq!(fx.view(&bound)["reason"], "stopped");
        fx.db
            .set_estop_with_expired_approvals(false)
            .expect("estop off");
        assert!(fx.is_scheduled(&bound));
        assert!(matches!(check(), LimitResumeCheck::Ready(_)));
    }

    #[test]
    fn a_work_task_closed_after_the_check_gets_no_resumed_turn() {
        let fx = Fixture::new();
        let now = time_text(Utc::now());
        fx.db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at) \
                     VALUES ('p-work', 'local', 'p-work', 'p-work', '/tmp/p-work', ?1, ?1)",
                    [&now],
                )?;
                Ok(())
            })
            .expect("project");
        let pm = fx
            .db
            .create_session(
                &json!({ "projectId": "p-work", "role": "pm", "provider": "claude" }),
                UsageInitiatorKind::Owner,
            )
            .expect("pm session")
            .0
            .id;
        let tasks = ["first", "second"].map(|slice_ref| NewPmWorkTask {
            slice: NewPmSwarmSlice {
                slice_id: slice_ref.to_string(),
                project_id: "p-work".to_string(),
                mode: SliceMode::Plan,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: "[]".to_string(),
                plan_id: Some("plan-limit".to_string()),
                plan_sha: Some("sha-limit".to_string()),
                authorized_estop_epoch: 0,
                request_id: plan_slice_request_id("plan-limit", slice_ref, 0),
                pinned_provider: "claude".to_string(),
                pinned_model: "model-x".to_string(),
                pinned_effort: None,
            },
            completion: WorkCompletion::HumanApproval,
            kind: None,
            title: None,
            depends_on: Vec::new(),
        });
        fx.db
            .create_pm_work_plan(&PmWorkPlanInput {
                parent_session_id: &pm,
                project_id: "p-work",
                plan_id: "plan-limit",
                plan_sha: "sha-limit",
                body_json: "{}",
                tasks: &tasks,
            })
            .expect("plan");
        fx.db
            .decide_pm_batch("p-work", "plan-limit", "sha-limit", true, |_, _| Ok(()))
            .expect("approve");
        let sid = fx
            .db
            .start_pm_work_session("first", &[], "start")
            .expect("work session")
            .session_id
            .expect("session");
        let failed_turn_id = fx.hit_limit(&sid, Ok(in_one_hour()));
        assert!(matches!(
            fx.check(&sid, &failed_turn_id, Utc::now()),
            LimitResumeCheck::Ready(_)
        ));

        fx.db.archive_project("p-work").expect("remove project");

        let before = fx.turn_statuses(&sid);
        let refused = fx
            .db
            .append_limit_resume_turn(&sid, &failed_turn_id, "continue");
        assert!(
            matches!(
                refused,
                Err(DbError::Conflict {
                    code: "limit_resume_gone",
                    ..
                })
            ),
            "{refused:?}"
        );
        assert_eq!(fx.turn_statuses(&sid), before);
    }

    #[test]
    fn a_message_from_a_person_replaces_the_resume() {
        let fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let failed_turn_id = fx.hit_limit(&sid, Ok(in_one_hour()));
        fx.send(&sid);
        assert_eq!(fx.view(&sid), Value::Null);
        fx.assert_never_resumes(&sid, &failed_turn_id, "message");
    }

    #[test]
    fn a_resume_waits_at_most_a_day_past_its_time() {
        let fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let resume_at = Utc::now();
        let failed_turn_id = fx.hit_limit(&sid, Ok(resume_at));
        let check = |late: TimeDelta| fx.check(&sid, &failed_turn_id, resume_at + late);
        assert!(matches!(
            check(TimeDelta::hours(24) - TimeDelta::seconds(1)),
            LimitResumeCheck::Ready(_)
        ));
        assert!(matches!(
            check(TimeDelta::hours(24) + TimeDelta::seconds(1)),
            LimitResumeCheck::Refused(LimitResumeReason::Expired)
        ));

        fx.db
            .close_limit_resume(&sid, &failed_turn_id, LimitResumeReason::Expired)
            .expect("close");
        assert_eq!(fx.view(&sid)["reason"], "expired");
        fx.assert_never_resumes(&sid, &failed_turn_id, "expired");
    }

    #[test]
    fn a_resume_is_only_for_the_model_that_hit_the_limit() {
        let fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let failed_turn_id = fx.hit_limit(&sid, Ok(in_one_hour()));
        fx.change_model(&sid, json!("another-model"));
        assert_eq!(fx.view(&sid)["reason"], "account_changed");
        assert!(matches!(
            fx.check(&sid, &failed_turn_id, Utc::now()),
            LimitResumeCheck::Refused(LimitResumeReason::AccountChanged)
        ));
        fx.change_model(&sid, Value::Null);
        assert!(fx.is_scheduled(&sid));
    }

    #[test]
    fn a_model_picked_during_the_turn_is_not_the_one_that_hit_the_limit() {
        let fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let turn = fx.send(&sid);
        let limit = fx.limit(&sid, Ok(in_one_hour()));
        fx.change_model(&sid, json!("another-model"));
        let failed_turn_id = fx.fail_turn(&sid, turn, USAGE_LIMIT_CODE, limit);
        assert_eq!(fx.view(&sid)["reason"], "account_changed");
        assert!(matches!(
            fx.check(&sid, &failed_turn_id, Utc::now()),
            LimitResumeCheck::Refused(LimitResumeReason::AccountChanged)
        ));
        fx.change_model(&sid, Value::Null);
        assert!(fx.is_scheduled(&sid));
    }

    #[test]
    fn a_resume_that_cannot_happen_is_not_shown_as_scheduled() {
        let fx = Fixture::new();
        let limited_chat = |resume_at: DateTime<Utc>| {
            let sid = fx.chat("acme-local");
            fx.hit_limit(&sid, Ok(resume_at));
            sid
        };
        let late = limited_chat(Utc::now() - TimeDelta::hours(25));
        assert_eq!(fx.view(&late)["reason"], "expired");

        let stopped = limited_chat(in_one_hour());
        fx.db
            .update_session(&stopped, &json!({ "status": "stopped" }))
            .expect("stop");
        assert_eq!(fx.view(&stopped)["reason"], "stopped");

        let signed_in_again = limited_chat(in_one_hour());
        let account_views: [AccountOf; 2] = [
            |_, _, _| None,
            |_, _, _| {
                Some(LimitResumeAccount {
                    id: None,
                    auth_generation: Some(2),
                })
            },
        ];
        for account_of in account_views {
            let view = fx
                .db
                .limit_resume_view(&signed_in_again, true, account_of)
                .expect("view");
            assert_eq!(view["reason"], "account_changed");
            assert_eq!(view["resumeAt"], Value::Null);
        }
        assert!(fx.is_scheduled(&signed_in_again));
    }

    fn account_from_login(
        _: &SessionRecord,
        _: &[Value],
        login_in_use: Option<Option<String>>,
    ) -> Option<LimitResumeAccount> {
        Some(LimitResumeAccount {
            id: login_in_use.map(|login| login.unwrap_or_else(|| "host".to_string())),
            auth_generation: None,
        })
    }

    #[test]
    fn a_resume_is_checked_against_the_login_the_chat_was_using_for_every_provider() {
        let fx = Fixture::new();
        for provider in KNOWN_PROVIDER_IDS.iter().copied().chain(["acme-local"]) {
            let sid = fx.chat(provider);
            fx.hit_limit(&sid, Ok(in_one_hour()));
            let reason = || {
                fx.db
                    .limit_resume_view(&sid, true, account_from_login)
                    .expect("view")["reason"]
                    .clone()
            };
            assert_eq!(reason(), Value::Null, "{provider}");
            for login in [None, Some("acc-used")] {
                fx.db
                    .set_session_login_in_use(&sid, provider, login)
                    .expect("login in use");
                assert_eq!(reason(), "account_changed", "{provider} {login:?}");
            }
        }
    }

    #[test]
    fn the_fourth_limit_in_a_row_waits_for_a_person() {
        let fx = Fixture::new();
        let sid = fx.chat("acme-local");
        for _ in 0..3 {
            fx.hit_limit(&sid, Ok(in_one_hour()));
            assert!(fx.is_scheduled(&sid));
        }
        let failed_turn_id = fx.hit_limit(&sid, Ok(in_one_hour()));
        assert_eq!(fx.view(&sid)["reason"], "attempts_exhausted");
        fx.assert_never_resumes(&sid, &failed_turn_id, "fourth");

        fx.fail(&sid, "cli_failed", LimitFailure::default());
        assert_eq!(fx.view(&sid), Value::Null);
        fx.hit_limit(&sid, Ok(in_one_hour()));
        assert!(fx.is_scheduled(&sid));
    }

    #[test]
    fn a_limit_that_cannot_resume_keeps_its_reason() {
        let fx = Fixture::new();
        for reason in [
            LimitResumeReason::SettingOff,
            LimitResumeReason::ResetUnknown,
            LimitResumeReason::AccountChanged,
            LimitResumeReason::PolicyDenied,
        ] {
            let sid = fx.chat("acme-local");
            let failed_turn_id = fx.hit_limit(&sid, Err(reason));
            assert_eq!(fx.view(&sid)["reason"], reason.as_str());
            fx.assert_never_resumes(&sid, &failed_turn_id, reason.as_str());
        }

        let sid = fx.chat("acme-local");
        fx.hit_limit(&sid, Ok(in_one_hour()));
        let while_off = fx
            .db
            .limit_resume_view(&sid, false, same_account)
            .expect("view");
        assert_eq!(while_off["reason"], "setting_off");
        assert!(fx.is_scheduled(&sid));
    }

    #[test]
    fn the_earliest_resume_comes_first() {
        let fx = Fixture::new();
        let base = in_one_hour();
        let chats = [3, 1, 2].map(|minutes| {
            let sid = fx.chat("acme-local");
            let failed_turn_id = fx.hit_limit(&sid, Ok(base + TimeDelta::minutes(minutes)));
            (minutes, sid, failed_turn_id)
        });
        for expected in 1..=3 {
            let (_, sid, failed_turn_id) = chats
                .iter()
                .find(|(minutes, _, _)| *minutes == expected)
                .expect("chat");
            let next = fx
                .db
                .next_limit_resume_except(&[])
                .expect("next")
                .expect("scheduled");
            assert_eq!(&next.session_id, sid);
            fx.db
                .append_limit_resume_turn(sid, failed_turn_id, "continue")
                .expect("resume");
        }
        assert_eq!(fx.db.next_limit_resume_except(&[]).expect("next"), None);
    }

    #[test]
    fn archiving_a_project_closes_its_chat_resumes_for_good() {
        for provider in KNOWN_PROVIDER_IDS.iter().copied().chain(["acme-local"]) {
            let fx = Fixture::new();
            let now = time_text(Utc::now());
            fx.db
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at) \
                         VALUES ('p-arch', 'local', 'p-arch', 'p-arch', '/tmp/p-arch', ?1, ?1)",
                        [&now],
                    )?;
                    Ok(())
                })
                .expect("project");
            let sid = fx.chat(provider);
            fx.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE sessions SET project_id = 'p-arch' WHERE id = ?1",
                        [&sid],
                    )?;
                    Ok(())
                })
                .expect("attach project");
            let failed_turn_id = fx.hit_limit(&sid, Ok(in_one_hour()));
            assert!(fx.is_scheduled(&sid), "{provider}");

            let count_updated = |id: &str| -> i64 {
                fx.db
                    .with_conn(|conn| {
                        Ok(conn.query_row(
                            "SELECT COUNT(*) FROM events \
                             WHERE session_id = ?1 AND type = 'session.updated'",
                            [id],
                            |row| row.get(0),
                        )?)
                    })
                    .expect("events")
            };
            let updated_before = count_updated(&sid);
            fx.db.archive_project("p-arch").expect("archive project");
            assert_eq!(count_updated(&sid), updated_before + 1, "{provider}");
            for restored in [false, true] {
                if restored {
                    fx.db
                        .restore_registered_project("p-arch")
                        .expect("restore project");
                }
                let view = fx.view(&sid);
                assert_eq!(view["state"], "not_scheduled", "{provider} {restored}");
                assert_eq!(view["reason"], "stopped", "{provider} {restored}");
                assert_eq!(view["resumeAt"], Value::Null, "{provider} {restored}");
                fx.assert_never_resumes(&sid, &failed_turn_id, provider);
            }

            let late_sid = fx.chat(provider);
            fx.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE sessions SET project_id = 'p-arch' WHERE id = ?1",
                        [&late_sid],
                    )?;
                    Ok(())
                })
                .expect("attach project");
            let late_turn_id = fx.hit_limit(&late_sid, Ok(in_one_hour()));
            assert!(fx.is_scheduled(&late_sid), "{provider}");
            fx.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE projects SET archived_at = ?1 WHERE id = 'p-arch'",
                        [&now],
                    )?;
                    Ok(())
                })
                .expect("mark project archived");
            let view = fx.view(&late_sid);
            assert_eq!(view["state"], "not_scheduled", "{provider}");
            assert_eq!(view["reason"], "stopped", "{provider}");
            assert!(matches!(
                fx.check(&late_sid, &late_turn_id, Utc::now()),
                LimitResumeCheck::Refused(LimitResumeReason::Stopped)
            ));
            let before = fx.turn_statuses(&late_sid);
            assert!(matches!(
                fx.db
                    .append_limit_resume_turn(&late_sid, &late_turn_id, "continue"),
                Err(DbError::Conflict {
                    code: "limit_resume_gone",
                    ..
                })
            ));
            assert_eq!(fx.turn_statuses(&late_sid), before, "{provider}");
            fx.db
                .close_limit_resume(&late_sid, &late_turn_id, LimitResumeReason::Stopped)
                .expect("close refused");
            fx.assert_never_resumes(&late_sid, &late_turn_id, provider);

            let during_turn_sid = fx.chat(provider);
            fx.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE sessions SET project_id = 'p-arch' WHERE id = ?1",
                        [&during_turn_sid],
                    )?;
                    Ok(())
                })
                .expect("attach project");
            let during_turn_id = fx.hit_limit(&during_turn_sid, Ok(in_one_hour()));
            let view = fx.view(&during_turn_sid);
            assert_eq!(view["state"], "not_scheduled", "{provider}");
            assert_eq!(view["reason"], "stopped", "{provider}");
            fx.assert_never_resumes(&during_turn_sid, &during_turn_id, provider);
        }
    }

    #[test]
    fn an_existing_database_keeps_its_chats_and_gains_the_resume_table() {
        let mut fx = Fixture::new();
        let sid = fx.chat("acme-local");
        fx.fail(&sid, USAGE_LIMIT_CODE, LimitFailure::default());
        fx.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE turns SET error = json_remove(error, '$.resetsAt')",
                    [],
                )?;
                conn.execute_batch(
                    "DROP TABLE session_limit_notifications; \
                     DROP TABLE session_limit_resumes;",
                )?;
                let forgotten = conn.execute(
                    "DELETE FROM __drizzle_migrations WHERE name IN (?1, ?2)",
                    params![MIGRATION, NOTIFICATIONS_MIGRATION],
                )?;
                assert_eq!(forgotten, 2);
                Ok(())
            })
            .expect("previous schema");

        fx.restart();
        assert_eq!(fx.turn_statuses(&sid), ["failed"]);
        assert_eq!(fx.view(&sid)["reason"], "reset_unknown");
        fx.hit_limit(&sid, Ok(in_one_hour()));
        assert!(fx.is_scheduled(&sid));
        assert_eq!(fx.turn_statuses(&sid), ["failed", "failed"]);
    }

    #[test]
    fn upgrading_existing_resumes_assigns_revisions_and_adds_notifications_table() {
        let mut fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let resume_at = in_one_hour();
        let failed_turn_id = fx.hit_limit(&sid, Ok(resume_at));
        fx.db
            .with_conn(|conn| {
                conn.execute_batch(
                    "DROP TABLE session_limit_notifications; \
                     DROP TABLE session_limit_resumes; \
                     CREATE TABLE session_limit_resumes ( \
                         session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, \
                         failed_turn_id TEXT NOT NULL, \
                         resume_at TEXT, \
                         reason TEXT CHECK (reason IN ('setting_off','reset_unknown','attempts_exhausted','stopped','expired','account_changed','policy_denied')), \
                         estop_epoch INTEGER NOT NULL, \
                         provider TEXT NOT NULL, \
                         model TEXT, \
                         account_id TEXT, \
                         resolved_account_id TEXT, \
                         auth_generation INTEGER, \
                         provenance TEXT NOT NULL, \
                         turn_wake TEXT, \
                         CHECK ((resume_at IS NULL) <> (reason IS NULL)) \
                     );",
                )?;
                conn.execute(
                    "INSERT INTO session_limit_resumes \
                     (session_id, failed_turn_id, resume_at, estop_epoch, provider, provenance) \
                     VALUES (?1, ?2, ?3, 0, 'acme-local', 'owner:1')",
                    params![sid, failed_turn_id, time_text(resume_at)],
                )?;
                let forgotten = conn.execute(
                    "DELETE FROM __drizzle_migrations WHERE name = ?1",
                    [NOTIFICATIONS_MIGRATION],
                )?;
                assert_eq!(forgotten, 1);
                Ok(())
            })
            .expect("legacy schema");

        fx.restart();
        let migrated = fx
            .db
            .next_limit_resume_except(&[])
            .expect("next")
            .expect("migrated resume");
        assert_eq!(migrated.session_id, sid);
        assert_eq!(migrated.failed_turn_id, failed_turn_id);
        assert!(!migrated.revision.is_empty());
        assert!(!migrated.single_exec_grant);
        assert_eq!(
            fx.db
                .next_limit_notification_except(&[])
                .expect("notifications table"),
            None
        );
    }

    #[test]
    fn notification_reservations_are_independent_of_resumes_and_deliver_at_most_once() {
        let mut fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let notify_at = in_one_hour();
        let failed_turn_id = fx.hit_limit_notify(&sid, Ok(notify_at));

        assert_eq!(fx.db.next_limit_resume_except(&[]).expect("resumes"), None);
        let pending = fx
            .db
            .next_limit_notification_except(&[])
            .expect("notifications")
            .expect("pending notification");
        assert_eq!(pending.session_id, sid);
        assert_eq!(pending.failed_turn_id, failed_turn_id);
        assert!(!pending.revision.is_empty());
        assert!(pending.single_notify_grant);

        let views = fx
            .db
            .limit_session_views(
                &sid,
                LimitPolicyAccess::Mode(LimitResumeMode::Notify),
                same_account,
            )
            .expect("views");
        assert_eq!(views.limit_resume["state"], "not_scheduled");
        assert_eq!(views.limit_resume["reason"], "notify_only");
        assert_eq!(views.limit_notification["state"], "scheduled");
        assert_eq!(views.limit_notification["revision"], pending.revision);

        let unavailable = fx
            .db
            .limit_session_views(&sid, LimitPolicyAccess::Unavailable, same_account)
            .expect("unavailable views");
        assert_eq!(unavailable.limit_resume["state"], "not_scheduled");
        assert_eq!(unavailable.limit_resume["reason"], "policy_denied");
        assert_eq!(unavailable.limit_notification["state"], "not_scheduled");
        assert_eq!(unavailable.limit_notification["reason"], "policy_denied");
        assert!(matches!(
            fx.db
                .complete_limit_notification(
                    &sid,
                    &failed_turn_id,
                    notify_at,
                    LimitPolicyAccess::Unavailable,
                    same_account,
                )
                .expect("held"),
            LimitNotificationCompletion::Held
        ));

        fx.restart();
        let after_restart = fx
            .db
            .next_limit_notification_except(&[])
            .expect("after restart")
            .expect("still pending");
        assert_eq!(after_restart.revision, pending.revision);

        let completed = fx
            .db
            .complete_limit_notification(
                &sid,
                &failed_turn_id,
                notify_at,
                LimitPolicyAccess::Mode(LimitResumeMode::AutoResume),
                same_account,
            )
            .expect("complete");
        let expected_inbox_id = limit_reset_inbox_id(&sid, &failed_turn_id);
        assert!(matches!(
            completed,
            LimitNotificationCompletion::Notified {
                ref inbox_item_id,
                inbox_created: true,
                ..
            } if inbox_item_id == &expected_inbox_id
        ));
        assert_eq!(fx.turn_statuses(&sid), ["failed"]);

        let duplicate = fx
            .db
            .complete_limit_notification(
                &sid,
                &failed_turn_id,
                notify_at,
                LimitPolicyAccess::Mode(LimitResumeMode::Notify),
                same_account,
            )
            .expect("duplicate");
        assert!(matches!(
            duplicate,
            LimitNotificationCompletion::AlreadyNotified { ref inbox_item_id }
                if inbox_item_id == &expected_inbox_id
        ));

        let inbox_count: i64 = fx
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE inbox_items SET status = 'dismissed' WHERE id = ?1",
                    [&expected_inbox_id],
                )?;
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM inbox_items WHERE id = ?1",
                    [&expected_inbox_id],
                    |row| row.get(0),
                )?)
            })
            .expect("inbox count");
        assert_eq!(inbox_count, 1);

        let late_cancel = fx.db.cancel_limit_reservation(&sid, &failed_turn_id);
        assert!(matches!(
            late_cancel,
            Err(DbError::Conflict {
                code: "limit_resume_already_notified",
                ..
            })
        ));
        let late_change = fx.db.change_limit_reservation(ChangeLimitReservationInput {
            session_id: &sid,
            failed_turn_id: &failed_turn_id,
            mode: LimitReservationTargetMode::AutoResume,
            expected_revision: &pending.revision,
            now: notify_at,
            account_of: same_account,
        });
        assert!(matches!(
            late_change,
            Err(DbError::Conflict {
                code: "limit_resume_already_notified",
                ..
            })
        ));

        let fourth_sid = fx.chat("acme-local");
        let mut fourth_turn = String::new();
        for _ in 0..4 {
            fourth_turn = fx.hit_limit_notify(&fourth_sid, Ok(notify_at));
        }
        let fourth_notif = fx
            .db
            .next_limit_notification_except(&[])
            .expect("fourth notif")
            .expect("scheduled despite 4th failure");
        let refused_upgrade = fx.db.change_limit_reservation(ChangeLimitReservationInput {
            session_id: &fourth_sid,
            failed_turn_id: &fourth_turn,
            mode: LimitReservationTargetMode::AutoResume,
            expected_revision: &fourth_notif.revision,
            now: Utc::now(),
            account_of: same_account,
        });
        assert!(matches!(
            refused_upgrade,
            Err(DbError::Conflict {
                code: "attempts_exhausted",
                ..
            })
        ));
        assert!(
            fx.db
                .next_limit_notification_except(&[])
                .expect("still scheduled")
                .is_some()
        );
    }

    #[test]
    fn single_item_cancel_and_change_enforce_revisions_idempotency_and_late_conflicts() {
        let mut fx = Fixture::new();
        let sid = fx.chat("acme-local");
        let target_at = in_one_hour();
        let failed_turn_id = fx.hit_limit_notify(&sid, Ok(target_at));
        let initial_rev = fx
            .db
            .next_limit_notification_except(&[])
            .expect("notif")
            .expect("pending")
            .revision;

        let wrong_rev = fx.db.change_limit_reservation(ChangeLimitReservationInput {
            session_id: &sid,
            failed_turn_id: &failed_turn_id,
            mode: LimitReservationTargetMode::AutoResume,
            expected_revision: "stale-rev",
            now: Utc::now(),
            account_of: same_account,
        });
        assert!(matches!(
            wrong_rev,
            Err(DbError::Conflict {
                code: "limit_resume_not_pending",
                ..
            })
        ));

        let promoted = fx
            .db
            .change_limit_reservation(ChangeLimitReservationInput {
                session_id: &sid,
                failed_turn_id: &failed_turn_id,
                mode: LimitReservationTargetMode::AutoResume,
                expected_revision: &initial_rev,
                now: Utc::now(),
                account_of: same_account,
            })
            .expect("change to auto_resume");
        let ChangedLimitReservation::AutoResume(exec_res) = promoted else {
            panic!("expected auto_resume reservation");
        };
        assert_ne!(exec_res.revision, initial_rev);
        assert!(exec_res.single_exec_grant);
        assert_eq!(
            fx.db.next_limit_notification_except(&[]).expect("no notif"),
            None
        );

        assert!(matches!(
            fx.db
                .check_limit_resume_for_mode(
                    &sid,
                    &failed_turn_id,
                    Utc::now(),
                    LimitResumeMode::Notify,
                    same_account,
                )
                .expect("check under notify"),
            LimitResumeCheck::Ready(_)
        ));
        assert!(matches!(
            fx.db
                .check_limit_resume_for_mode(
                    &sid,
                    &failed_turn_id,
                    Utc::now(),
                    LimitResumeMode::Manual,
                    same_account,
                )
                .expect("check under manual"),
            LimitResumeCheck::Refused(LimitResumeReason::SettingOff)
        ));

        let demoted = fx
            .db
            .change_limit_reservation(ChangeLimitReservationInput {
                session_id: &sid,
                failed_turn_id: &failed_turn_id,
                mode: LimitReservationTargetMode::Notify,
                expected_revision: &exec_res.revision,
                now: Utc::now(),
                account_of: same_account,
            })
            .expect("change back to notify");
        let ChangedLimitReservation::Notify(notif_res) = demoted else {
            panic!("expected notify reservation");
        };
        assert_ne!(notif_res.revision, exec_res.revision);
        assert!(notif_res.single_notify_grant);
        assert_eq!(fx.db.next_limit_resume_except(&[]).expect("no exec"), None);

        let re_promoted = fx
            .db
            .change_limit_reservation(ChangeLimitReservationInput {
                session_id: &sid,
                failed_turn_id: &failed_turn_id,
                mode: LimitReservationTargetMode::AutoResume,
                expected_revision: &notif_res.revision,
                now: Utc::now(),
                account_of: same_account,
            })
            .expect("change to auto_resume again");
        let ChangedLimitReservation::AutoResume(exec_res_2) = re_promoted else {
            panic!("expected auto_resume");
        };

        let unavailable_admit =
            fx.db
                .append_limit_resume_turn_with_access(AppendLimitResumeTurnInput {
                    session_id: &sid,
                    failed_turn_id: &failed_turn_id,
                    prompt: "continue",
                    now: Utc::now(),
                    policy: LimitPolicyAccess::Unavailable,
                    account_of: same_account,
                });
        assert!(matches!(
            unavailable_admit,
            Err(DbError::Conflict {
                code: "limit_resume_policy_unavailable",
                ..
            })
        ));

        fx.db
            .append_limit_resume_turn_with_access(AppendLimitResumeTurnInput {
                session_id: &sid,
                failed_turn_id: &failed_turn_id,
                prompt: "continue",
                now: Utc::now(),
                policy: LimitPolicyAccess::Mode(LimitResumeMode::Notify),
                account_of: same_account,
            })
            .expect("admit with single_exec_grant");
        assert!(matches!(
            fx.db
                .append_limit_resume_turn_with_access(AppendLimitResumeTurnInput {
                    session_id: &sid,
                    failed_turn_id: &failed_turn_id,
                    prompt: "continue",
                    now: Utc::now(),
                    policy: LimitPolicyAccess::Mode(LimitResumeMode::AutoResume),
                    account_of: same_account,
                }),
            Err(DbError::Conflict {
                code: "limit_resume_gone",
                ..
            })
        ));
        assert!(matches!(
            fx.db.cancel_limit_reservation(&sid, &failed_turn_id),
            Err(DbError::Conflict {
                code: "limit_resume_already_started",
                ..
            })
        ));
        assert!(matches!(
            fx.db.change_limit_reservation(ChangeLimitReservationInput {
                session_id: &sid,
                failed_turn_id: &failed_turn_id,
                mode: LimitReservationTargetMode::Notify,
                expected_revision: &exec_res_2.revision,
                now: Utc::now(),
                account_of: same_account,
            }),
            Err(DbError::Conflict {
                code: "limit_resume_already_started",
                ..
            })
        ));

        let cancel_sid = fx.chat("acme-local");
        let cancel_turn = fx.hit_limit_notify(&cancel_sid, Ok(target_at));
        let cancel_rev = fx
            .db
            .next_limit_notification_except(&[])
            .expect("notif")
            .expect("pending")
            .revision;
        assert_eq!(
            fx.db
                .cancel_limit_reservation(&cancel_sid, &cancel_turn)
                .expect("cancel"),
            CancelLimitReservationOutcome::Cancelled {
                failed_turn_id: cancel_turn.clone()
            }
        );
        let events_after_first: i64 = fx
            .db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id = ?1",
                    [&cancel_sid],
                    |row| row.get(0),
                )?)
            })
            .expect("events");
        assert_eq!(
            fx.db
                .cancel_limit_reservation(&cancel_sid, &cancel_turn)
                .expect("idempotent cancel"),
            CancelLimitReservationOutcome::AlreadyCancelled {
                failed_turn_id: cancel_turn.clone()
            }
        );
        let events_after_second: i64 = fx
            .db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id = ?1",
                    [&cancel_sid],
                    |row| row.get(0),
                )?)
            })
            .expect("events");
        assert_eq!(events_after_first, events_after_second);

        fx.restart();
        assert_eq!(
            fx.db
                .next_limit_notification_except(&[])
                .expect("stays cancelled"),
            None
        );
        assert!(matches!(
            fx.db.change_limit_reservation(ChangeLimitReservationInput {
                session_id: &cancel_sid,
                failed_turn_id: &cancel_turn,
                mode: LimitReservationTargetMode::AutoResume,
                expected_revision: &cancel_rev,
                now: Utc::now(),
                account_of: same_account,
            }),
            Err(DbError::Conflict {
                code: "limit_resume_not_pending",
                ..
            })
        ));
    }

    #[test]
    fn global_downgrade_and_legacy_off_revoke_grants_while_pure_notify_survives_legacy_off() {
        let fx = Fixture::new();
        let target_at = in_one_hour();

        let granted_sid = fx.chat("acme-local");
        let granted_turn = fx.hit_limit_notify(&granted_sid, Ok(target_at));
        let granted_rev = fx
            .db
            .next_limit_notification_except(&[])
            .expect("notif")
            .expect("pending")
            .revision;
        fx.db
            .change_limit_reservation(ChangeLimitReservationInput {
                session_id: &granted_sid,
                failed_turn_id: &granted_turn,
                mode: LimitReservationTargetMode::AutoResume,
                expected_revision: &granted_rev,
                now: Utc::now(),
                account_of: same_account,
            })
            .expect("grant single exec");

        let pure_notify_sid = fx.chat("acme-local");
        let pure_notify_turn = fx.hit_limit_notify(&pure_notify_sid, Ok(target_at));

        let legacy_off = fx
            .db
            .close_pending_limit_reservations_for_legacy_auto_retry_off(true)
            .expect("legacy off keeping notify");
        assert_eq!(legacy_off.closed_resumes, 1);
        assert_eq!(legacy_off.closed_notifications, 0);
        assert_eq!(legacy_off.affected_session_ids, vec![granted_sid.clone()]);
        assert_eq!(
            fx.db.next_limit_resume_except(&[]).expect("no resumes"),
            None
        );
        let kept_notify = fx
            .db
            .next_limit_notification_except(&[])
            .expect("pure notify kept")
            .expect("still pending");
        assert_eq!(kept_notify.session_id, pure_notify_sid);
        assert_eq!(kept_notify.failed_turn_id, pure_notify_turn);
        assert_eq!(
            fx.db
                .limit_resume_view_for_policy(
                    &granted_sid,
                    LimitPolicyAccess::Mode(LimitResumeMode::Notify),
                    same_account,
                )
                .expect("granted view")["reason"],
            "setting_off"
        );

        let downgrade = fx
            .db
            .close_pending_limit_reservations_for_global_downgrade()
            .expect("global downgrade");
        assert_eq!(downgrade.closed_resumes, 0);
        assert_eq!(downgrade.closed_notifications, 1);
        assert_eq!(
            downgrade.affected_session_ids,
            vec![pure_notify_sid.clone()]
        );
        assert_eq!(
            fx.db
                .next_limit_notification_except(&[])
                .expect("no notifications"),
            None
        );
        assert_eq!(
            fx.db
                .limit_notification_view_for_policy(
                    &pure_notify_sid,
                    LimitPolicyAccess::Mode(LimitResumeMode::Manual),
                    same_account,
                )
                .expect("notify view")["reason"],
            "setting_off"
        );
    }

    #[test]
    fn manual_restart_recovery_and_stop_paths_clear_or_close_pending_notifications() {
        let fx = Fixture::new();
        let target_at = in_one_hour();

        let recovered_sid = fx.chat("acme-local");
        let recovered_turn = fx.hit_limit_notify(&recovered_sid, Ok(target_at));
        fx.db
            .resume_session_recovery(&recovered_sid)
            .expect("manual restart recovery");
        assert_eq!(
            fx.db.next_limit_notification_except(&[]).expect("cleared"),
            None
        );
        assert!(matches!(
            fx.db
                .complete_limit_notification(
                    &recovered_sid,
                    &recovered_turn,
                    target_at,
                    LimitPolicyAccess::Mode(LimitResumeMode::Notify),
                    same_account,
                )
                .expect("gone"),
            LimitNotificationCompletion::Gone
        ));

        let stopped_sid = fx.chat("acme-local");
        fx.hit_limit_notify(&stopped_sid, Ok(target_at));
        let bound_sid = fx.chat("acme-local");
        let bound_turn = fx.hit_limit_notify(&bound_sid, Ok(target_at));
        fx.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET af_run = 'run-1' WHERE id = ?1",
                    [&bound_sid],
                )?;
                Ok(())
            })
            .expect("bind run");
        fx.db
            .set_estop_with_expired_approvals(true)
            .expect("estop on");
        assert!(matches!(
            fx.db
                .check_limit_notification_for_mode(
                    &bound_sid,
                    &bound_turn,
                    Utc::now(),
                    LimitResumeMode::Notify,
                    same_account,
                )
                .expect("bound during estop"),
            LimitNotificationCheck::Refused(LimitNotificationReason::Stopped)
        ));
        fx.db
            .set_estop_with_expired_approvals(false)
            .expect("estop off");
        assert_eq!(
            fx.db
                .limit_notification_view_for_policy(
                    &stopped_sid,
                    LimitPolicyAccess::Mode(LimitResumeMode::Notify),
                    same_account,
                )
                .expect("stopped view")["reason"],
            "stopped"
        );
        assert!(matches!(
            fx.db
                .check_limit_notification_for_mode(
                    &bound_sid,
                    &bound_turn,
                    Utc::now(),
                    LimitResumeMode::Notify,
                    same_account,
                )
                .expect("bound after estop"),
            LimitNotificationCheck::Ready(_)
        ));
    }
}
