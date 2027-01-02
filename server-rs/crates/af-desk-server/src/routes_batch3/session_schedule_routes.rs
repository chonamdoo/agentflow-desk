use af_desk_db::session_schedules::{
    self as store, ACTIVE_SCHEDULES, Authority, DRAFT_CLOSED, DeleteSchedules, Draft, DraftState,
    DraftTiming, NewDraft, PauseReason, ProposedBy, REVISION_CONFLICT, Receipt, Request, Schedule,
    ScheduleEdit, ScheduleState,
};
use af_desk_db::write::{now_millis, sha256_lower_hex};
use af_desk_db::{DbError, DeskDb, SessionRecord};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

use crate::features::read_api::registry::Registry;
use crate::http_primitives::{db_error_response_opts, parse_query_map, run_db};
use crate::mobile_project_scope::session_in_scope;
use crate::policy_shadow::read_automations_globally_paused;
use crate::recall_scope::RecallProjectScope;
use crate::routes_batch3::limit_resume_routes::{
    is_mobile_readonly, may_write_session_reservation,
};
use crate::routes_batch3::{Batch3Context, request_read_scope};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::session_schedules::{
    Access, LIST_SCHEMA, ScheduleRuntime, TypedIn, authority_for, checked_prompt, checked_title,
    default_timezone, draft_view, next_runs, not_allowed, notify_changed, read_timing,
    require_allowed, run_view, schedule_view, typed_message,
};

const CONFIRMATION_REQUIRED: &str = "schedule_confirmation_required";
const DRAFT_CHANGED: &str = "schedule_draft_changed";
const DEFAULT_RUNS: usize = 20;
const MAX_RUNS: usize = 100;
const MAX_REQUEST_ID_BYTES: usize = 128;

type Reply = Response<Full<Bytes>>;

struct TimingFields {
    schedule: Option<Value>,
    schedule_text: Option<String>,
    timezone: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateDraftBody {
    source_message_id: Option<String>,
    title: Option<String>,
    prompt_md: String,
    schedule: Option<Value>,
    schedule_text: Option<String>,
    timezone: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditBody {
    expected_revision: String,
    title: Option<String>,
    prompt_md: Option<String>,
    schedule: Option<Value>,
    schedule_text: Option<String>,
    timezone: Option<String>,
    confirmed_next_runs_ms: Option<Vec<i64>>,
    confirmed_autonomy: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConfirmBody {
    expected_revision: String,
    confirmed_next_runs_ms: Vec<i64>,
    confirmed_autonomy: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActionBody {
    expected_revision: String,
}

enum Target {
    List,
    NewDraft,
    Draft(String),
    ConfirmDraft(String),
    Schedule(String),
    Pause(String),
    Resume(String),
    Run(String),
    Runs(String),
}

impl Target {
    fn parse(action: &str) -> Option<Self> {
        let parts: Vec<&str> = action.split('/').collect();
        if parts.iter().any(|part| part.is_empty()) {
            return None;
        }
        Some(match parts.as_slice() {
            ["schedules"] => Self::List,
            ["schedule-drafts"] => Self::NewDraft,
            ["schedule-drafts", id] => Self::Draft((*id).to_string()),
            ["schedule-drafts", id, "confirm"] => Self::ConfirmDraft((*id).to_string()),
            ["schedules", id] => Self::Schedule((*id).to_string()),
            ["schedules", id, "pause"] => Self::Pause((*id).to_string()),
            ["schedules", id, "resume"] => Self::Resume((*id).to_string()),
            ["schedules", id, "run"] => Self::Run((*id).to_string()),
            ["schedules", id, "runs"] => Self::Runs((*id).to_string()),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
enum Shown {
    Draft,
    Schedule,
    Deleted,
}

enum Refusal {
    Db(DbError),
    Current(DbError, Value),
}

impl From<DbError> for Refusal {
    fn from(err: DbError) -> Self {
        Self::Db(err)
    }
}

fn reply(ctx: &Batch3Context<'_>, status: StatusCode, body: &Value) -> Reply {
    json_response_opts(status, body, ctx.csp_host, ctx.skip_csp)
}

fn refusal_reply(ctx: &Batch3Context<'_>, refusal: Refusal) -> Reply {
    match refusal {
        Refusal::Current(DbError::Conflict { code, message }, extra) => {
            let mut body = json!({ "error": { "code": code, "message": message } });
            if let (Some(body), Value::Object(extra)) = (body.as_object_mut(), extra) {
                body.extend(extra);
            }
            reply(ctx, StatusCode::CONFLICT, &body)
        }
        Refusal::Db(err) | Refusal::Current(err, _) => {
            db_error_response_opts(err, ctx.csp_host, ctx.skip_csp)
        }
    }
}

fn invalid(message: &str) -> DbError {
    DbError::InvalidInput {
        code: "invalid_request",
        message: message.to_string(),
    }
}

struct Sent<T> {
    body: T,
    request_id: String,
    fingerprint: String,
}

fn parse_body<T: DeserializeOwned>(
    ctx: &Batch3Context<'_>,
    target: &str,
) -> Result<Sent<T>, DbError> {
    let mut raw: Value =
        serde_json::from_slice(ctx.body).map_err(|_| invalid("Invalid JSON body"))?;
    let fingerprint = sha256_lower_hex(format!("{target}\n{raw}").as_bytes());
    let request_id = match raw.as_object_mut().and_then(|raw| raw.remove("requestId")) {
        Some(Value::String(id)) => id,
        _ => String::new(),
    };
    check_request_id(&request_id)?;
    Ok(Sent {
        body: serde_json::from_value(raw).map_err(|err| invalid(&err.to_string()))?,
        request_id,
        fingerprint,
    })
}

fn check_request_id(raw: &str) -> Result<(), DbError> {
    if raw.is_empty()
        || raw.len() > MAX_REQUEST_ID_BYTES
        || raw.trim() != raw
        || raw.starts_with("agent-")
        || raw.chars().any(char::is_control)
    {
        return Err(invalid("requestId must be 1 to 128 plain characters"));
    }
    Ok(())
}

fn visible_session(
    db: &DeskDb,
    scope: &RecallProjectScope,
    sid: &str,
) -> Result<SessionRecord, DbError> {
    let missing = || DbError::NotFound {
        code: "session_not_found",
        message: format!("No such session {sid}"),
    };
    if scope.is_restricted() && !session_in_scope(db, &Registry::aliases(db)?, scope, sid)? {
        return Err(missing());
    }
    let session = db.get_session(sid)?;
    if session.wire_role().is_none() {
        return Err(missing());
    }
    Ok(session)
}

fn access_of(
    db: &DeskDb,
    session: &SessionRecord,
    actor: &str,
    may_write: bool,
) -> Result<(Access, Option<&'static str>), DbError> {
    if is_mobile_readonly(actor) {
        return Ok((Access::Read, Some("readonly_device")));
    }
    if !may_write {
        return Ok((Access::Read, Some("actor_not_allowed")));
    }
    Ok(match not_allowed(db, session)? {
        None => (Access::Manage, None),
        Some(reason) => (Access::StopOnly, Some(reason.as_str())),
    })
}

fn timing_of(
    db: &DeskDb,
    session: &SessionRecord,
    fields: TimingFields,
    now_ms: i64,
) -> Result<Option<DraftTiming>, DbError> {
    match fields {
        TimingFields {
            schedule: Some(_),
            schedule_text: Some(_),
            ..
        } => Err(invalid("Send either schedule or scheduleText")),
        TimingFields {
            schedule: Some(schedule),
            timezone: None,
            ..
        } => {
            next_runs(&schedule, now_ms)?;
            Ok(Some(DraftTiming::Ready(schedule)))
        }
        TimingFields {
            schedule_text: Some(text),
            timezone,
            ..
        } => {
            let zone = match timezone {
                Some(zone) => zone,
                None => default_timezone(db, session)?,
            };
            read_timing(&text, &zone, now_ms).map(Some)
        }
        TimingFields { timezone: None, .. } => Ok(None),
        TimingFields { .. } => Err(invalid("timezone goes with scheduleText")),
    }
}

fn confirm_conflict(code: &'static str) -> DbError {
    DbError::Conflict {
        code,
        message: "실행 시각이나 권한을 다시 확인해 주세요.".to_string(),
    }
}

struct Job {
    actor: String,
    data_dir: std::path::PathBuf,
    sid: String,
    fingerprint: String,
    request_id: String,
    may_write: bool,
    now_ms: i64,
}

impl Job {
    fn request(&self) -> Request<'_> {
        Request {
            session_id: &self.sid,
            request_id: &self.request_id,
            fingerprint: &self.fingerprint,
        }
    }

    fn earlier(&self, db: &DeskDb) -> Result<Option<Receipt>, DbError> {
        db.with_conn(|conn| store::earlier_receipt(conn, self.request()))
    }

    fn authority(&self, db: &DeskDb, session: &SessionRecord) -> Result<Authority, DbError> {
        authority_for(db, &self.data_dir, session, &self.actor)
    }

    fn draft_json(
        &self,
        db: &DeskDb,
        session: &SessionRecord,
        draft: &Draft,
    ) -> Result<Value, DbError> {
        let authority = self.authority(db, session)?;
        Ok(draft_view(draft, Some(&authority.autonomy), self.now_ms))
    }

    fn schedule_json(
        &self,
        db: &DeskDb,
        session: &SessionRecord,
        schedule: &Schedule,
    ) -> Result<Value, DbError> {
        let (access, _) = access_of(db, session, &self.actor, self.may_write)?;
        db.with_conn(|conn| schedule_view(conn, schedule, access, self.now_ms))
    }

    fn answer(
        &self,
        db: &DeskDb,
        receipt: &Receipt,
        shown: Shown,
    ) -> Result<(StatusCode, Value), Refusal> {
        let session = db.get_session(&self.sid)?;
        let mut body = json!({ "idempotentReplay": receipt.is_replay });
        match shown {
            Shown::Draft => {
                let draft =
                    db.with_conn(|conn| store::draft(conn, &self.sid, &receipt.result_id))?;
                body["draft"] = self.draft_json(db, &session, &draft)?;
            }
            Shown::Schedule => {
                let schedule =
                    db.with_conn(|conn| store::schedule(conn, &self.sid, &receipt.result_id))?;
                body["schedule"] = self.schedule_json(db, &session, &schedule)?;
            }
            Shown::Deleted => body["deletedScheduleId"] = json!(receipt.result_id),
        }
        Ok((StatusCode::OK, body))
    }

    fn with_current_draft(&self, db: &DeskDb, err: DbError, id: &str) -> Refusal {
        let read = || {
            let session = db.get_session(&self.sid)?;
            let draft = db.with_conn(|conn| store::draft(conn, &self.sid, id))?;
            let mut extra = json!({ "current": self.draft_json(db, &session, &draft)? });
            if let DraftState::Confirmed { schedule_id } = &draft.state {
                extra["scheduleId"] = json!(schedule_id);
            }
            Ok::<_, DbError>(extra)
        };
        match &err {
            DbError::Conflict { code, .. }
                if [REVISION_CONFLICT, DRAFT_CLOSED, DRAFT_CHANGED].contains(code) =>
            {
                match read() {
                    Ok(extra) => Refusal::Current(err, extra),
                    Err(_) => Refusal::Db(err),
                }
            }
            _ => Refusal::Db(err),
        }
    }

    fn with_current_schedule(&self, db: &DeskDb, err: DbError, id: &str) -> Refusal {
        let read = || {
            let session = db.get_session(&self.sid)?;
            let schedule = db.with_conn(|conn| store::schedule(conn, &self.sid, id))?;
            Ok::<_, DbError>(json!({ "current": self.schedule_json(db, &session, &schedule)? }))
        };
        match &err {
            DbError::Conflict { code, .. } if *code == REVISION_CONFLICT => match read() {
                Ok(extra) => Refusal::Current(err, extra),
                Err(_) => Refusal::Db(err),
            },
            _ => Refusal::Db(err),
        }
    }

    fn create_draft(&self, db: &DeskDb, body: CreateDraftBody) -> Result<Receipt, DbError> {
        if let Some(receipt) = self.earlier(db)? {
            return Ok(receipt);
        }
        let session = require_allowed(db, &self.sid)?;
        let source_message_id = match body.source_message_id.as_deref() {
            Some(id) => Some(typed_message(db, &self.sid, TypedIn::Message(id))?),
            None => None,
        };
        let prompt_md = checked_prompt(&body.prompt_md)?;
        let timing = timing_of(
            db,
            &session,
            TimingFields {
                schedule: body.schedule,
                schedule_text: body.schedule_text,
                timezone: body.timezone,
            },
            self.now_ms,
        )?
        .unwrap_or(DraftTiming::Ask(store::ScheduleQuestion::MissingCycle));
        let new = NewDraft {
            proposed_by: ProposedBy::Person,
            source_message_id,
            title: checked_title(body.title.as_deref(), &prompt_md)?,
            prompt_md,
            timing,
        };
        db.with_conn(|conn| store::create_draft(conn, self.request(), &new))
    }

    fn update_draft(&self, db: &DeskDb, id: &str, body: EditBody) -> Result<Receipt, DbError> {
        if let Some(receipt) = self.earlier(db)? {
            return Ok(receipt);
        }
        if body.confirmed_next_runs_ms.is_some() || body.confirmed_autonomy.is_some() {
            return Err(invalid("Confirm a draft at its confirm path"));
        }
        let session = require_allowed(db, &self.sid)?;
        let found = db.with_conn(|conn| store::draft(conn, &self.sid, id))?;
        let prompt_md = match body.prompt_md.as_deref() {
            Some(prompt) => checked_prompt(prompt)?,
            None => found.prompt_md,
        };
        let title = match body.title.as_deref() {
            Some(title) => checked_title(Some(title), &prompt_md)?,
            None => found.title,
        };
        let timing = timing_of(
            db,
            &session,
            TimingFields {
                schedule: body.schedule,
                schedule_text: body.schedule_text,
                timezone: body.timezone,
            },
            self.now_ms,
        )?
        .unwrap_or(found.timing);
        db.with_conn(|conn| {
            store::update_draft(
                conn,
                self.request(),
                id,
                &body.expected_revision,
                (&title, &prompt_md, &timing),
            )
        })
    }

    fn confirm_draft(&self, db: &DeskDb, id: &str, body: &ConfirmBody) -> Result<Receipt, DbError> {
        if let Some(receipt) = self.earlier(db)? {
            return Ok(receipt);
        }
        let session = require_allowed(db, &self.sid)?;
        let found = db.with_conn(|conn| store::draft(conn, &self.sid, id))?;
        let authority = self.authority(db, &session)?;
        let runs = match &found.timing {
            DraftTiming::Ready(schedule) => next_runs(schedule, self.now_ms)?,
            DraftTiming::Ask(_) => Vec::new(),
        };
        if found.state == DraftState::Open
            && found.revision == body.expected_revision
            && !runs.is_empty()
            && (runs != body.confirmed_next_runs_ms
                || authority.autonomy != body.confirmed_autonomy)
        {
            return Err(confirm_conflict(DRAFT_CHANGED));
        }
        let first = runs.first().copied().unwrap_or(self.now_ms);
        db.with_conn(|conn| {
            store::confirm_draft(
                conn,
                self.request(),
                id,
                &body.expected_revision,
                (&authority, first),
            )
        })
    }

    fn update_schedule(&self, db: &DeskDb, id: &str, body: EditBody) -> Result<Receipt, Refusal> {
        if let Some(receipt) = self.earlier(db)? {
            return Ok(receipt);
        }
        let session = require_allowed(db, &self.sid)?;
        let found = db.with_conn(|conn| store::schedule(conn, &self.sid, id))?;
        if found.revision != body.expected_revision {
            let err = DbError::Conflict {
                code: REVISION_CONFLICT,
                message: "다른 곳에서 예약이 바뀌었어요. 다시 확인해 주세요.".to_string(),
            };
            return Err(self.with_current_schedule(db, err, id));
        }
        let prompt_md = match body.prompt_md.as_deref() {
            Some(prompt) => checked_prompt(prompt)?,
            None => found.prompt_md.clone(),
        };
        let title = match body.title.as_deref() {
            Some(title) => checked_title(Some(title), &prompt_md)?,
            None => found.title.clone(),
        };
        let timing = timing_of(
            db,
            &session,
            TimingFields {
                schedule: body.schedule,
                schedule_text: body.schedule_text,
                timezone: body.timezone,
            },
            self.now_ms,
        )?;
        let schedule = match timing {
            None => found.schedule.clone(),
            Some(DraftTiming::Ready(schedule)) => schedule,
            Some(DraftTiming::Ask(question)) => {
                return Err(Refusal::Current(
                    DbError::Conflict {
                        code: "schedule_draft_incomplete",
                        message: "언제 반복할지 정해 주세요.".to_string(),
                    },
                    json!({ "questions": [{ "field": "schedule", "reason": question.as_str() }] }),
                ));
            }
        };
        let only_renamed = prompt_md == found.prompt_md
            && schedule == found.schedule
            && body.confirmed_next_runs_ms.is_none()
            && body.confirmed_autonomy.is_none();
        let reapproved = if only_renamed {
            None
        } else {
            let runs = next_runs(&schedule, self.now_ms)?;
            let authority = self.authority(db, &session)?;
            if body.confirmed_next_runs_ms.as_ref() != Some(&runs)
                || body.confirmed_autonomy.as_ref() != Some(&authority.autonomy)
            {
                return Err(Refusal::Current(
                    confirm_conflict(CONFIRMATION_REQUIRED),
                    json!({ "preview": {
                        "title": title,
                        "promptMd": prompt_md,
                        "schedule": schedule,
                        "nextRunsMs": runs,
                        "autonomy": authority.autonomy,
                    }}),
                ));
            }
            Some((authority, runs[0]))
        };
        db.with_conn(|conn| {
            store::update_schedule(
                conn,
                self.request(),
                id,
                &body.expected_revision,
                &ScheduleEdit {
                    title,
                    prompt_md,
                    schedule,
                    reapproved,
                },
            )
        })
        .map_err(|err| self.with_current_schedule(db, err, id))
    }

    fn set_paused(
        &self,
        db: &DeskDb,
        id: &str,
        expected_revision: &str,
        paused: bool,
    ) -> Result<Receipt, DbError> {
        if let Some(receipt) = self.earlier(db)? {
            return Ok(receipt);
        }
        let found = db.with_conn(|conn| store::schedule(conn, &self.sid, id))?;
        let state = match (paused, found.state) {
            (true, ScheduleState::Paused(reason)) => ScheduleState::Paused(reason),
            (true, ScheduleState::Active { .. }) => ScheduleState::Paused(PauseReason::User),
            (false, ScheduleState::Active { next_slot_ms }) => {
                ScheduleState::Active { next_slot_ms }
            }
            (false, ScheduleState::Paused(_)) => {
                require_allowed(db, &self.sid)?;
                ScheduleState::Active {
                    next_slot_ms: next_runs(&found.schedule, self.now_ms)?[0],
                }
            }
        };
        db.with_conn(|conn| {
            store::set_schedule_state(conn, self.request(), id, expected_revision, state)
        })
    }
}

pub async fn handle_session_schedule_route(
    method: &Method,
    sid: &str,
    action: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Reply> {
    let target = Target::parse(action)?;
    let scope = request_read_scope(ctx);
    let sid_read = sid.to_string();
    if let Err(err) = run_db(ctx.db, move |db| {
        visible_session(db, &scope, &sid_read).map(|_| ())
    })
    .await
    {
        return Some(refusal_reply(ctx, err.into()));
    }
    let may_write = may_write_session_reservation(ctx);
    let result = match (method, target) {
        (&Method::GET, Target::List) => list(ctx, sid, may_write).await,
        (&Method::GET, Target::Schedule(id)) => detail(ctx, sid, id, may_write).await,
        (&Method::GET, Target::Runs(id)) => runs(ctx, sid, id).await,
        (&Method::GET, _) => return None,
        (method, target) => {
            if !may_write {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "This actor cannot change conversation schedules",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            write(method, ctx, sid, action, target).await?
        }
    };
    Some(match result {
        Ok((status, body)) => reply(ctx, status, &body),
        Err(refusal) => refusal_reply(ctx, refusal),
    })
}

async fn run_job<T: Send + 'static>(
    ctx: &Batch3Context<'_>,
    f: impl FnOnce(&DeskDb) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, Refusal> {
    run_db(ctx.db, move |db| Ok(f(db))).await?
}

fn new_job(ctx: &Batch3Context<'_>, sid: &str, request_id: &str, fingerprint: String) -> Job {
    Job {
        actor: ctx.actor.to_string(),
        data_dir: ctx.data_dir.to_path_buf(),
        sid: sid.to_string(),
        fingerprint,
        request_id: request_id.to_string(),
        may_write: may_write_session_reservation(ctx),
        now_ms: now_millis(),
    }
}

type Answer = Result<(StatusCode, Value), Refusal>;

async fn write(
    method: &Method,
    ctx: &Batch3Context<'_>,
    sid: &str,
    action: &str,
    target: Target,
) -> Option<Answer> {
    let path = format!("{method} {action}");
    let answer = match (method, target) {
        (&Method::POST, Target::NewDraft) => {
            change(ctx, sid, &path, Shown::Draft, |job, db, body| {
                job.create_draft(db, body).map_err(Refusal::from)
            })
            .await
        }
        (&Method::PATCH, Target::Draft(id)) => {
            change(ctx, sid, &path, Shown::Draft, move |job, db, body| {
                job.update_draft(db, &id, body)
                    .map_err(|err| job.with_current_draft(db, err, &id))
            })
            .await
        }
        (&Method::DELETE, Target::Draft(id)) => {
            change(
                ctx,
                sid,
                &path,
                Shown::Draft,
                move |job, db, body: ActionBody| {
                    db.with_conn(|conn| {
                        store::cancel_draft(conn, job.request(), &id, &body.expected_revision)
                    })
                    .map_err(|err| job.with_current_draft(db, err, &id))
                },
            )
            .await
        }
        (&Method::POST, Target::ConfirmDraft(id)) => {
            change(ctx, sid, &path, Shown::Schedule, move |job, db, body| {
                job.confirm_draft(db, &id, &body)
                    .map_err(|err| job.with_current_draft(db, err, &id))
            })
            .await
        }
        (&Method::PATCH, Target::Schedule(id)) => {
            change(ctx, sid, &path, Shown::Schedule, move |job, db, body| {
                job.update_schedule(db, &id, body)
            })
            .await
        }
        (&Method::DELETE, Target::Schedule(id)) => {
            change(
                ctx,
                sid,
                &path,
                Shown::Deleted,
                move |job, db, body: ActionBody| {
                    db.with_conn(|conn| {
                        store::delete_schedule(conn, job.request(), &id, &body.expected_revision)
                    })
                    .map_err(|err| job.with_current_schedule(db, err, &id))
                },
            )
            .await
        }
        (&Method::POST, Target::Pause(id)) => {
            change(
                ctx,
                sid,
                &path,
                Shown::Schedule,
                move |job, db, body: ActionBody| {
                    job.set_paused(db, &id, &body.expected_revision, true)
                        .map_err(|err| job.with_current_schedule(db, err, &id))
                },
            )
            .await
        }
        (&Method::POST, Target::Resume(id)) => {
            change(
                ctx,
                sid,
                &path,
                Shown::Schedule,
                move |job, db, body: ActionBody| {
                    job.set_paused(db, &id, &body.expected_revision, false)
                        .map_err(|err| job.with_current_schedule(db, err, &id))
                },
            )
            .await
        }
        (&Method::POST, Target::Run(id)) => run_now(ctx, sid, &path, id).await,
        _ => return None,
    };
    Some(answer)
}

async fn change<B: DeserializeOwned + Send + 'static>(
    ctx: &Batch3Context<'_>,
    sid: &str,
    path: &str,
    shown: Shown,
    apply: impl FnOnce(&Job, &DeskDb, B) -> Result<Receipt, Refusal> + Send + 'static,
) -> Answer {
    let Sent {
        body,
        request_id,
        fingerprint,
    } = parse_body::<B>(ctx, path)?;
    let session_guard = ctx.state.session_lock(sid).lock_owned().await;
    let job = new_job(ctx, sid, &request_id, fingerprint);
    let (answer, is_replay) = run_job(ctx, move |db| {
        let receipt = apply(&job, db, body)?;
        Ok((job.answer(db, &receipt, shown)?, receipt.is_replay))
    })
    .await?;
    drop(session_guard);
    if !is_replay {
        notify_changed(ctx.db, ctx.realtime, sid).await;
    }
    Ok(answer)
}

enum RunTarget {
    Replay(String),
    Run(Schedule),
}

async fn run_now(ctx: &Batch3Context<'_>, sid: &str, path: &str, id: String) -> Answer {
    let Sent {
        body,
        request_id,
        fingerprint,
    } = parse_body::<ActionBody>(ctx, path)?;
    let session_guard = ctx.state.session_lock(sid).lock_owned().await;
    let job = Arc::new(new_job(ctx, sid, &request_id, fingerprint.clone()));
    let target = {
        let (job, sid, id) = (Arc::clone(&job), sid.to_string(), id.clone());
        run_job(ctx, move |db| {
            if let Some(receipt) = job.earlier(db)? {
                return Ok(RunTarget::Replay(receipt.result_id));
            }
            let found = db.with_conn(|conn| store::schedule(conn, &sid, &id))?;
            if found.revision == body.expected_revision {
                return Ok(RunTarget::Run(found));
            }
            let err = DbError::Conflict {
                code: REVISION_CONFLICT,
                message: "다른 곳에서 예약이 바뀌었어요. 다시 확인해 주세요.".to_string(),
            };
            Err(job.with_current_schedule(db, err, &id))
        })
        .await?
    };
    let (run_id, is_replay) = match target {
        RunTarget::Replay(run_id) => (run_id, true),
        RunTarget::Run(schedule) => {
            let runtime = ScheduleRuntime {
                db: Arc::clone(ctx.db),
                state: Arc::clone(&ctx.state.session),
                realtime: Arc::clone(ctx.realtime),
                data_dir: ctx.data_dir.to_path_buf(),
            };
            match runtime
                .run_now(session_guard, schedule, &request_id, &fingerprint)
                .await
            {
                Ok(run_id) => (run_id, false),
                Err(err) => {
                    let replayed = run_job(ctx, move |db| match job.earlier(db)? {
                        Some(receipt) => Ok(receipt.result_id),
                        None => Err(job.with_current_schedule(db, err, &id)),
                    });
                    (replayed.await?, true)
                }
            }
        }
    };
    let sid = sid.to_string();
    let run = run_db(ctx.db, move |db| {
        db.with_conn(|conn| store::run(conn, &sid, &run_id))
    })
    .await?;
    Ok((
        StatusCode::OK,
        json!({ "idempotentReplay": is_replay, "run": run_view(&run) }),
    ))
}

async fn list(ctx: &Batch3Context<'_>, sid: &str, may_write: bool) -> Answer {
    let sid = sid.to_string();
    let actor = ctx.actor.to_string();
    let data_dir = ctx.data_dir.to_path_buf();
    run_job(ctx, move |db| {
        let now_ms = now_millis();
        let session = db.get_session(&sid)?;
        let (access, reason) = access_of(db, &session, &actor, may_write)?;
        let authority = authority_for(db, &data_dir, &session, &actor)?;
        let body = db.with_conn(|conn| {
            let schedules = store::schedules_of(conn, &sid)?;
            let drafts = store::open_drafts_of(conn, &sid)?;
            Ok(json!({
                "schema": LIST_SCHEMA,
                "sessionId": sid,
                "revision": store::list_revision(&schedules, &drafts),
                "schedulesRevision": store::list_revision(&schedules, &[]),
                "automationsEnabled": are_automations_on(&data_dir),
                "access": { "canManage": access == Access::Manage, "reason": reason },
                "drafts": drafts
                    .iter()
                    .map(|draft| draft_view(draft, Some(&authority.autonomy), now_ms))
                    .collect::<Vec<_>>(),
                "schedules": schedules
                    .iter()
                    .map(|schedule| schedule_view(conn, schedule, access, now_ms))
                    .collect::<Result<Vec<_>, _>>()?,
            }))
        })?;
        Ok((StatusCode::OK, body))
    })
    .await
}

fn are_automations_on(data_dir: &Path) -> bool {
    !read_automations_globally_paused(&af_desk_db::read_settings_json(data_dir))
}

async fn detail(ctx: &Batch3Context<'_>, sid: &str, id: String, may_write: bool) -> Answer {
    let sid = sid.to_string();
    let actor = ctx.actor.to_string();
    run_job(ctx, move |db| {
        let session = db.get_session(&sid)?;
        let (access, _) = access_of(db, &session, &actor, may_write)?;
        let view = db.with_conn(|conn| {
            let schedule = store::schedule(conn, &sid, &id)?;
            schedule_view(conn, &schedule, access, now_millis())
        })?;
        Ok((StatusCode::OK, json!({ "schedule": view })))
    })
    .await
}

fn parse_cursor(raw: &str) -> Result<(i64, String), DbError> {
    raw.split_once(':')
        .and_then(|(at, id)| Some((at.parse().ok()?, id.to_string())))
        .ok_or_else(|| invalid("Invalid cursor"))
}

async fn runs(ctx: &Batch3Context<'_>, sid: &str, id: String) -> Answer {
    let query = parse_query_map(ctx.raw_query);
    let limit = match query.get("limit") {
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .filter(|limit| (1..=MAX_RUNS).contains(limit))
            .ok_or_else(|| invalid("limit must be 1 to 100"))?,
        None => DEFAULT_RUNS,
    };
    let cursor = query
        .get("cursor")
        .map(|raw| parse_cursor(raw))
        .transpose()?;
    let sid = sid.to_string();
    run_job(ctx, move |db| {
        let before = cursor.as_ref().map(|(at, id)| (*at, id.as_str()));
        let mut found = db.with_conn(|conn| store::runs_of(conn, &sid, &id, before, limit + 1))?;
        if found.is_empty() {
            db.with_conn(|conn| store::schedule(conn, &sid, &id))?;
        }
        let has_more = found.len() > limit;
        found.truncate(limit);
        let next = found
            .last()
            .filter(|_| has_more)
            .map(|run| format!("{}:{}", run.created_at_ms, run.id));
        Ok((
            StatusCode::OK,
            json!({ "runs": found.iter().map(run_view).collect::<Vec<_>>(), "nextCursor": next }),
        ))
    })
    .await
}

pub async fn handle_all_schedules_route(method: &Method, ctx: &Batch3Context<'_>) -> Option<Reply> {
    if *method != Method::GET {
        return None;
    }
    let scope = request_read_scope(ctx);
    let may_write = may_write_session_reservation(ctx);
    let actor = ctx.actor.to_string();
    let data_dir = ctx.data_dir.to_path_buf();
    let query = parse_query_map(ctx.raw_query);
    let result = run_job(ctx, move |db| {
        let wanted_state = match query.get("state").map(String::as_str) {
            None | Some("") => None,
            Some(state @ ("active" | "paused")) => Some(state),
            Some(_) => return Err(invalid("state must be active or paused").into()),
        };
        let now_ms = now_millis();
        let aliases = Registry::aliases(db)?;
        let wanted_project = query
            .get("projectId")
            .filter(|id| !id.is_empty())
            .map(|id| aliases.stored_id(id).to_string());
        let mut shown = Vec::new();
        for schedule in db.with_conn(store::all_schedules)? {
            let is_active = matches!(schedule.state, ScheduleState::Active { .. });
            if wanted_state.is_some_and(|state| (state == "active") != is_active)
                || !session_in_scope(db, &aliases, &scope, &schedule.session_id)?
            {
                continue;
            }
            let mut session = db.get_session(&schedule.session_id)?;
            if wanted_project.is_some() && session.project_id != wanted_project {
                continue;
            }
            let (access, _) = access_of(db, &session, &actor, may_write)?;
            let access = if access == Access::Manage {
                Access::StopOnly
            } else {
                access
            };
            let mut view = db.with_conn(|conn| schedule_view(conn, &schedule, access, now_ms))?;
            aliases.session(&mut session);
            view["projectId"] = json!(session.project_id);
            view["sessionTitle"] = json!(session.title);
            shown.push(view);
        }
        Ok((
            StatusCode::OK,
            json!({
                "schema": LIST_SCHEMA,
                "automationsEnabled": are_automations_on(&data_dir),
                "schedules": shown,
            }),
        ))
    })
    .await;
    Some(match result {
        Ok((status, body)) => reply(ctx, status, &body),
        Err(refusal) => refusal_reply(ctx, refusal),
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DeleteSessionBody {
    cascade_schedules: bool,
    expected_schedules_revision: Option<String>,
}

#[derive(Debug)]
pub enum DeleteChoice {
    RefuseActive,
    Cascade { expected_revision: String },
}

impl DeleteChoice {
    pub fn read(raw: &[u8]) -> Result<Self, DbError> {
        if raw.trim_ascii().is_empty() {
            return Ok(Self::RefuseActive);
        }
        let body: DeleteSessionBody =
            serde_json::from_slice(raw).map_err(|_| invalid("Invalid JSON body"))?;
        match (body.cascade_schedules, body.expected_schedules_revision) {
            (false, _) => Ok(Self::RefuseActive),
            (true, Some(expected_revision)) => Ok(Self::Cascade { expected_revision }),
            (true, None) => Err(invalid("cascadeSchedules needs expectedSchedulesRevision")),
        }
    }

    pub fn as_mode(&self) -> DeleteSchedules<'_> {
        match self {
            Self::RefuseActive => DeleteSchedules::RefuseActive,
            Self::Cascade { expected_revision } => DeleteSchedules::Cascade { expected_revision },
        }
    }
}

pub async fn delete_refusal(ctx: &Batch3Context<'_>, sid: &str, err: DbError) -> Reply {
    let is_about_schedules = matches!(
        &err,
        DbError::Conflict { code, .. } if [ACTIVE_SCHEDULES, REVISION_CONFLICT].contains(code)
    );
    if !is_about_schedules {
        return refusal_reply(ctx, err.into());
    }
    let sid = sid.to_string();
    let read = run_db(ctx.db, move |db| {
        db.with_conn(|conn| {
            let schedules = store::schedules_of(conn, &sid)?;
            let active = schedules
                .iter()
                .filter(|item| matches!(item.state, ScheduleState::Active { .. }))
                .count();
            let now_ms = now_millis();
            Ok(json!({
                "activeScheduleCount": active,
                "pausedScheduleCount": schedules.len() - active,
                "schedulesRevision": store::list_revision(&schedules, &[]),
                "schedules": schedules
                    .iter()
                    .map(|item| schedule_view(conn, item, Access::Read, now_ms))
                    .collect::<Result<Vec<_>, _>>()?,
            }))
        })
    })
    .await;
    refusal_reply(
        ctx,
        match read {
            Ok(extra) => Refusal::Current(err, extra),
            Err(_) => Refusal::Db(err),
        },
    )
}
