use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{SessionRecord, serialize_session_record_value};
use crate::pm_swarm::work::is_work_task_closed_on_conn;
use crate::read::get_session_on_conn;
use crate::settings::normalize_provider_id;
use crate::write::{append_event_on_conn, list_provider_accounts_on_conn, with_write_tx};
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};
use crate::write_sessions::{TurnOrigin, session_login_on_conn};

pub const USAGE_LIMIT_CODE: &str = "usage_limit_reached";
const MAX_CONSECUTIVE_LIMIT_FAILURES: usize = 3;
const MAX_LATENESS: TimeDelta = TimeDelta::hours(24);
const RESERVATION_COLUMNS: &str = "session_id, failed_turn_id, resume_at, estop_epoch, provider, \
     model, account_id, resolved_account_id, auth_generation, provenance, turn_wake";

pub use af_desk_db_core::LimitResumeReason;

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

#[derive(Debug, Clone, Default)]
pub struct LimitFailure {
    pub resets_at: Option<String>,
    pub resume: Option<LimitResumeRequest>,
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
}

#[derive(Debug, Clone)]
pub enum LimitResumeCheck {
    Ready(Box<SessionRecord>),
    Refused(LimitResumeReason),
    Gone,
}

fn time_text(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn row_to_reservation(row: &Row<'_>) -> rusqlite::Result<LimitResumeReservation> {
    let resume_at = DateTime::parse_from_rfc3339(&row.get::<_, String>(2)?)
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(err)))?
        .with_timezone(&Utc);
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
    })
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
    let is_stopped = crate::session_todos::is_session_or_project_archived_on_conn(conn, &session)?
        || session.status != "idle"
        || is_estop_on_conn(conn)?
        || (!session.is_af_bound() && estop_epoch_on_conn(conn)? != reservation.estop_epoch)
        || is_work_task_closed_on_conn(conn, &session.id)?;
    let refused = if is_stopped {
        Some(LimitResumeReason::Stopped)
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
    if let LimitResumeCheck::Ready(session) = &check {
        let accounts = list_provider_accounts_on_conn(conn)?;
        let provider = session.provider.trim().to_ascii_lowercase();
        let login_in_use =
            session_login_on_conn(conn, &session.id, normalize_provider_id(&provider))?;
        if account_of(session, &accounts, login_in_use).as_ref()
            != Some(&reservation.target.account)
        {
            return Ok(LimitResumeCheck::Refused(LimitResumeReason::AccountChanged));
        }
    }
    Ok(check)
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
    {
        Err(LimitResumeReason::Stopped)
    } else {
        request.resume_at.and_then(|at| {
            (streak.failures <= MAX_CONSECUTIVE_LIMIT_FAILURES)
                .then_some(at)
                .ok_or(LimitResumeReason::AttemptsExhausted)
        })
    };
    conn.execute(
        "INSERT OR REPLACE INTO session_limit_resumes \
         (session_id, failed_turn_id, resume_at, reason, estop_epoch, provider, model, \
          account_id, resolved_account_id, auth_generation, provenance, turn_wake) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
        ],
    )?;
    Ok(())
}

pub(crate) fn take_limit_resume_on_conn(
    conn: &Connection,
    session_id: &str,
    failed_turn_id: &str,
) -> Result<(), DbError> {
    let is_ready = match reservation_on_conn(conn, session_id, failed_turn_id)? {
        Some(reservation) => matches!(
            check_on_conn(conn, &reservation, Utc::now())?,
            LimitResumeCheck::Ready(_)
        ),
        None => false,
    };
    if !is_ready {
        return Err(DbError::Conflict {
            code: "limit_resume_gone",
            message: "The usage-limit resume is no longer scheduled".to_string(),
        });
    }
    clear_limit_resume_on_conn(conn, session_id)
}

pub(crate) fn clear_limit_resume_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM session_limit_resumes WHERE session_id = ?1",
        [session_id],
    )?;
    Ok(())
}

pub(crate) fn close_limit_resume_on_conn(
    conn: &Connection,
    session_id: &str,
    reason: LimitResumeReason,
) -> Result<bool, DbError> {
    let closed = conn.execute(
        "UPDATE session_limit_resumes SET resume_at = NULL, reason = ?2 \
         WHERE session_id = ?1 AND resume_at IS NOT NULL",
        params![session_id, reason.as_str()],
    )?;
    Ok(closed > 0)
}

pub(crate) fn close_project_limit_resumes_on_conn(
    conn: &Connection,
    project_id: &str,
    reason: LimitResumeReason,
) -> Result<(), DbError> {
    let session_ids = conn
        .prepare(
            "SELECT r.session_id FROM session_limit_resumes r \
             JOIN sessions s ON s.id = r.session_id \
             WHERE r.resume_at IS NOT NULL \
               AND s.project_id = ?1 \
               AND s.deleted_at IS NULL \
             ORDER BY r.session_id",
        )?
        .query_map([project_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for session_id in session_ids {
        end_limit_resume_on_conn(conn, &session_id, reason)?;
    }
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
    let session = get_session_on_conn(conn, session_id)?;
    append_event_on_conn(
        conn,
        Some(session_id),
        "session.updated",
        &json!({ "session": serialize_session_record_value(&session)? }),
    )?;
    Ok(())
}

pub(crate) fn stop_limit_resumes_on_estop_on_conn(conn: &Connection) -> Result<(), DbError> {
    let scheduled = conn
        .prepare("SELECT session_id FROM session_limit_resumes WHERE resume_at IS NOT NULL")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for session_id in scheduled {
        if !get_session_on_conn(conn, &session_id)?.is_af_bound() {
            close_limit_resume_on_conn(conn, &session_id, LimitResumeReason::Stopped)?;
        }
    }
    Ok(())
}

fn view_on_conn(
    conn: &Connection,
    session_id: &str,
    auto_retry: bool,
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
    let resume = match (
        reservation_on_conn(conn, session_id, &failed_turn_id)?,
        closed_reason,
    ) {
        (Some(reservation), _) => {
            match check_with_account_on_conn(conn, &reservation, Utc::now(), account_of)? {
                LimitResumeCheck::Ready(_) if auto_retry => Ok(reservation.resume_at),
                LimitResumeCheck::Ready(_) => {
                    Err(LimitResumeReason::SettingOff.as_str().to_string())
                }
                LimitResumeCheck::Refused(reason) => Err(reason.as_str().to_string()),
                LimitResumeCheck::Gone => return Ok(Value::Null),
            }
        }
        (None, Some(reason)) => Err(reason),
        (None, None) if streak.last_resets_at.is_some() => {
            Err(LimitResumeReason::PolicyDenied.as_str().to_string())
        }
        (None, None) => Err(LimitResumeReason::ResetUnknown.as_str().to_string()),
    };
    Ok(match resume {
        Ok(resume_at) => json!({
            "state": "scheduled",
            "failedTurnId": failed_turn_id,
            "resumeAt": time_text(resume_at),
            "reason": null,
        }),
        Err(reason) => json!({
            "state": "not_scheduled",
            "failedTurnId": failed_turn_id,
            "resumeAt": null,
            "reason": reason,
        }),
    })
}

impl DeskDb {
    pub fn limit_resume_view(
        &self,
        session_id: &str,
        auto_retry: bool,
        account_of: AccountOf,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| view_on_conn(conn, session_id, auto_retry, account_of))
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
                end_limit_resume_on_conn(tx, session_id, reason)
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
                clear_limit_resume_on_conn(tx, session_id)?;
            }
            Ok(())
        })
    }

    pub fn append_limit_resume_turn(
        &self,
        session_id: &str,
        failed_turn_id: &str,
        prompt: &str,
    ) -> Result<Value, DbError> {
        let delivery = self.turn_material(session_id, failed_turn_id)?;
        let material = delivery.as_ref().map(|found| &found.material);
        let turn = self.append_session_turn_resuming(
            session_id,
            &json!({ "text": prompt, "materialRef": material }),
            failed_turn_id,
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
    use crate::write_sessions::FailSessionTurnParams;
    use crate::{
        NewPmSwarmSlice, NewPmWorkTask, PmWorkPlanInput, SliceMode, SliceProvenance,
        UsageInitiatorKind, WorkCompletion, plan_slice_request_id,
    };

    const RESETS_AT: &str = "2026-12-23T10:00:00Z";
    const MIGRATION: &str = "20261223010000_session_limit_resumes";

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

        fn hit_limit(
            &self,
            sid: &str,
            resume_at: Result<DateTime<Utc>, LimitResumeReason>,
        ) -> String {
            self.fail(sid, USAGE_LIMIT_CODE, self.limit(sid, resume_at))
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
            let scheduled = json!({
                "state": "scheduled",
                "failedTurnId": failed_turn_id,
                "resumeAt": time_text(resume_at),
                "reason": null,
            });
            assert_eq!(fx.view(&sid), scheduled, "{provider}");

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
                conn.execute_batch("DROP TABLE session_limit_resumes;")?;
                let forgotten = conn.execute(
                    "DELETE FROM __drizzle_migrations WHERE name = ?1",
                    [MIGRATION],
                )?;
                assert_eq!(forgotten, 1);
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
}
