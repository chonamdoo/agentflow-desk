use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::limit_resume::{RESERVATION_PENDING, has_pending_reservation};
use af_desk_db::rusqlite::{Connection, OptionalExtension};
use af_desk_db::session_schedules::{
    self as store, Authority, Draft, DraftState, DraftTiming, NewDraft, NotAllowed, PauseReason,
    ProposedBy, REVISION_CONFLICT, Request, Run, RunDecision, RunTrigger, Schedule, ScheduleState,
};
use af_desk_db::write::{now_millis, sha256_lower_hex};
use af_desk_db::write_sessions::LastTurnProvenanceWrite;
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::policy::{AutonomyLevel, PolicyAutonomyLevel, PolicyDenyReason};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{OwnedMutexGuard, watch};
use tokio::task::JoinSet;

use crate::completion_checks::parse_autonomy_level_fail_closed;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::limit_resume::{LimitResumePolicyCheckError, authorize_unattended_turn_on_db};
use crate::mcp_contract::{
    MCP_TOOL_PROPOSE_SCHEDULE, PROPOSE_SCHEDULE_SCHEMA_ID, ToolAnnotations, envelope_output_schema,
    err_tool_call_result, ok_tool_call_result,
};
use crate::policy_shadow::{
    TurnProvenance, elevation_grant_as_str, elevation_grant_for_actor, elevation_grant_from_str,
    evaluate_session_autonomy_on_db, last_turn_provenance_key, narrower_autonomy,
    read_automations_globally_paused,
};
use crate::power_gate::PowerGate;
use crate::schedule::{
    expand_routine_occurrences, latest_routine_occurrence_in_window, preview_schedule_occurrences,
    read_repeating_schedule,
};
use crate::session_runner::{SpawnTurnParams, spawn_session_turn_holding_workspace};
use crate::session_state::SessionRuntimeState;
use crate::workspace_isolation::{WorkspaceWriteLease, try_acquire_workspace_write_lease};

pub const LIST_SCHEMA: &str = "desk-session-schedules/1";
pub const SHOWN_RUNS: usize = 3;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_PROMPT_BYTES: usize = 16_000;
const MAX_QUOTES: usize = 4;
const TICK: Duration = Duration::from_secs(5);
const LIVE_WINDOW_MS: i64 = 120_000;
const MAX_COUNTED_MISSES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    Missed,
    TurnRunning,
    WaitingForUser,
    LimitResumeWaiting,
    MessagesWaiting,
    WorkspaceBusy,
    AutomationsPaused,
    NotAllowed(NotAllowed),
    Paused(PauseReason),
    Policy(PolicyDenyReason),
    Unavailable,
}

impl Hold {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Missed => "missed",
            Self::TurnRunning => "turn_running",
            Self::WaitingForUser => "waiting_for_user",
            Self::LimitResumeWaiting => "limit_resume_waiting",
            Self::MessagesWaiting => "messages_waiting",
            Self::WorkspaceBusy => "workspace_busy",
            Self::AutomationsPaused => "automations_paused",
            Self::NotAllowed(reason) => reason.as_str(),
            Self::Paused(reason) => reason.as_str(),
            Self::Policy(reason) => reason.as_str(),
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Start {
    Slot {
        slot_ms: i64,
        next_slot_ms: i64,
    },
    Manual {
        request_id: String,
        fingerprint: String,
    },
}

impl Start {
    fn trigger(&self) -> RunTrigger<'_> {
        match self {
            Self::Slot { slot_ms, .. } => RunTrigger::Slot(*slot_ms),
            Self::Manual { request_id, .. } => RunTrigger::Manual { request_id },
        }
    }

    fn take(&self, tx: &Connection, schedule: &Schedule, run_id: &str) -> Result<(), DbError> {
        match self {
            Self::Slot { next_slot_ms, .. } => store::take_slot_on_tx(tx, schedule, *next_slot_ms),
            Self::Manual {
                request_id,
                fingerprint,
            } => store::finish_manual_run_on_tx(
                tx,
                Request {
                    session_id: &schedule.session_id,
                    request_id,
                    fingerprint,
                },
                schedule,
                run_id,
            ),
        }
    }
}

struct AdmittedTurn {
    session: SessionRecord,
    thread_id: String,
    turn_id: String,
    provenance: TurnProvenance,
    workspace: Option<WorkspaceWriteLease>,
}

fn refused(code: &'static str, message: &str) -> DbError {
    DbError::InvalidInput {
        code,
        message: message.to_string(),
    }
}

pub fn not_allowed(db: &DeskDb, session: &SessionRecord) -> Result<Option<NotAllowed>, DbError> {
    db.with_conn(|conn| store::not_allowed(conn, session))
}

pub fn require_allowed(db: &DeskDb, session_id: &str) -> Result<SessionRecord, DbError> {
    let session = db.get_session(session_id)?;
    match not_allowed(db, &session)? {
        None => Ok(session),
        Some(reason) => Err(reason.into_error()),
    }
}

pub fn next_runs(schedule: &Value, now_ms: i64) -> Result<Vec<i64>, DbError> {
    let runs = preview_schedule_occurrences(schedule, now_ms)
        .map_err(|(code, message)| refused(code, message))?;
    if runs.len() == SHOWN_RUNS {
        Ok(runs)
    } else {
        Err(refused(
            "invalid_schedule",
            "반복해서 실행할 시각을 찾지 못했어요.",
        ))
    }
}

pub fn authority_for(
    db: &DeskDb,
    data_dir: &Path,
    session: &SessionRecord,
    actor: &str,
) -> Result<Authority, DbError> {
    let settings = af_desk_db::settings::try_read_settings_json(data_dir)?;
    let grant = elevation_grant_for_actor(actor);
    let (level, _) = evaluate_session_autonomy_on_db(
        db,
        &settings,
        session,
        None,
        Some(TurnProvenance::unattended(grant)),
    );
    Ok(Authority {
        autonomy: PolicyAutonomyLevel::from(level).as_str().to_string(),
        elevation_grant: elevation_grant_as_str(grant).to_string(),
    })
}

pub fn default_timezone(db: &DeskDb, session: &SessionRecord) -> Result<String, DbError> {
    let project = match session.project_id.as_deref() {
        Some(id) => db.get_project(id)?.timezone,
        None => None,
    };
    project
        .filter(|zone| zone.parse::<chrono_tz::Tz>().is_ok())
        .or_else(|| iana_time_zone::get_timezone().ok())
        .ok_or_else(|| refused("invalid_timezone", "시간대를 골라 주세요."))
}

pub fn read_timing(text: &str, timezone: &str, now_ms: i64) -> Result<DraftTiming, DbError> {
    match read_repeating_schedule(text, timezone) {
        Ok(schedule) => {
            next_runs(&schedule, now_ms)?;
            Ok(DraftTiming::Ready(schedule))
        }
        Err(question) => Ok(DraftTiming::Ask(question)),
    }
}

pub fn checked_title(title: Option<&str>, prompt_md: &str) -> Result<String, DbError> {
    let title = title.map(str::trim).filter(|title| !title.is_empty());
    match title {
        Some(title) if title.chars().count() > MAX_TITLE_CHARS => {
            Err(refused("invalid_request", "이름이 너무 길어요."))
        }
        Some(title) => Ok(title.to_string()),
        None => Ok(prompt_md
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(MAX_TITLE_CHARS)
            .collect()),
    }
}

pub fn checked_prompt(prompt_md: &str) -> Result<String, DbError> {
    let prompt = prompt_md.trim();
    if prompt.is_empty() || prompt.len() > MAX_PROMPT_BYTES {
        return Err(refused("invalid_request", "할 일을 적어 주세요."));
    }
    Ok(prompt.to_string())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn says_whole(message: &str, quote: &str) -> bool {
    let (Some(first), Some(last)) = (quote.chars().next(), quote.chars().next_back()) else {
        return false;
    };
    message.match_indices(quote).any(|(at, _)| {
        let before = message[..at].chars().next_back();
        let after = message[at + quote.len()..].chars().next();
        let cuts_number = |a: Option<char>, b: char| {
            b.is_ascii_digit() && a.is_some_and(|a| a.is_ascii_digit() || a == ':')
        };
        let cuts_word = first.is_alphabetic() && before.is_some_and(char::is_alphabetic);
        let cuts_hours = last == '시' && after == Some('간');
        !cuts_word && !cuts_hours && !cuts_number(before, first) && !cuts_number(after, last)
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Proposal {
    title: Option<String>,
    prompt_md: String,
    schedule_quotes: Vec<String>,
}

pub fn propose_tool_descriptor() -> Value {
    json!({
        "name": MCP_TOOL_PROPOSE_SCHEDULE,
        "description": "Propose a repeating schedule for this conversation when the user asks for one. This only saves a draft. Nothing runs until the user checks the next three run times in the app and confirms. You cannot confirm, change, run or delete a schedule. If state is needs_input, ask the user for the missing cycle or time and propose again with their answer.",
        "annotations": ToolAnnotations::local_write(true).to_json(),
        "inputSchema": {
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_TITLE_CHARS,
                    "description": "Short name for the schedule."
                },
                "promptMd": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_PROMPT_BYTES,
                    "description": "What to do on every run, without the schedule words."
                },
                "scheduleQuotes": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_QUOTES,
                    "items": { "type": "string", "minLength": 1 },
                    "description": "The user's own words about when and how often to run, copied exactly from their messages in this conversation. Never fill in a time the user did not say."
                }
            },
            "required": ["promptMd", "scheduleQuotes"],
            "additionalProperties": false
        },
        "outputSchema": envelope_output_schema(
            PROPOSE_SCHEDULE_SCHEMA_ID,
            json!({
                "type": "object",
                "properties": {
                    "draftId": { "type": "string", "minLength": 1 },
                    "state": { "type": "string", "enum": ["ready", "needs_input", "confirmed", "cancelled"] },
                    "nextRunsMs": { "type": "array", "items": { "type": "integer" } },
                    "questions": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "field": { "type": "string" },
                                "reason": { "type": "string" }
                            },
                            "required": ["field", "reason"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["draftId", "state", "nextRunsMs", "questions"],
                "additionalProperties": false
            }),
        )
    })
}

pub async fn call_propose_tool(
    db: &Arc<DeskDb>,
    state: &SessionRuntimeState,
    realtime: &Batch4State,
    session_id: &str,
    args: Value,
) -> Value {
    let turn_id = state
        .active_turns
        .lock()
        .ok()
        .and_then(|turns| turns.get(session_id).map(|turn| turn.turn_id.clone()));
    let Some(turn_id) = turn_id else {
        return err_tool_call_result(
            PROPOSE_SCHEDULE_SCHEMA_ID,
            "turn_not_running",
            "No running turn in this conversation",
        );
    };
    let sid = session_id.to_string();
    let proposed = run_db(db, move |db| {
        propose_from_turn(db, &sid, &turn_id, &args, now_millis())
    })
    .await;
    match proposed {
        Ok(draft) => {
            notify_changed(db, realtime, session_id).await;
            ok_tool_call_result(
                PROPOSE_SCHEDULE_SCHEMA_ID,
                json!({
                    "draftId": draft["id"],
                    "state": draft["state"],
                    "nextRunsMs": draft["nextRunsMs"],
                    "questions": draft["questions"],
                }),
            )
        }
        Err(
            DbError::InvalidInput { code, message }
            | DbError::Conflict { code, message }
            | DbError::NotFound { code, message },
        ) => err_tool_call_result(PROPOSE_SCHEDULE_SCHEMA_ID, code, &message),
        Err(err) => {
            err_tool_call_result(PROPOSE_SCHEDULE_SCHEMA_ID, "store_failed", &err.to_string())
        }
    }
}

pub fn propose_from_turn(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
    args: &Value,
    now_ms: i64,
) -> Result<Value, DbError> {
    let proposal: Proposal = serde_json::from_value(args.clone())
        .map_err(|err| refused("invalid_params", &err.to_string()))?;
    let session = require_allowed(db, session_id)?;
    let said = db.session_owner_messages(session_id)?;
    let source = typed_message(db, session_id, TypedIn::Turn(turn_id))?;
    let quotes: Vec<String> = proposal
        .schedule_quotes
        .iter()
        .map(|quote| one_line(quote))
        .collect();
    let is_said = |quote: &String| {
        said.iter()
            .any(|message| says_whole(&one_line(&message.text), quote))
    };
    if quotes.is_empty() || quotes.len() > MAX_QUOTES || !quotes.iter().all(is_said) {
        return Err(unverified());
    }
    let prompt_md = checked_prompt(&proposal.prompt_md)?;
    let new = NewDraft {
        proposed_by: ProposedBy::Agent,
        source_message_id: Some(source),
        title: checked_title(proposal.title.as_deref(), &prompt_md)?,
        timing: read_timing(&quotes.join(" "), &default_timezone(db, &session)?, now_ms)?,
        prompt_md,
    };
    let fingerprint = sha256_lower_hex(format!("propose\n{turn_id}\n{args}").as_bytes());
    let request_id = format!("agent-{fingerprint}");
    db.with_conn(|conn| {
        let receipt = store::create_draft(
            conn,
            Request {
                session_id,
                request_id: &request_id,
                fingerprint: &fingerprint,
            },
            &new,
        )?;
        let draft = store::draft(conn, session_id, &receipt.result_id)?;
        Ok(draft_view(&draft, None, now_ms))
    })
}

#[derive(Debug, Clone, Copy)]
pub enum TypedIn<'a> {
    Turn(&'a str),
    Message(&'a str),
}

pub fn typed_message(
    db: &DeskDb,
    session_id: &str,
    typed_in: TypedIn<'_>,
) -> Result<String, DbError> {
    let (column, id) = match typed_in {
        TypedIn::Turn(id) => ("turn_id", id),
        TypedIn::Message(id) => ("id", id),
    };
    db.with_conn(|conn| {
        Ok(conn
            .query_row(
                &format!(
                    "SELECT id FROM items WHERE session_id = ?1 AND {column} = ?2 \
                     AND kind = 'user_message' \
                     AND json_extract(data, '$.input.origin') = 'owner' \
                     ORDER BY position DESC LIMIT 1"
                ),
                [session_id, id],
                |r| r.get(0),
            )
            .optional()?)
    })?
    .ok_or_else(unverified)
}

fn unverified() -> DbError {
    DbError::Conflict {
        code: "schedule_source_unverified",
        message: "The schedule words are not in a message the user typed here".to_string(),
    }
}

pub fn draft_view(draft: &Draft, autonomy: Option<&str>, now_ms: i64) -> Value {
    let (schedule, questions) = match &draft.timing {
        DraftTiming::Ready(schedule) => (schedule.clone(), json!([])),
        DraftTiming::Ask(question) => (
            Value::Null,
            json!([{ "field": "schedule", "reason": question.as_str() }]),
        ),
    };
    let (state, schedule_id) = match (&draft.state, &draft.timing) {
        (DraftState::Open, DraftTiming::Ready(_)) => ("ready", None),
        (DraftState::Open, DraftTiming::Ask(_)) => ("needs_input", None),
        (DraftState::Confirmed { schedule_id }, _) => ("confirmed", Some(schedule_id)),
        (DraftState::Cancelled, _) => ("cancelled", None),
    };
    json!({
        "id": draft.id,
        "sessionId": draft.session_id,
        "sourceMessageId": draft.source_message_id,
        "proposedBy": draft.proposed_by.as_str(),
        "revision": draft.revision,
        "state": state,
        "title": draft.title,
        "promptMd": draft.prompt_md,
        "nextRunsMs": next_runs(&schedule, now_ms).unwrap_or_default(),
        "schedule": schedule,
        "questions": questions,
        "autonomy": autonomy,
        "scheduleId": schedule_id,
    })
}

pub fn run_view(run: &Run) -> Value {
    let status = match (run.decision.as_str(), run.turn_status.as_deref()) {
        ("started", Some("queued" | "starting" | "running" | "waiting")) => "running",
        ("started", Some("completed")) => "completed",
        ("started", Some("interrupted")) => "interrupted",
        ("started", Some(_)) => "failed",
        ("started", None) => "unknown",
        (decision, _) => decision,
    };
    let error = run.error.as_deref().map(|raw| {
        serde_json::from_str::<Value>(raw).unwrap_or_else(|_| json!({ "message": raw }))
    });
    json!({
        "id": run.id,
        "scheduleId": run.schedule_id,
        "sessionId": run.session_id,
        "runKey": run.run_key,
        "trigger": run.trigger,
        "slotMs": run.slot_ms,
        "decision": run.decision,
        "reason": run.reason,
        "missedCount": run.missed_count,
        "turnId": run.turn_id,
        "resumedTurnId": run.resumed_turn_id,
        "status": status,
        "createdAtMs": run.created_at_ms,
        "startedAt": run.started_at,
        "endedAt": run.ended_at,
        "error": error,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Manage,
    StopOnly,
    Read,
}

fn allowed_actions(state: ScheduleState, access: Access) -> &'static [&'static str] {
    match (access, state) {
        (Access::Read, _) => &[],
        (Access::StopOnly, ScheduleState::Active { .. }) => &["pause", "delete"],
        (Access::StopOnly, ScheduleState::Paused(_)) => &["delete"],
        (Access::Manage, ScheduleState::Active { .. }) => &["edit", "run", "pause", "delete"],
        (Access::Manage, ScheduleState::Paused(PauseReason::User)) => {
            &["edit", "run", "resume", "delete"]
        }
        (Access::Manage, ScheduleState::Paused(_)) => &["edit", "resume", "delete"],
    }
}

pub fn schedule_view(
    conn: &Connection,
    schedule: &Schedule,
    access: Access,
    now_ms: i64,
) -> Result<Value, DbError> {
    let (state, pause_reason, runs) = match schedule.state {
        ScheduleState::Active { .. } => ("active", None, next_runs(&schedule.schedule, now_ms)?),
        ScheduleState::Paused(reason) => ("paused", Some(reason.as_str()), Vec::new()),
    };
    let last = store::runs_of(conn, &schedule.session_id, &schedule.id, None, 1)?;
    let active = store::active_run(conn, &schedule.id)?;
    Ok(json!({
        "id": schedule.id,
        "sessionId": schedule.session_id,
        "revision": schedule.revision,
        "state": state,
        "pauseReason": pause_reason,
        "title": schedule.title,
        "promptMd": schedule.prompt_md,
        "schedule": schedule.schedule,
        "autonomy": schedule.authority.autonomy,
        "nextRunsMs": runs,
        "lastRun": last.first().map(run_view),
        "activeRun": active.as_ref().map(run_view),
        "allowedActions": allowed_actions(schedule.state, access),
    }))
}

pub async fn notify_changed(db: &Arc<DeskDb>, realtime: &Batch4State, session_id: &str) {
    let sid = session_id.to_string();
    let read = run_db(db, move |db| {
        let session = db.get_session(&sid)?;
        let revision = db.with_conn(|conn| {
            Ok(store::list_revision(
                &store::schedules_of(conn, &sid)?,
                &store::open_drafts_of(conn, &sid)?,
            ))
        })?;
        Ok((session.project_id, revision))
    })
    .await;
    if let Ok((project_id, revision)) = read {
        realtime.publish_frame(json!({
            "type": "session_schedules",
            "action": "updated",
            "projectId": project_id,
            "sessionId": session_id,
            "revision": revision,
            "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        }));
    }
}

#[derive(Clone)]
pub struct ScheduleRuntime {
    pub db: Arc<DeskDb>,
    pub state: Arc<SessionRuntimeState>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
}

impl ScheduleRuntime {
    pub async fn run_now(
        &self,
        session_guard: OwnedMutexGuard<()>,
        schedule: Schedule,
        request_id: &str,
        fingerprint: &str,
    ) -> Result<String, DbError> {
        self.launch(
            session_guard,
            schedule,
            Start::Manual {
                request_id: request_id.to_string(),
                fingerprint: fingerprint.to_string(),
            },
        )
        .await
    }

    async fn launch(
        &self,
        session_guard: OwnedMutexGuard<()>,
        schedule: Schedule,
        start: Start,
    ) -> Result<String, DbError> {
        let session_id = schedule.session_id.clone();
        let runtime = self.clone();
        let prompt = schedule.prompt_md.clone();
        let (run_id, admitted) =
            run_db(&self.db, move |db| runtime.admit(db, &schedule, &start)).await?;
        if let Some(turn) = admitted {
            spawn_session_turn_holding_workspace(
                SpawnTurnParams {
                    db: Arc::clone(&self.db),
                    state: Arc::clone(&self.state),
                    realtime: Arc::clone(&self.realtime),
                    data_dir: self.data_dir.clone(),
                    session: turn.session,
                    thread_id: turn.thread_id,
                    turn_id: turn.turn_id,
                    prompt,
                    attachments: Vec::new(),
                    is_queued_recovery: false,
                    turn_wake: None,
                },
                turn.provenance,
                turn.workspace,
            );
        }
        drop(session_guard);
        sync_db_events_and_notify(&self.db, &self.realtime).await;
        notify_changed(&self.db, &self.realtime, &session_id).await;
        Ok(run_id)
    }

    fn admit(
        &self,
        db: &DeskDb,
        schedule: &Schedule,
        start: &Start,
    ) -> Result<(String, Option<AdmittedTurn>), DbError> {
        let run_id = store::new_run_id();
        let hold = match self.check(db, schedule)? {
            Err(hold) => hold,
            Ok(workspace) => match self.append(db, schedule, start, &run_id, workspace) {
                Ok(turn) => return Ok((run_id, Some(turn))),
                Err(DbError::Conflict {
                    code: "turn_running",
                    ..
                }) => Hold::TurnRunning,
                Err(DbError::Conflict {
                    code: RESERVATION_PENDING,
                    ..
                }) => Hold::LimitResumeWaiting,
                Err(DbError::Conflict { code, .. })
                    if code != REVISION_CONFLICT && code != "request_id_reused" =>
                {
                    Hold::Unavailable
                }
                Err(err) => return Err(err),
            },
        };
        db.with_write_tx(|tx| {
            start.take(tx, schedule, &run_id)?;
            store::record_run_on_tx(
                tx,
                schedule,
                &run_id,
                start.trigger(),
                RunDecision::Held {
                    reason: hold.as_str(),
                    missed: 0,
                },
            )
        })?;
        Ok((run_id, None))
    }

    fn append(
        &self,
        db: &DeskDb,
        schedule: &Schedule,
        start: &Start,
        run_id: &str,
        workspace: Option<WorkspaceWriteLease>,
    ) -> Result<AdmittedTurn, DbError> {
        let provenance = approved_provenance(schedule);
        let key = last_turn_provenance_key(&schedule.session_id);
        let value = provenance.encode();
        let mut record = |tx: &Connection, turn: &Value| {
            start.take(tx, schedule, run_id)?;
            store::record_run_on_tx(
                tx,
                schedule,
                run_id,
                start.trigger(),
                RunDecision::Started {
                    turn_id: turn["turnId"].as_str().unwrap_or_default(),
                },
            )
        };
        let turn = db.append_host_turn_if_idle(
            &schedule.session_id,
            &json!({
                "text": schedule.prompt_md,
                "clientMessageId": format!("schedule-run-{run_id}"),
            }),
            &LastTurnProvenanceWrite {
                key: &key,
                value: &value,
            },
            &mut record,
        )?;
        let text = |name: &str| turn[name].as_str().unwrap_or_default().to_string();
        Ok(AdmittedTurn {
            session: db.get_session(&schedule.session_id)?,
            thread_id: text("threadId"),
            turn_id: text("turnId"),
            provenance,
            workspace,
        })
    }

    fn check(
        &self,
        db: &DeskDb,
        schedule: &Schedule,
    ) -> Result<Result<Option<WorkspaceWriteLease>, Hold>, DbError> {
        if let ScheduleState::Paused(reason) = schedule.state
            && reason != PauseReason::User
        {
            return Ok(Err(Hold::Paused(reason)));
        }
        let session = db.get_session(&schedule.session_id)?;
        if let Some(reason) = not_allowed(db, &session)? {
            return Ok(Err(Hold::NotAllowed(reason)));
        }
        let Ok(settings) = af_desk_db::settings::try_read_settings_json(&self.data_dir) else {
            return Ok(Err(Hold::Unavailable));
        };
        if read_automations_globally_paused(&settings) {
            return Ok(Err(Hold::AutomationsPaused));
        }
        if let Some(hold) = self.conversation_hold(db, &schedule.session_id)? {
            return Ok(Err(hold));
        }
        let provenance = approved_provenance(schedule);
        let approved = parse_autonomy_level_fail_closed(&schedule.authority.autonomy);
        match authorize_unattended_turn_on_db(
            db,
            &self.data_dir,
            self.state.current_host_mode(),
            &session,
            provenance,
            approved,
        ) {
            Ok(_) => {}
            Err(LimitResumePolicyCheckError::PolicyDenied(reason)) => {
                return Ok(Err(Hold::Policy(reason)));
            }
            Err(LimitResumePolicyCheckError::Db(err)) => return Err(err),
            Err(
                LimitResumePolicyCheckError::SettingsUnreadable
                | LimitResumePolicyCheckError::HeadroomConfirmed,
            ) => return Ok(Err(Hold::Unavailable)),
        }
        let (level, _) =
            evaluate_session_autonomy_on_db(db, &settings, &session, None, Some(provenance));
        if narrower_autonomy(level, approved) == AutonomyLevel::ReadOnly {
            return Ok(Ok(None));
        }
        let folder = session
            .worktree_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
            .unwrap_or(&session.cwd);
        Ok(try_acquire_workspace_write_lease(Path::new(folder))
            .map(Some)
            .ok_or(Hold::WorkspaceBusy))
    }

    fn conversation_hold(&self, db: &DeskDb, session_id: &str) -> Result<Option<Hold>, DbError> {
        let has_live_turn = self
            .state
            .active_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(session_id);
        let ((is_asking, is_open, has_messages), is_limited): ((bool, bool, bool), bool) = db
            .with_conn(|conn| {
                let waiting = conn.query_row(
                    "SELECT \
                 EXISTS(SELECT 1 FROM session_tool_approvals \
                        WHERE session_id = ?1 AND status = 'pending') \
                 OR EXISTS(SELECT 1 FROM session_secret_requests \
                           WHERE session_id = ?1 AND status = 'pending') \
                 OR EXISTS(SELECT 1 FROM inbox_items \
                           WHERE session_id = ?1 AND kind = 'question' AND status = 'open'), \
                 EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 \
                        AND status IN ('queued', 'starting', 'running', 'waiting')), \
                 EXISTS(SELECT 1 FROM queued_messages WHERE session_id = ?1)",
                    [session_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                Ok((waiting, has_pending_reservation(conn, session_id)?))
            })?;
        Ok(if is_asking {
            Some(Hold::WaitingForUser)
        } else if has_live_turn || is_open {
            Some(Hold::TurnRunning)
        } else if is_limited {
            Some(Hold::LimitResumeWaiting)
        } else if has_messages {
            Some(Hold::MessagesWaiting)
        } else {
            None
        })
    }

    async fn take_due(&self, schedule: Schedule, seen_ms: i64, now_ms: i64) -> Result<(), DbError> {
        let ScheduleState::Active { next_slot_ms } = schedule.state else {
            return Ok(());
        };
        let meta = &schedule.schedule;
        let latest = latest_routine_occurrence_in_window(meta, next_slot_ms, now_ms, 0)
            .unwrap_or(next_slot_ms);
        let after = next_runs(meta, now_ms)?[0];
        let is_live = now_ms.saturating_sub(seen_ms) <= LIVE_WINDOW_MS && latest > seen_ms;
        if is_live && latest == next_slot_ms {
            let start = Start::Slot {
                slot_ms: latest,
                next_slot_ms: after,
            };
            let session_guard = self
                .state
                .session_lock(&schedule.session_id)
                .lock_owned()
                .await;
            return self
                .launch(session_guard, schedule, start)
                .await
                .map(|_| ());
        }
        let (last_missed, next) = if is_live {
            let before = latest_routine_occurrence_in_window(meta, next_slot_ms, latest - 1, 0);
            (before.unwrap_or(next_slot_ms), latest)
        } else {
            (latest, after)
        };
        let missed =
            expand_routine_occurrences(meta, next_slot_ms, last_missed, 0, MAX_COUNTED_MISSES);
        let count = missed.len().max(1);
        let session_id = schedule.session_id.clone();
        run_db(&self.db, move |db| {
            db.with_write_tx(|tx| {
                store::take_slot_on_tx(tx, &schedule, next)?;
                store::record_run_on_tx(
                    tx,
                    &schedule,
                    &store::new_run_id(),
                    RunTrigger::Slot(last_missed),
                    RunDecision::Held {
                        reason: Hold::Missed.as_str(),
                        missed: u32::try_from(count).unwrap_or(u32::MAX),
                    },
                )
            })
        })
        .await?;
        notify_changed(&self.db, &self.realtime, &session_id).await;
        Ok(())
    }

    async fn tick(&self, seen_ms: i64, now_ms: i64) {
        loop {
            let due = match run_db(&self.db, move |db| {
                db.with_conn(|conn| store::due_schedules(conn, now_ms))
            })
            .await
            {
                Ok(due) if !due.is_empty() => due,
                Ok(_) => return,
                Err(err) => {
                    eprintln!("the due conversation schedules were not read: {err}");
                    return;
                }
            };
            let mut taking = JoinSet::new();
            for schedule in due {
                let runtime = self.clone();
                taking.spawn(async move { runtime.take_due(schedule, seen_ms, now_ms).await });
            }
            let mut is_stuck = false;
            while let Some(taken) = taking.join_next().await {
                let error = match taken {
                    Ok(Ok(())) => continue,
                    Ok(Err(DbError::Conflict { code, .. })) if code == REVISION_CONFLICT => {
                        continue;
                    }
                    Ok(Err(err)) => err.to_string(),
                    Err(err) => err.to_string(),
                };
                eprintln!("a conversation schedule was not run: {error}");
                is_stuck = true;
            }
            if is_stuck {
                return;
            }
        }
    }
}

fn approved_provenance(schedule: &Schedule) -> TurnProvenance {
    elevation_grant_from_str(Some(&schedule.authority.elevation_grant))
        .map_or_else(TurnProvenance::narrowest, TurnProvenance::unattended)
}

pub fn spawn_session_schedule_loop(
    runtime: ScheduleRuntime,
    power_gate: Arc<PowerGate>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut seen_ms = now_millis();
    tokio::spawn(async move {
        while !*shutdown.borrow() {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    continue;
                }
                () = tokio::time::sleep(TICK) => {}
            }
            power_gate.refresh().await;
            let power = power_gate.power().snapshot();
            if !power.settled || !power.full_wake {
                continue;
            }
            let now_ms = now_millis();
            runtime.tick(seen_ms, now_ms).await;
            seen_ms = now_ms.max(seen_ms);
        }
    });
}
