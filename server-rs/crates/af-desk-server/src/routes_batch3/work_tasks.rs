use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::session_cli_processes::{
    LeftProcess, ProcessGuide, SessionCliProcessRecord, left_process_guide, left_processes,
};
use af_desk_db::{DbError, DeskDb, PmWorkTask, SliceState};
use af_protocol::host_mode::HostMode;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;

use super::sessions_inbox_orch::interrupt_work_session;
use super::{Batch3Context, Batch3State};
use crate::batch1_context::db_error_response;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::features::af_cli::cli::non_empty_body_str;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{SCOPE_MOBILE_STANDARD, is_owner_approval_actor, run_db};
use crate::orchestration::pm_work::{READ_BOARD_MAX_AGE, change_run_pause, holds_work_tasks};
use crate::orchestration::pm_work_view::{RunFacts, WorkSnapshot};
use crate::routes_wave0::json_response_opts;
use crate::session_cli_process::{self, StopState};

#[path = "work_task_attempts.rs"]
mod attempts;
#[path = "work_task_skill_evidence.rs"]
mod skill_evidence;

type Reply = Response<Full<Bytes>>;

pub(crate) fn may_answer(actor: &str) -> bool {
    is_owner_approval_actor(actor) || actor == SCOPE_MOBILE_STANDARD
}

fn owner_required(ctx: &Batch3Context<'_>) -> Reply {
    ctx.err(
        StatusCode::FORBIDDEN,
        "owner_required",
        "Only the owner can do this",
    )
}

pub(super) async fn may_see(ctx: &Batch3Context<'_>, session_id: &str) -> Result<bool, Box<Reply>> {
    let scope = crate::routes_batch3::recall_scope_for_request(ctx)
        .map_err(|err| Box::new(err.into_response(ctx.csp_host, ctx.skip_csp)))?;
    let id = session_id.to_string();
    run_db(ctx.db, move |db| {
        let session = db.get_session(&id)?;
        Ok(scope.allows(session.project_id.as_deref(), &Registry::aliases(db)?))
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1())))
}

pub(crate) async fn load_snapshot(
    ctx: &Batch3Context<'_>,
    session_id: &str,
    max_age: Duration,
) -> Result<Option<WorkSnapshot>, DbError> {
    ctx.state
        .work_tasks()
        .load(
            ctx.db,
            ctx.data_dir,
            session_id,
            ctx.host_state.current_mode() != HostMode::Normal,
            max_age,
        )
        .await
}

fn not_found(ctx: &Batch3Context<'_>, code: &'static str, message: &str) -> Reply {
    ctx.err(StatusCode::NOT_FOUND, code, message)
}

pub(super) fn no_session(ctx: &Batch3Context<'_>, id: &str) -> Reply {
    not_found(ctx, "session_not_found", &format!("No such session {id}"))
}

fn no_project(ctx: &Batch3Context<'_>, id: &str) -> Reply {
    not_found(ctx, "project_not_found", &format!("No project {id}"))
}

fn not_resumable(ctx: &Batch3Context<'_>) -> Reply {
    ctx.err(
        StatusCode::CONFLICT,
        "work_task_not_resumable",
        "This work task cannot be resumed",
    )
}

pub(crate) async fn handle_work_tasks(
    method: &Method,
    session_id: &str,
    rest: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Reply> {
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    let task_action = match (method, parts.as_slice()) {
        (&Method::GET, []) => None,
        (&Method::GET, [task_id]) => Some((*task_id, None)),
        (&Method::POST, [task_id, action @ ("pause" | "resume")]) => {
            Some((*task_id, Some(*action == "pause")))
        }
        _ => return None,
    };
    match may_see(ctx, session_id).await {
        Ok(true) => {}
        Ok(false) => return Some(no_session(ctx, session_id)),
        Err(reply) => return Some(*reply),
    }
    let guard = if let Some((task_id, Some(_))) = task_action {
        let parent = session_id.to_owned();
        let id = task_id.to_owned();
        match run_db(ctx.db, move |db| db.pm_work_task_ids(&parent, Some(&id))).await {
            Ok(ids) if ids.is_empty() => {
                return Some(not_found(ctx, "work_task_not_found", "Work task not found"));
            }
            Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
            Ok(_) => {}
        }
        if !may_answer(ctx.actor) {
            return Some(owner_required(ctx));
        }
        Some(
            ctx.state
                .work_tasks()
                .pause_lock(task_id)
                .lock_owned()
                .await,
        )
    } else {
        None
    };
    let max_age = if *method == Method::GET {
        READ_BOARD_MAX_AGE
    } else {
        Duration::ZERO
    };
    let snapshot = match load_snapshot(ctx, session_id, max_age).await {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) => {
            return Some(not_found(
                ctx,
                "work_tasks_not_found",
                "This session does not hold work tasks",
            ));
        }
        Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
    };
    let Some((task_id, action)) = task_action else {
        return Some(json_response_opts(
            StatusCode::OK,
            &snapshot.to_json(chrono::Utc::now()),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    };
    let Some(task) = snapshot
        .tasks
        .iter()
        .find(|task| task.slice.slice_id == task_id)
    else {
        return Some(not_found(ctx, "work_task_not_found", "Work task not found"));
    };
    let (Some(pause), Some(guard)) = (action, guard) else {
        return Some(task_detail(ctx, &snapshot, task).await);
    };
    if !snapshot.is_unfinished(task) {
        let (code, message) = if snapshot.is_done(task) {
            ("task_already_done", "The work task is already complete")
        } else {
            ("work_task_not_running", "The work task is not running")
        };
        return Some(ctx.err(StatusCode::CONFLICT, code, message));
    }
    if !pause {
        let task_id = task.slice.slice_id.clone();
        if let Err(err) = run_db(ctx.db, move |db| db.check_pm_work_task_resumable(&task_id)).await
        {
            return Some(db_error_response(err, &ctx.as_batch1()));
        }
        if !snapshot.can_resume_task(task) {
            if let Some(refusal) = snapshot.provider_refusals.get(&task.slice.slice_id) {
                return Some(ctx.err(StatusCode::CONFLICT, &refusal.code, &refusal.message));
            }
            if snapshot.lacks_session_mcp(task) {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    crate::orchestration::pm_work_view::PROVIDER_MCP_UNSUPPORTED,
                    crate::orchestration::pm_work::PROVIDER_MCP_UNSUPPORTED_MESSAGE,
                ));
            }
            if snapshot.estop {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "estop_active",
                    "Emergency stop is active",
                ));
            }
            return Some(not_resumable(ctx));
        }
    }
    let change = PauseContext::from(ctx);
    let id = task_id.to_owned();
    let (reply, result) = tokio::sync::oneshot::channel();
    ctx.state.work_tasks().track(async move {
        let changed = change_locked_pause(&change, &id, pause).await;
        sync_db_events_and_notify(&change.db, &change.realtime).await;
        change.state.work_tasks().nudge();
        drop(guard);
        let _ = reply.send(changed);
    });
    if let Err(err) = result
        .await
        .unwrap_or_else(|err| Err(DbError::Io(std::io::Error::other(err))))
    {
        return Some(db_error_response(err, &ctx.as_batch1()));
    }
    Some(match load_snapshot(ctx, session_id, max_age).await {
        Ok(Some(changed)) => json_response_opts(
            StatusCode::OK,
            &json!({ "task": changed.one_task_json(task_id, chrono::Utc::now()) }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok(None) => not_found(ctx, "work_task_not_found", "Work task not found"),
        Err(err) => db_error_response(err, &ctx.as_batch1()),
    })
}

async fn task_detail(ctx: &Batch3Context<'_>, snapshot: &WorkSnapshot, task: &PmWorkTask) -> Reply {
    let now = chrono::Utc::now();
    let attempts = match attempts::load_attempts_json(ctx, snapshot, task, now).await {
        Ok(attempts) => attempts,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let mut view = snapshot.one_task_json(&task.slice.slice_id, now);
    if let Some(view_obj) = view.as_mut().and_then(Value::as_object_mut) {
        match skill_evidence::load_skill_evidence(ctx, snapshot, task, true).await {
            Ok(Some(evidence)) => {
                view_obj.insert("skillEvidence".to_string(), evidence);
            }
            Ok(None) => {}
            Err(err) => return db_error_response(err, &ctx.as_batch1()),
        }
    }
    let mut request = view
        .as_ref()
        .map(|view| view["request"].clone())
        .unwrap_or(Value::Null);
    if let Some(open) = task.open_request() {
        request["content"] = open.content.clone();
    }
    json_response_opts(
        StatusCode::OK,
        &json!({
            "task": view,
            "request": request,
            "result": task.result,
            "attempts": attempts,
            "childItems": snapshot.team_members_json(task),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn should_rollback_af_pause(current: &PmWorkTask, pause: bool, err: &DbError) -> bool {
    if !pause {
        return true;
    }
    if current.is_paused_by_user() {
        return false;
    }
    !matches!(
        err,
        DbError::NotFound { .. }
            | DbError::Conflict {
                code: "task_already_done" | "work_task_not_running",
                ..
            }
    )
}

fn may_rollback_pause_to_live(
    db: &DeskDb,
    project_id: &str,
    task_id: &str,
) -> Result<bool, DbError> {
    if db.is_estop_active()? {
        return Ok(false);
    }
    if db.get_project(project_id)?.archived_at.is_some() {
        return Ok(false);
    }
    let Some(task) = db.get_pm_work_task(task_id)? else {
        return Ok(false);
    };
    let parent = db.get_session(&task.parent_session_id)?;
    Ok(parent.archived_at.is_none()
        && parent.status != "archived"
        && !task.is_accepted()
        && task.slice.state != SliceState::Withdrawn
        && !task.is_paused_by_user())
}

struct PauseContext {
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
}

impl From<&Batch3Context<'_>> for PauseContext {
    fn from(ctx: &Batch3Context<'_>) -> Self {
        Self {
            db: Arc::clone(ctx.db),
            state: Arc::clone(ctx.state),
            realtime: Arc::clone(ctx.realtime),
            data_dir: ctx.data_dir.to_owned(),
        }
    }
}

async fn change_locked_pause(
    ctx: &PauseContext,
    task_id: &str,
    pause: bool,
) -> Result<(), DbError> {
    if ctx.state.work_tasks().is_run_done(task_id) {
        return Err(DbError::Conflict {
            code: "task_already_done",
            message: "The work task is already complete".to_string(),
        });
    }
    let task_id = task_id.to_owned();
    let data_dir = ctx.data_dir.to_path_buf();
    let current = run_db(&ctx.db, move |db| {
        let current = db
            .get_pm_work_task(&task_id)?
            .ok_or_else(|| DbError::NotFound {
                code: "work_task_not_found",
                message: "Work task not found".to_string(),
            })?;
        if !pause {
            db.check_pm_work_task_resumable(&task_id)?;
            if crate::orchestration::pm_work_view::needs_provider_check(&current) {
                let session_provider = if current.runs_in_session() && current.session_id.is_some()
                {
                    db.pm_work_session_provider(&task_id)?
                } else {
                    None
                };
                let settings = af_desk_db::read_settings_json(&data_dir);
                crate::orchestration::pm_work::check_task_provider(
                    &data_dir,
                    &current,
                    session_provider.as_deref(),
                    &settings,
                )
                .map_err(crate::orchestration::pm_work::TaskProviderError::into_conflict)?;
            }
        } else if current.is_accepted() {
            return Err(DbError::Conflict {
                code: "task_already_done",
                message: "The work task is already complete".to_string(),
            });
        } else if !current.plan_approved || current.slice.state == SliceState::Withdrawn {
            return Err(DbError::Conflict {
                code: "work_task_not_running",
                message: "The work task is not part of an approved plan".to_string(),
            });
        }
        Ok(current)
    })
    .await?;

    let ran_af = !current.runs_in_session() && current.slice.state != SliceState::Approved;
    if ran_af
        && let Err(err) = change_run_pause(&ctx.db, &ctx.data_dir, &current, pause, true).await
    {
        ctx.state
            .work_tasks()
            .invalidate_board(&current.slice.project_id)
            .await;
        return Err(err);
    }

    let task_id = current.slice.slice_id.clone();
    let db_res = run_db(&ctx.db, move |db| {
        if pause {
            db.pause_pm_work_task(&task_id)
        } else {
            db.resume_pm_work_task(&task_id)
        }
    })
    .await;
    let changed = match db_res {
        Ok(changed) => {
            if ran_af {
                ctx.state
                    .work_tasks()
                    .invalidate_board(&current.slice.project_id)
                    .await;
            }
            changed
        }
        Err(err) => {
            if ran_af {
                if should_rollback_af_pause(&current, pause, &err) {
                    let allow_rollback = if pause {
                        let pid = current.slice.project_id.clone();
                        let tid = current.slice.slice_id.clone();
                        matches!(
                            run_db(&ctx.db, move |db| may_rollback_pause_to_live(
                                db, &pid, &tid
                            ))
                            .await,
                            Ok(true)
                        )
                    } else {
                        true
                    };
                    if allow_rollback {
                        let _ =
                            change_run_pause(&ctx.db, &ctx.data_dir, &current, !pause, false).await;
                    }
                }
                ctx.state
                    .work_tasks()
                    .invalidate_board(&current.slice.project_id)
                    .await;
            }
            return Err(err);
        }
    };
    if pause && let Some(session_id) = changed.session_id.as_deref() {
        stop_conversation(ctx, session_id, changed.has_active_turn()).await?;
    }
    Ok(())
}

async fn stop_conversation(
    ctx: &PauseContext,
    session_id: &str,
    has_active_turn: bool,
) -> Result<(), DbError> {
    let still_running = |message: String| DbError::Conflict {
        code: "work_task_still_running",
        message,
    };
    let stop = if has_active_turn {
        interrupt_work_session(
            &ctx.db,
            &ctx.state,
            &ctx.realtime,
            &ctx.data_dir,
            session_id,
        )
        .await
        .map_err(|(_, message)| still_running(message))?
    } else {
        session_cli_process::finish_stop(&ctx.db, session_id).await?
    };
    match stop {
        StopState::Stopped => Ok(()),
        StopState::Stopping(left) => Err(still_running(left_process_guide(
            ProcessGuide::StopLeft,
            &left,
        ))),
    }
}

async fn stop_parent(ctx: &PauseContext, session_id: &str) -> Result<(), DbError> {
    let lookup = session_id.to_string();
    let has_active_turn = run_db(&ctx.db, move |db| db.has_active_session_turn(&lookup)).await?;
    stop_conversation(ctx, session_id, has_active_turn).await
}

fn stop_requested(body: &Value) -> Result<bool, DbError> {
    match body.get("workTasks").map(Value::as_str) {
        None => Ok(false),
        Some(Some("stop")) => Ok(true),
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_work_tasks",
            message: "workTasks must be stop".to_string(),
        }),
    }
}

pub(super) const NOT_STOPPED_CODE: &str = "work_tasks_not_stopped";

#[derive(Clone, Default)]
pub(super) struct Stopped {
    _guards: Arc<Vec<OwnedMutexGuard<()>>>,
    conversations: Vec<String>,
    tasks: Vec<String>,
}

impl Stopped {
    fn still_open(&self, db: &DeskDb) -> Result<StillOpen, DbError> {
        let is_open = |id: &String| -> Result<bool, DbError> {
            Ok(db.has_running_session_turn(id)? || !db.list_stopping_cli_processes(id)?.is_empty())
        };
        let mut still = StillOpen::default();
        let mut open = Vec::new();
        for id in &self.conversations {
            if is_open(id)? {
                still.conversations += 1;
                open.push(id.clone());
            }
        }
        for task_id in &self.tasks {
            let session = db.get_pm_work_task(task_id)?;
            let session = session.and_then(|task| task.session_id);
            if let Some(id) = session
                && is_open(&id)?
            {
                still.tasks += 1;
                open.push(id);
            }
        }
        still.left = left_processes(&stopping_rows(db, &open)?);
        Ok(still)
    }

    pub(super) fn ensure_still_stopped(&self, db: &DeskDb) -> Result<(), DbError> {
        if self.still_open(db)?.is_empty() {
            return Ok(());
        }
        Err(DbError::Conflict {
            code: NOT_STOPPED_CODE,
            message: "The conversation started again before it was put away".to_string(),
        })
    }
}

pub(super) enum BeforeLeaving {
    GoOn,
    Stopped(Stopped),
    Refused(Reply),
}

pub(super) async fn refuse_if_open(ctx: &Batch3Context<'_>, stopped: &Stopped) -> Option<Reply> {
    let watched = stopped.clone();
    match run_db(ctx.db, move |db| watched.still_open(db)).await {
        Ok(still) if still.is_empty() => None,
        Ok(_) if !may_answer(ctx.actor) => Some(owner_required(ctx)),
        Ok(still) => Some(tasks_not_stopped(ctx, &still)),
        Err(err) => Some(db_error_response(err, &ctx.as_batch1())),
    }
}

struct Leaving {
    parents: Vec<String>,
    only_task: Option<String>,
}

pub(super) async fn stop_before_archive(
    session_id: &str,
    ctx: &Batch3Context<'_>,
) -> BeforeLeaving {
    stop_open_tasks(ctx, no_session(ctx, session_id), || {
        let session_id = session_id.to_string();
        move |db: &DeskDb| {
            Ok(match db.pm_work_task_for_session(&session_id)? {
                Some(task) => Leaving {
                    parents: vec![task.parent_session_id],
                    only_task: Some(task.slice.slice_id),
                },
                None => Leaving {
                    parents: vec![session_id],
                    only_task: None,
                },
            })
        }
    })
    .await
}

pub(crate) async fn run_facts_for_delete(
    session_id: &str,
    ctx: &Batch3Context<'_>,
) -> Result<HashMap<String, RunFacts>, DbError> {
    let id = session_id.to_string();
    let parent = run_db(ctx.db, move |db: &DeskDb| {
        Ok(db
            .pm_work_task_for_session(&id)?
            .map_or(id, |task| task.parent_session_id))
    })
    .await?;
    match load_snapshot(ctx, &parent, Duration::ZERO).await {
        Ok(Some(snapshot)) => Ok(snapshot.runs),
        Ok(None) | Err(DbError::NotFound { .. }) => Ok(HashMap::new()),
        Err(err) => Err(err),
    }
}

pub(super) async fn stop_before_fresh_start(
    project_id: &str,
    ctx: &Batch3Context<'_>,
) -> BeforeLeaving {
    stop_open_tasks(ctx, no_project(ctx, project_id), || {
        let project_id = project_id.to_string();
        move |db: &DeskDb| {
            Ok(Leaving {
                parents: work_parents(db, &project_id, false)?,
                only_task: None,
            })
        }
    })
    .await
}

pub async fn stop_before_project_removal(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Reply> {
    let (target, unseen) = if *method == Method::DELETE {
        let id = path
            .strip_prefix("/api/projects/")
            .filter(|id| !id.is_empty() && !id.contains('/'))?;
        (id.to_string(), no_project(ctx, id))
    } else if *method == Method::POST && path == "/api/af/project-remove" {
        let body = ctx.parse_json_or_empty().ok()?;
        let id = non_empty_body_str(&body, &["id", "project"])?.to_string();
        let refused = ctx.err(
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "This session is not permitted to access this project.",
        );
        (id, refused)
    } else {
        return None;
    };
    let stopped = stop_open_tasks(ctx, unseen, || {
        move |db: &DeskDb| {
            Ok(Leaving {
                parents: match Registry::removal_id(db, target)? {
                    Some(project_id) => work_parents(db, &project_id, true)?,
                    None => Vec::new(),
                },
                only_task: None,
            })
        }
    })
    .await;
    match stopped {
        BeforeLeaving::GoOn => None,
        BeforeLeaving::Stopped(stopped) => refuse_if_open(ctx, &stopped).await,
        BeforeLeaving::Refused(reply) => Some(reply),
    }
}

fn work_parents(db: &DeskDb, project_id: &str, archived: bool) -> Result<Vec<String>, DbError> {
    let mut parents = Vec::new();
    for id in db.list_pm_work_parents()? {
        let session = db.get_session(&id)?;
        if (archived || session.archived_at.is_none())
            && session.project_id.as_deref() == Some(project_id)
        {
            parents.push(id);
        }
    }
    for id in db.list_open_pm_conversations(project_id)? {
        if !parents.contains(&id) && (archived || db.get_session(&id)?.archived_at.is_none()) {
            parents.push(id);
        }
    }
    Ok(parents)
}

fn stopping_rows(
    db: &DeskDb,
    session_ids: &[String],
) -> Result<Vec<SessionCliProcessRecord>, DbError> {
    let mut rows = Vec::new();
    for id in session_ids {
        rows.extend(db.list_stopping_cli_processes(id)?);
    }
    Ok(rows)
}

#[derive(Default)]
struct StillOpen {
    tasks: usize,
    conversations: usize,
    left: Vec<LeftProcess>,
}

impl StillOpen {
    fn is_empty(&self) -> bool {
        self.tasks == 0 && self.conversations == 0
    }
}

fn tasks_not_stopped(ctx: &Batch3Context<'_>, still: &StillOpen) -> Reply {
    let what = if still.tasks == 0 {
        "The conversation could not be stopped"
    } else {
        "Some work tasks could not be stopped"
    };
    let mut message = format!("{what}. Send the request again without workTasks to go on");
    let mut body = json!({
        "error": { "code": NOT_STOPPED_CODE },
        "openCount": still.tasks,
    });
    if still.conversations > 0 {
        body["openConversations"] = json!(still.conversations);
    }
    if !still.left.is_empty() {
        let guide = left_process_guide(ProcessGuide::StopLeft, &still.left);
        message = format!("{message}. {guide}");
        body["leftProcesses"] = json!(still.left);
        body["howToEnd"] = json!(guide);
    }
    body["error"]["message"] = json!(message);
    json_response_opts(StatusCode::CONFLICT, &body, ctx.csp_host, ctx.skip_csp)
}

async fn stop_open_tasks<F>(
    ctx: &Batch3Context<'_>,
    unseen: Reply,
    find: impl FnOnce() -> F,
) -> BeforeLeaving
where
    F: FnOnce(&DeskDb) -> Result<Leaving, DbError> + Send + 'static,
{
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(ctx.data_dir)) {
        return BeforeLeaving::GoOn;
    }
    let db_reply = |err| BeforeLeaving::Refused(db_error_response(err, &ctx.as_batch1()));
    let Ok(body) = ctx.parse_json_or_empty() else {
        return BeforeLeaving::GoOn;
    };
    match stop_requested(&body) {
        Ok(true) => {}
        Ok(false) => return BeforeLeaving::GoOn,
        Err(err) => return db_reply(err),
    }
    let leaving = match run_db(ctx.db, find()).await {
        Ok(leaving) => leaving,
        Err(err) => return db_reply(err),
    };
    let mut snapshots = Vec::new();
    let mut parents = Vec::new();
    for session_id in &leaving.parents {
        let id = session_id.clone();
        match run_db(ctx.db, move |db| db.get_session(&id)).await {
            Ok(session) if holds_work_tasks(&session) => {}
            Ok(_) => continue,
            Err(err) => return db_reply(err),
        }
        match may_see(ctx, session_id).await {
            Ok(true) => parents.push(session_id.clone()),
            Ok(false) => return BeforeLeaving::Refused(unseen),
            Err(reply) => return BeforeLeaving::Refused(*reply),
        }
    }
    let scope = parents.clone();
    let only = leaving.only_task.clone();
    let ids = run_db(ctx.db, move |db| {
        let mut ids = Vec::new();
        for parent in scope {
            ids.extend(db.pm_work_task_ids(&parent, only.as_deref())?);
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    })
    .await;
    let ids = match ids {
        Ok(ids) => ids,
        Err(err) => return db_reply(err),
    };
    let mut guards = Vec::new();
    for id in &ids {
        guards.push(ctx.state.work_tasks().pause_lock(id).lock_owned().await);
    }
    for session_id in &parents {
        match load_snapshot(ctx, session_id, Duration::ZERO).await {
            Ok(Some(snapshot)) => snapshots.push(snapshot),
            Ok(None) => {}
            Err(err) => return db_reply(err),
        }
    }
    let only_task = leaving.only_task.as_deref();
    let watched: Vec<String> = snapshots
        .iter()
        .flat_map(|snapshot| &snapshot.tasks)
        .filter(|task| only_task.is_none_or(|only| only == task.slice.slice_id))
        .filter_map(|task| task.session_id.clone())
        .collect();
    let stopped = Stopped {
        _guards: Arc::new(guards),
        conversations: if only_task.is_some() {
            Vec::new()
        } else {
            parents.clone()
        },
        tasks: snapshots
            .iter()
            .flat_map(|snapshot| {
                let tasks = snapshot.tasks.iter();
                tasks.filter(move |task| snapshot.is_unfinished(task))
            })
            .map(|task| task.slice.slice_id.clone())
            .filter(|id| only_task.is_none_or(|only| only == id))
            .collect(),
    };
    if stopped
        .tasks
        .iter()
        .any(|id| ids.binary_search(id).is_err())
    {
        return BeforeLeaving::Refused(tasks_not_stopped(
            ctx,
            &StillOpen {
                tasks: stopped.tasks.len(),
                ..StillOpen::default()
            },
        ));
    }
    let stopping_sessions: HashSet<String> =
        match run_db(ctx.db, move |db| stopping_rows(db, &watched)).await {
            Ok(rows) => rows.into_iter().map(|row| row.session_id).collect(),
            Err(err) => return db_reply(err),
        };
    let is_stopping = |task: &PmWorkTask| {
        task.session_id
            .as_ref()
            .is_some_and(|id| stopping_sessions.contains(id))
    };
    let mut open: Vec<&PmWorkTask> = snapshots
        .iter()
        .flat_map(|snapshot| {
            snapshot
                .tasks
                .iter()
                .filter(move |task| snapshot.is_unfinished(task))
                .filter(|task| {
                    let board_live = !task.runs_in_session()
                        && snapshot
                            .runs
                            .get(&task.slice.slice_id)
                            .is_some_and(|run| run.board_paused == Some(false));
                    !task.is_paused_by_user()
                        || task.has_active_turn()
                        || board_live
                        || is_stopping(task)
                })
        })
        .filter(|task| only_task.is_none_or(|only| only == task.slice.slice_id))
        .collect();
    if !may_answer(ctx.actor) {
        let watched = if only_task.is_some() {
            Vec::new()
        } else {
            parents
        };
        let has_open_parent = run_db(ctx.db, move |db| {
            for id in &watched {
                if db.has_active_session_turn(id)? {
                    return Ok(true);
                }
            }
            Ok(!stopping_rows(db, &watched)?.is_empty())
        })
        .await;
        return match has_open_parent {
            Ok(false) if open.is_empty() => BeforeLeaving::Stopped(stopped),
            Ok(_) => BeforeLeaving::Refused(owner_required(ctx)),
            Err(err) => db_reply(err),
        };
    }
    let stopped_parents = if only_task.is_some() {
        Vec::new()
    } else {
        parents
    };
    let stopped_tasks: Vec<String> = open
        .iter()
        .map(|task| task.slice.slice_id.clone())
        .collect();
    if stopped_parents.is_empty() && stopped_tasks.is_empty() {
        return BeforeLeaving::Stopped(stopped);
    }
    open.sort_by(|a, b| a.slice.slice_id.cmp(&b.slice.slice_id));
    let recorded_parents = stopped_parents.clone();
    let mut recorded = match run_db(ctx.db, move |db| {
        db.record_pm_work_stop(&recorded_parents, &stopped_tasks)
    })
    .await
    {
        Ok(recorded) => recorded,
        Err(err) => return db_reply(err),
    };
    let mut still = StillOpen::default();
    let mut left_tasks = Vec::new();
    let mut left_conversations = Vec::new();
    let mut failed = None;
    let change = PauseContext::from(ctx);
    for task in &open {
        match change_locked_pause(&change, &task.slice.slice_id, true).await {
            Ok(()) => {
                recorded
                    .runs
                    .retain(|run| run.task_id != task.slice.slice_id);
            }
            Err(DbError::Conflict { .. }) => {
                still.tasks += 1;
                left_tasks.push(task.slice.slice_id.clone());
            }
            Err(err) => failed = failed.or(Some(err)),
        }
    }
    if (still.tasks > 0 || failed.is_some())
        && let Err(err) = run_db(ctx.db, move |db| db.take_back_pm_stop(&recorded)).await
    {
        return db_reply(err);
    }
    if let Some(err) = failed {
        return db_reply(err);
    }
    if still.tasks == 0 {
        for parent in &stopped_parents {
            match stop_parent(&change, parent).await {
                Ok(()) => {}
                Err(DbError::Conflict { .. }) => {
                    still.conversations += 1;
                    left_conversations.push(parent.clone());
                }
                Err(err) => return db_reply(err),
            }
        }
    }
    ctx.state.work_tasks().nudge();
    if still.is_empty() {
        return BeforeLeaving::Stopped(stopped);
    }
    let left = run_db(ctx.db, move |db| {
        let mut watched = left_conversations;
        for id in &left_tasks {
            watched.extend(db.get_pm_work_task(id)?.and_then(|task| task.session_id));
        }
        stopping_rows(db, &watched)
    });
    match left.await {
        Ok(rows) => still.left = left_processes(&rows),
        Err(err) => return db_reply(err),
    }
    BeforeLeaving::Refused(tasks_not_stopped(ctx, &still))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use af_desk_db::write_sessions::TurnOrigin;
    use af_desk_db::{
        DeskDb, NewPmSwarmSlice, NewPmWorkTask, NewWorkRequest, PmWorkPlanInput, SliceMode,
        SliceProvenance, WorkCompletion, WorkRequest, WorkRequestPhase, WorkRequestType,
        WorkSendOutcome,
    };
    use http_body_util::BodyExt;

    use super::*;
    use crate::auth::IngressMode;
    use crate::batch2_state::Batch2State;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::orchestration::pm_work::updated_frame;
    use crate::orchestration::pm_work_tools::{
        ASK_OWNER, REQUEST_SEND, SUBMIT_RESULT, execute_work_task_tool,
    };
    use crate::routes_batch3::Batch3State;
    use crate::routes_batch3::connectors_runtime::{
        connector_vault_key, send_approved_work_message,
    };
    use crate::routes_wave0::HostRuntimeState;
    use crate::vault::{InMemoryKeyStore, MapEnvLookup, PersistenceMode, ServerVault};

    const OWNER: &str = "desktop_owner:local-human";

    fn planned(name: &str) -> NewPmWorkTask {
        NewPmWorkTask {
            slice: NewPmSwarmSlice {
                slice_id: format!("slice-{name}"),
                project_id: String::new(),
                mode: SliceMode::Plan,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: "[]".to_string(),
                plan_id: Some("plan".to_string()),
                plan_sha: Some("sha".to_string()),
                authorized_estop_epoch: 0,
                request_id: af_desk_db::plan_slice_request_id("plan", name, 0),
                pinned_provider: "claude".to_string(),
                pinned_model: "model".to_string(),
                pinned_effort: None,
            },
            completion: WorkCompletion::HumanApproval,
            kind: None,
            title: None,
            depends_on: Vec::new(),
        }
    }

    struct Bench {
        dir: PathBuf,
        db: Arc<DeskDb>,
        project_id: String,
        pm: String,
        b2: Arc<Batch2State>,
        b3: Arc<Batch3State>,
        b4: Arc<Batch4State>,
        model_discovery: ModelDiscoveryCache,
        host_state: HostRuntimeState,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Bench {
        fn new(tasks: Vec<NewPmWorkTask>) -> Self {
            let dir = std::env::temp_dir().join(format!("af-work-tasks-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(
                dir.join("settings.json"),
                json!({ "sessions": { "pmWorkTasks": true } }).to_string(),
            )
            .expect("settings");
            let db = Arc::new(
                DeskDb::open(
                    &dir.join("desk.db"),
                    Some(&af_desk_db::test_support::migrations_dir()),
                )
                .expect("db"),
            );
            let project = db
                .create_project(&json!({ "name": "Alpha", "path": dir.display().to_string() }))
                .expect("project")
                .0;
            let (pm, _) = db
                .create_session(
                    &json!({ "projectId": project.id, "role": "pm", "provider": "claude" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("pm");
            let tasks: Vec<_> = tasks
                .into_iter()
                .map(|mut task| {
                    task.slice.project_id = project.id.clone();
                    task
                })
                .collect();
            db.create_pm_work_plan(&PmWorkPlanInput {
                parent_session_id: &pm.id,
                project_id: &project.id,
                plan_id: "plan",
                plan_sha: "sha",
                body_json: "{}",
                tasks: &tasks,
            })
            .expect("plan");
            db.decide_pm_batch(&project.id, "plan", "sha", true, |_, _| Ok(()))
                .expect("approve");
            Self {
                dir,
                db,
                project_id: project.id,
                pm: pm.id,
                b2: Arc::new(Batch2State::default()),
                b3: Arc::new(Batch3State::default()),
                b4: Arc::new(Batch4State::default()),
                model_discovery: ModelDiscoveryCache::new(None),
                host_state: HostRuntimeState::new(HostMode::Normal),
            }
        }

        fn start(&self, name: &str) -> String {
            self.db
                .start_pm_work_session(&format!("slice-{name}"), &[], "시작")
                .expect("start")
                .session_id
                .expect("session")
        }

        async fn call(
            &self,
            actor: &str,
            method: Method,
            path: &str,
            body: Option<&Value>,
        ) -> (StatusCode, Value) {
            let body = body.map(Value::to_string).unwrap_or_default();
            let ingress = IngressMode::Local;
            let ctx = Batch3Context {
                model_discovery: &self.model_discovery,
                db: &self.db,
                b2: &self.b2,
                state: &self.b3,
                realtime: &self.b4,
                data_dir: &self.dir,
                host_state: &self.host_state,
                ingress_mode: &ingress,
                actor,
                install_token: "install",
                version: "0.0.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: None,
                raw_query: None,
                body: body.as_bytes(),
            };
            let reply = crate::routes_batch3::try_handle_batch3(&method, path, &ctx)
                .await
                .expect("handled");
            let status = reply.status();
            let raw = reply.into_body().collect().await.expect("body").to_bytes();
            (status, serde_json::from_slice(&raw).expect("json body"))
        }

        async fn read(&self, path: &str) -> Value {
            let (status, body) = self.call(OWNER, Method::GET, path, None).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            body
        }

        fn seed_teammates(&self, session_id: &str, mates: &Value) {
            self.db
                .with_conn(|conn| {
                    for mate in mates.as_array().expect("mates") {
                        let mut card = mate.clone();
                        card["kind"] = json!("subagent");
                        card["childThreadId"] = mate["id"].clone();
                        let added = conn.execute(
                            "INSERT INTO items (session_id, id, thread_id, turn_id, position, \
                             kind, status, data, created_at, updated_at) \
                             SELECT session_id, ?2, thread_id, id, (SELECT MAX(position) + 1 \
                             FROM items WHERE session_id = ?1), 'subagent', ?3, ?4, ?5, ?5 \
                             FROM turns WHERE session_id = ?1 AND status = 'running'",
                            af_desk_db::rusqlite::params![
                                session_id,
                                mate["id"].as_str(),
                                mate["status"].as_str(),
                                card.to_string(),
                                FIXED_TIME
                            ],
                        )?;
                        assert_eq!(added, 1, "{mate}");
                    }
                    Ok(())
                })
                .expect("teammates");
        }

        fn connect_channels(&self) {
            self.db
                .create_bot(&json!({
                    "botId": "publisher",
                    "slug": "publisher",
                    "displayName": "publisher",
                    "agentHarness": "codex",
                    "subagentConfig": { "mode": "off" },
                }))
                .expect("bot");
            for (id, kind, label) in [
                ("team-channel", "slack", "홍보 채널"),
                ("team-mail", "gmail", "홍보 메일"),
            ] {
                self.db
                    .upsert_connector(&json!({
                        "id": id, "kind": kind, "label": label, "accountLabel": label,
                    }))
                    .expect("connector");
                self.db
                    .upsert_bot_channel_binding(
                        "publisher",
                        id,
                        "send_with_approval",
                        true,
                        &json!({}),
                    )
                    .expect("binding");
            }
        }

        fn connect_slack_to(&self, api_base_url: &str) {
            let vault = ServerVault::with_backends(
                None,
                Arc::new(InMemoryKeyStore::new()),
                Arc::new(MapEnvLookup::empty()),
            );
            let key = connector_vault_key("team-channel").expect("key");
            let secrets = json!({ "botToken": "synthetic-channel-value" }).to_string();
            vault
                .set_secret(&key, &secrets, PersistenceMode::MemoryOnly)
                .expect("secret");
            self.b3.set_vault(Some(Arc::new(vault)));
            self.db
                .upsert_connector(&json!({
                    "id": "team-channel", "kind": "slack", "label": "홍보 채널",
                    "accountLabel": "홍보 채널", "apiBaseUrl": api_base_url,
                }))
                .expect("connector");
        }

        async fn detail(&self, name: &str) -> Value {
            self.read(&format!(
                "/api/sessions/{}/work-tasks/slice-{name}",
                self.pm
            ))
            .await
        }

        async fn use_tool(&self, session_id: &str, tool: &str, args: Value) {
            execute_work_task_tool(tool, &args, session_id, &self.db)
                .await
                .expect(tool);
        }

        async fn answer(&self, name: &str, response: Value) {
            let request = self.detail(name).await["request"].clone();
            let path = format!(
                "/api/sessions/{}/respond",
                request["sessionId"].as_str().expect("session")
            );
            let body = json!({ "requestId": request["id"], "response": response });
            let (status, reply) = self.call(OWNER, Method::POST, &path, Some(&body)).await;
            assert_eq!(status, StatusCode::OK, "{name}: {reply}");
        }

        async fn wait_for_pause_lock_queue(&self, task_id: &str, requests: usize) {
            let task_lock = self.b3.work_tasks().pause_lock(task_id);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while Arc::strong_count(&task_lock) <= requests {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for {requests} requests on the pause lock"
                );
                tokio::task::yield_now().await;
            }
        }

        fn finish_send(&self, name: &str, outcome: &WorkSendOutcome) {
            let task_id = format!("slice-{name}");
            self.db
                .begin_pm_work_send(&task_id)
                .expect("begin send")
                .expect("approved send");
            self.db
                .finish_pm_work_send(&task_id, outcome)
                .expect("finish send");
        }
    }

    #[tokio::test]
    async fn only_people_answer_pause_and_resume_work_tasks() {
        let bench = Bench::new(vec![planned("one"), planned("two")]);
        let session_id = bench.start("one");
        let request = bench
            .db
            .open_pm_work_request(
                &session_id,
                &NewWorkRequest {
                    request_type: WorkRequestType::Question,
                    title: "질문".to_string(),
                    body: String::new(),
                    content: json!({}),
                    options: Vec::new(),
                },
            )
            .expect("request");
        let answer = json!({
            "requestId": request.id,
            "response": { "kind": "answer", "answers": { "answer": ["네"] } },
        });
        let respond = format!("/api/sessions/{session_id}/respond");
        let pause = format!("/api/sessions/{}/work-tasks/slice-two/pause", bench.pm);
        for (actor, allowed) in [
            ("bot:publisher", false),
            ("proxy", false),
            ("anonymous", false),
            ("qa:node", false),
            ("mobile:readonly", false),
            (OWNER, true),
        ] {
            for (path, body) in [(&respond, Some(&answer)), (&pause, None)] {
                let (status, reply) = bench.call(actor, Method::POST, path, body).await;
                assert_eq!(
                    status == StatusCode::OK,
                    allowed,
                    "{actor} {path}: {status} {reply}"
                );
                if !allowed {
                    assert!(
                        matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
                        "{actor} {path}: {status}"
                    );
                }
            }
        }

        let other = bench.dir.join("other");
        std::fs::create_dir_all(&other).expect("other dir");
        let project = bench
            .db
            .create_project(&json!({ "name": "Beta", "path": other.display().to_string() }))
            .expect("other project")
            .0;
        let (pm, _) = bench
            .db
            .create_session(
                &json!({ "projectId": project.id, "role": "pm", "provider": "claude" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("PM without tasks");
        bench
            .db
            .append_session_turn_message(
                &pm.id,
                "messages",
                &json!({ "text": "go" }),
                TurnOrigin::Owner,
            )
            .expect("the PM is answering");
        let archive = format!("/api/sessions/{}/archive", pm.id);
        let stop = json!({ "workTasks": "stop" });
        for (actor, want) in [
            ("bot:publisher", StatusCode::FORBIDDEN),
            ("qa:node", StatusCode::FORBIDDEN),
            (OWNER, StatusCode::OK),
        ] {
            let (status, reply) = bench.call(actor, Method::POST, &archive, Some(&stop)).await;
            assert_eq!(status, want, "{actor}: {reply}");
            if want == StatusCode::FORBIDDEN {
                assert_eq!(reply["error"]["code"], "owner_required", "{actor}: {reply}");
                let kept = bench.db.get_session(&pm.id).expect("PM");
                assert!(kept.archived_at.is_none(), "{actor}");
            }
        }
    }

    #[tokio::test]
    async fn stopping_all_reaches_every_task_and_counts_the_ones_it_could_not_stop() {
        let checks = NewPmWorkTask {
            completion: WorkCompletion::Checks,
            ..planned("a-page")
        };
        let bench = Bench::new(vec![checks, planned("b-copy"), planned("c-mail")]);
        bench
            .db
            .claim_pm_work_run("slice-a-page", &[])
            .expect("claim");
        let cut_off = bench
            .db
            .recover_pm_work_tasks_on_restart()
            .expect("recover");
        assert_eq!(cut_off[0].state, SliceState::Unknown);
        bench.start("b-copy");
        bench
            .db
            .append_session_turn_message(
                &bench.pm,
                "messages",
                &json!({ "text": "go" }),
                af_desk_db::write_sessions::TurnOrigin::Owner,
            )
            .expect("the PM is answering");
        let archive = format!("/api/sessions/{}/archive", bench.pm);
        let stop = json!({ "workTasks": "stop" });
        for _ in 0..2 {
            let (status, left) = bench.call(OWNER, Method::POST, &archive, Some(&stop)).await;
            let pm_goes_on: bool = bench
                .db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT stop_reason IS NULL FROM turns WHERE session_id = ?1",
                        [&bench.pm],
                        |r| r.get(0),
                    )?)
                })
                .expect("PM turn");
            assert!(
                pm_goes_on,
                "a stop that was refused leaves the PM as it was"
            );
            assert_eq!(status, StatusCode::CONFLICT, "{left}");
            assert_eq!(left["error"]["code"], "work_tasks_not_stopped", "{left}");
            assert_eq!(left["openCount"], 1, "{left}");
            assert_eq!(
                bench.detail("a-page").await["task"]["reason"],
                "start_unknown"
            );
            for name in ["b-copy", "c-mail"] {
                assert_eq!(bench.detail(name).await["task"]["reason"], "user", "{name}");
            }
        }
        let (status, reply) = bench.call(OWNER, Method::POST, &archive, None).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
    }

    fn approved_send(content: Value) -> WorkRequest {
        WorkRequest {
            id: "wreq-send".to_string(),
            request_type: WorkRequestType::Send,
            phase: WorkRequestPhase::Sending,
            title: "보낼까요?".to_string(),
            content,
            options: Vec::new(),
            created_at: FIXED_TIME.to_string(),
            turn_id: None,
            approved_epoch: Some(0),
        }
    }

    #[tokio::test]
    async fn a_stop_between_the_approval_and_the_send_keeps_the_send_back() {
        let bench = Bench::new(vec![planned("one"), planned("two")]);
        bench.connect_channels();
        bench.connect_slack_to("http://connector.invalid/api");
        let session_id = bench.start("one");
        bench
            .use_tool(
                &session_id,
                REQUEST_SEND,
                json!({ "connectorId": "team-channel", "recipients": ["C1"], "body": "본문" }),
            )
            .await;
        bench
            .answer(
                "one",
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await;
        let request = bench
            .db
            .begin_pm_work_send("slice-one")
            .expect("begin send")
            .expect("approved send");
        for stopped in [true, false] {
            bench.db.set_estop(stopped).expect("stop and start again");
        }
        let outcome = send_approved_work_message(&bench.db, &bench.b3, &bench.dir, &request).await;
        assert!(
            matches!(&outcome, WorkSendOutcome::NotSent { reason } if reason.contains("estop_epoch_changed")),
            "{outcome:?}"
        );
    }

    #[tokio::test]
    async fn an_approval_that_sent_nothing_does_not_stay_usable() {
        let bench = Bench::new(vec![planned("one"), planned("two")]);
        bench.connect_channels();
        let request = approved_send(json!({
            "connectorId": "team-mail",
            "kind": "gmail",
            "accountLabel": "홍보 메일",
            "botId": "publisher",
            "recipients": ["press@example.com"],
            "subject": "안내",
            "body": "본문",
        }));
        let outcome = send_approved_work_message(&bench.db, &bench.b3, &bench.dir, &request).await;
        assert!(
            matches!(&outcome, WorkSendOutcome::NotSent { reason } if reason.contains("credentials")),
            "{outcome:?}"
        );
        let approvals = bench
            .db
            .list_bot_approvals(Some("publisher"))
            .expect("approvals");
        assert_eq!(approvals.len(), 1, "{approvals:?}");
        assert_eq!(approvals[0]["status"], "void", "{approvals:?}");
    }

    #[tokio::test]
    async fn a_send_that_cannot_start_curl_is_not_sent_and_voids_its_approval() {
        const CHILD: &str = "AF_WORK_SEND_WITHOUT_CURL";
        if std::env::var_os(CHILD).is_none() {
            let empty = std::env::temp_dir().join(format!("af-no-curl-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&empty).expect("empty path");
            let (_, tests) = module_path!().split_once("::").expect("module path");
            let ran = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .arg(format!(
                    "{tests}::a_send_that_cannot_start_curl_is_not_sent_and_voids_its_approval"
                ))
                .arg("--exact")
                .env(CHILD, "1")
                .env("PATH", &empty)
                .output()
                .expect("child test");
            let _ = std::fs::remove_dir_all(&empty);
            let said = String::from_utf8_lossy(&ran.stdout);
            assert!(
                ran.status.success() && said.contains("1 passed"),
                "{said}\n{}",
                String::from_utf8_lossy(&ran.stderr)
            );
            return;
        }
        let expected = WorkSendOutcome::NotSent {
            reason: "egress_exec_failed: Failed to start outbound HTTP request".to_string(),
        };
        let bench = Bench::new(vec![planned("one"), planned("two")]);
        bench.connect_channels();
        bench.connect_slack_to("http://connector.test.example/api");
        bench.b3.set_connector_egress_override(
            "connector.test.example:80",
            std::net::SocketAddr::from(([127, 0, 0, 1], 9)),
        );
        let request = approved_send(json!({
            "connectorId": "team-channel",
            "kind": "slack",
            "accountLabel": "홍보 채널",
            "botId": "publisher",
            "recipients": ["C1"],
            "body": "본문",
        }));
        let outcome = send_approved_work_message(&bench.db, &bench.b3, &bench.dir, &request).await;
        assert_eq!(outcome, expected);
        let approvals = bench
            .db
            .list_bot_approvals(Some("publisher"))
            .expect("approvals");
        assert_eq!(approvals.len(), 1, "{approvals:?}");
        let approval_id = approvals[0]["approvalId"].as_str().expect("approval id");
        let approval = bench
            .db
            .load_outbound_send_approval(approval_id)
            .expect("load approval")
            .expect("send approval");
        assert_eq!(approval.send_status, "void");
    }

    const FIXED_TIME: &str = "2026-12-23T05:00:00.000000+00:00";
    const FIXED_REVISION: &str = "0123456789abcdef";

    fn settle(value: &mut Value, ids: &BTreeMap<String, String>) {
        match value {
            Value::Array(items) => items.iter_mut().for_each(|item| settle(item, ids)),
            Value::Object(fields) => {
                for (key, field) in fields {
                    match (key.as_str(), &*field) {
                        (
                            "createdAt" | "startedAt" | "endedAt" | "latestAnswerAt" | "at",
                            Value::String(time),
                        ) => {
                            chrono::DateTime::parse_from_rfc3339(time).expect(key);
                            *field = json!(FIXED_TIME);
                        }
                        ("elapsedMs", Value::Number(elapsed)) => {
                            assert!(elapsed.is_u64(), "{elapsed}");
                            *field = json!(60_000);
                        }
                        ("revision", Value::String(revision)) => {
                            assert_eq!(revision.len(), FIXED_REVISION.len());
                            assert!(revision.bytes().all(|byte| byte.is_ascii_hexdigit()));
                            *field = json!(FIXED_REVISION);
                        }
                        _ => settle(field, ids),
                    }
                }
            }
            Value::String(text) => {
                if let Some(name) = ids.get(text.as_str()) {
                    text.clone_from(name);
                }
            }
            _ => {}
        }
    }

    async fn retried_detail(ids: &mut BTreeMap<String, String>) -> Value {
        let copy = NewPmWorkTask {
            kind: Some("ad".to_string()),
            title: Some("광고 문구".to_string()),
            ..planned("copy")
        };
        let bench = Bench::new(vec![copy, planned("other")]);
        let fail_turn = |session_id: &str| {
            bench
                .db
                .with_conn(|conn| {
                    let changed = conn.execute(
                        "UPDATE turns SET status = 'failed', completed_at = ?2 \
                         WHERE session_id = ?1 AND status = 'running'",
                        af_desk_db::rusqlite::params![session_id, FIXED_TIME],
                    )?;
                    assert_eq!(changed, 1);
                    Ok(())
                })
                .expect("fail turn");
        };
        let start_turn = |slice_id: &str, session_id: &str, key: &str| {
            bench
                .db
                .append_session_turn_message(
                    session_id,
                    "messages",
                    &json!({ "input": { "text": "시작" }, "clientMessageId": key }),
                    TurnOrigin::Host,
                )
                .expect("turn");
            bench
                .db
                .finish_pm_work_message(slice_id, &format!("work-start-{slice_id}"))
                .expect("finish message");
        };
        let retry = |attempt: u32, prev_slice: &str, next_slice: &str| {
            let mut slice = planned("copy").slice;
            slice.slice_id = next_slice.to_string();
            slice.project_id = bench.project_id.clone();
            slice.request_id = af_desk_db::plan_slice_request_id("plan", "copy", attempt);
            bench
                .db
                .prepare_pm_batch_retry(
                    &bench.project_id,
                    "plan",
                    "sha",
                    &[("copy".to_string(), prev_slice.to_string())],
                    vec![slice],
                    |_, _| Ok(()),
                )
                .expect("retry");
            bench
                .db
                .start_pm_work_session(next_slice, &[], "시작")
                .expect("start retry")
                .session_id
                .expect("retry session")
        };

        let first_session = bench.start("copy");
        start_turn("slice-copy", &first_session, "retry-start-1");
        fail_turn(&first_session);

        let second_session = retry(1, "slice-copy", "slice-copy-2");
        start_turn("slice-copy-2", &second_session, "retry-start-2");
        fail_turn(&second_session);
        bench
            .db
            .set_session_archived(&second_session, true)
            .expect("archive session 2");

        let third_session = retry(2, "slice-copy-2", "slice-copy-3");
        start_turn("slice-copy-3", &third_session, "retry-start-3");
        bench
            .use_tool(
                &third_session,
                SUBMIT_RESULT,
                json!({ "title": "문구를 확인해 주세요", "content": "다시 쓴 문구" }),
            )
            .await;
        bench
            .answer(
                "copy-3",
                json!({ "kind": "approval", "decision": "allow_once" }),
            )
            .await;

        ids.insert(first_session, "session-copy-1".to_string());
        ids.insert(third_session, "session-copy-3".to_string());
        bench.detail("copy-3").await
    }

    #[tokio::test]
    async fn responses_match_the_fixture_every_client_reads() {
        let with =
            |name: &str, kind: &str, title: &str, completion, depends_on: &[&str]| NewPmWorkTask {
                completion,
                kind: Some(kind.to_string()),
                title: Some(title.to_string()),
                depends_on: depends_on.iter().map(ToString::to_string).collect(),
                ..planned(name)
            };
        let (choice, approval) = (WorkCompletion::HumanChoice, WorkCompletion::HumanApproval);
        let bench = Bench::new(vec![
            with("poster", "design", "포스터 시안", choice, &[]),
            with("copy", "ad", "광고 문구", approval, &[]),
            with("survey", "research", "경쟁 상품 조사", approval, &[]),
            with("mail", "ad", "안내 메일", approval, &[]),
            with("notice", "ad", "채널 공지", approval, &[]),
            with(
                "page",
                "dev",
                "신청 화면",
                WorkCompletion::Checks,
                &["poster", "copy"],
            ),
        ]);
        bench.connect_channels();

        let mut ids = BTreeMap::from([
            (bench.pm.clone(), "session-pm".to_string()),
            (bench.project_id.clone(), "project-1".to_string()),
        ]);
        let mut sessions = BTreeMap::new();
        for name in ["poster", "copy", "survey", "mail", "notice"] {
            let session_id = bench.start(name);
            bench
                .db
                .append_session_turn_message(
                    &session_id,
                    "messages",
                    &json!({ "input": { "text": "시작" }, "clientMessageId": format!("start-{name}") }),
                    TurnOrigin::Host,
                )
                .expect("turn");
            ids.insert(session_id.clone(), format!("session-{name}"));
            sessions.insert(name, session_id);
        }
        for (name, tool, args) in [
            (
                "poster",
                SUBMIT_RESULT,
                json!({ "title": "시안을 골라 주세요", "summary": "두 가지 색으로 그렸어요", "options": [
                    { "title": "따뜻한 색", "format": "svg", "content": "<svg xmlns='http://www.w3.org/2000/svg'/>" },
                    { "title": "차가운 색", "format": "html", "content": "<p>차가운 색</p>" },
                ] }),
            ),
            (
                "copy",
                SUBMIT_RESULT,
                json!({ "title": "문구를 확인해 주세요", "content": "**내일** 신청하세요" }),
            ),
            (
                "survey",
                ASK_OWNER,
                json!({ "question": "어느 지역을 볼까요?", "context": "두 곳의 자료가 있어요", "options": ["서울", "부산"] }),
            ),
            (
                "mail",
                REQUEST_SEND,
                json!({
                    "connectorId": "team-mail",
                    "recipients": ["press@example.com", "partner@example.com"],
                    "subject": "신청 안내",
                    "body": "내일 10시에 신청을 엽니다.",
                    "threadId": "thread-1",
                }),
            ),
            (
                "notice",
                REQUEST_SEND,
                json!({
                    "connectorId": "team-channel",
                    "recipients": ["#launch"],
                    "body": "내일 10시에 신청을 엽니다.",
                }),
            ),
        ] {
            bench.use_tool(&sessions[name], tool, args).await;
        }

        bench
            .db
            .append_session_turn_message(
                &bench.pm,
                "messages",
                &json!({ "input": { "text": "팀으로 해 줘" }, "clientMessageId": "team" }),
                TurnOrigin::Host,
            )
            .expect("team turn");
        bench.seed_teammates(&bench.pm, &json!([
            { "id": "mate-plan", "description": "자료 나누기", "status": "completed", "summary": "두 묶음으로 나눴어요", "stats": { "totalTokens": 16237 } },
            { "id": "mate-read", "description": "후기 읽기", "status": "in_progress" },
        ]));
        bench.seed_teammates(&sessions["survey"], &json!([
            { "id": "mate-lead", "description": "조사 진행", "agentType": "coordinator", "status": "in_progress" },
            { "id": "mate-price", "description": "가격 조사", "agentType": "research", "model": "model", "status": "completed", "summary": "세 곳의 가격을 모았어요", "stats": { "totalTokens": 17959 } },
            { "id": "mate-review", "description": "후기 조사", "status": "in_progress" },
            { "id": "mate-visit", "description": "매장 조사", "status": "in_progress", "waiting": "approval" },
            { "id": "mate-photo", "description": "사진 조사", "status": "in_progress", "waiting": "usage_limit" },
            { "id": "mate-news", "description": "기사 조사", "status": "failed", "summary": "기사를 열지 못했어요" },
            { "id": "mate-blog", "description": "블로그 조사", "status": "cancelled" },
            { "id": "mate-forum", "description": "모임 조사", "status": "cancelled", "unconfirmed": true },
        ]));

        let list_path = format!("/api/sessions/{}/work-tasks", bench.pm);
        let list = bench.read(&list_path).await;
        let snapshot = bench
            .b3
            .work_tasks()
            .load(&bench.db, &bench.dir, &bench.pm, false, READ_BOARD_MAX_AGE)
            .await
            .expect("load")
            .expect("snapshot");
        let event = updated_frame(
            &snapshot,
            list["revision"].as_str().expect("revision"),
            chrono::Utc::now(),
        );

        let mut details = serde_json::Map::new();
        for (key, name) in [
            ("choiceOpen", "poster"),
            ("approvalOpen", "copy"),
            ("questionOpen", "survey"),
            ("sendOpen", "mail"),
        ] {
            details.insert(key.to_string(), bench.detail(name).await);
        }
        let allow = json!({ "kind": "approval", "decision": "allow_once" });
        let pick = |id: &str| json!({ "kind": "answer", "answers": { "choice": [id] } });
        bench.answer("poster", pick("option-2")).await;
        bench.answer("copy", allow.clone()).await;
        bench.answer("mail", allow.clone()).await;
        bench.finish_send("mail", &WorkSendOutcome::Sent);
        bench.answer("notice", allow).await;
        bench.finish_send("notice", &WorkSendOutcome::Unknown);
        details.insert("sendCheckOpen".to_string(), bench.detail("notice").await);
        bench.answer("notice", pick("sent")).await;
        for (key, name) in [
            ("choiceDone", "poster"),
            ("approvalDone", "copy"),
            ("sendDone", "mail"),
            ("sendCheckDone", "notice"),
        ] {
            details.insert(key.to_string(), bench.detail(name).await);
        }
        details.insert("retriedDone".to_string(), retried_detail(&mut ids).await);

        let mut served = json!({
            "list": list,
            "event": event,
            "details": details,
        });
        for task in served["list"]["tasks"].as_array().expect("tasks") {
            if let Some(id) = task["request"]["id"].as_str() {
                assert!(id.starts_with("wreq-"), "{id}");
                ids.insert(
                    id.to_string(),
                    format!("wreq-{}", task["ref"].as_str().expect("ref")),
                );
            }
        }
        let check = served["details"]["sendCheckOpen"]["request"]["id"]
            .as_str()
            .expect("send check id");
        assert!(!ids.contains_key(check), "{check}");
        ids.insert(check.to_string(), "wreq-notice-check".to_string());
        settle(&mut served, &ids);

        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../design/fixtures/pm-work-tasks/responses.json");
        let fixture: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("fixture")).expect("fixture json");
        assert_eq!(
            served,
            fixture,
            "served:\n{}",
            serde_json::to_string_pretty(&served).expect("pretty")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_phone_outside_the_project_is_refused_before_the_board_is_read() {
        use std::os::unix::fs::PermissionsExt;

        let mut run = planned("run");
        run.completion = WorkCompletion::Checks;
        run.slice.declared_owned_paths_json = json!(["src/a.rs"]).to_string();
        let bench = Bench::new(vec![run, planned("copy")]);
        bench
            .db
            .claim_pm_work_run("slice-run", &[])
            .expect("claim the run");
        bench
            .db
            .recover_pm_swarm_slices_on_restart()
            .expect("lose the start");
        let log = bench.dir.join("af.log");
        let af = bench.dir.join("af");
        std::fs::write(
            &af,
            format!(
                "#!/bin/sh\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> '{log}'\nexit 1\n",
                state_root = bench.dir.join("state-root").display(),
                log = log.display()
            ),
        )
        .expect("fake af");
        std::fs::set_permissions(&af, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(
            bench.dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af.display().to_string() } }).to_string(),
        )
        .expect("tools lock");
        let board_reads = || {
            std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .filter(|line| line.starts_with("status "))
                .count()
        };

        let archive = format!("/api/sessions/{}/archive", bench.pm);
        let body = json!({ "workTasks": "stop" });
        let (status, denied) = bench
            .call("mobile:standard", Method::POST, &archive, Some(&body))
            .await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{status}: {denied}"
        );
        assert!(denied.get("openCount").is_none(), "{denied}");
        assert_eq!(board_reads(), 0);

        let (status, blocked) = bench.call(OWNER, Method::POST, &archive, Some(&body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        assert_eq!(
            blocked["error"]["code"], "work_tasks_not_stopped",
            "{blocked}"
        );
        assert_eq!(board_reads(), 1);

        let (status, archived) = bench.call(OWNER, Method::POST, &archive, None).await;
        assert_eq!(status, StatusCode::OK, "{archived}");
        assert_eq!(board_reads(), 1);
    }

    #[test]
    fn only_stop_is_accepted_and_nothing_means_go_on() {
        assert!(matches!(stop_requested(&json!({})), Ok(false)));
        let asked = |value: Value| stop_requested(&json!({ "workTasks": value }));
        assert!(matches!(asked(json!("stop")), Ok(true)));
        for wrong in [json!("keep"), json!("later"), json!(true), Value::Null] {
            assert!(asked(wrong).is_err());
        }
    }

    #[tokio::test]
    async fn a_pause_sent_after_a_waiting_resume_keeps_the_task_paused() {
        let bench = Arc::new(Bench::new(vec![planned("copy"), planned("post")]));
        let held = bench
            .b3
            .work_tasks()
            .pause_lock("slice-copy")
            .lock_owned()
            .await;
        let mut requests = Vec::new();
        for (earlier, action) in ["pause", "resume", "pause"].into_iter().enumerate() {
            let sender = Arc::clone(&bench);
            let path = format!("/api/sessions/{}/work-tasks/slice-copy/{action}", bench.pm);
            requests.push(tokio::spawn(async move {
                sender.call(OWNER, Method::POST, &path, None).await
            }));
            bench
                .wait_for_pause_lock_queue("slice-copy", earlier + 2)
                .await;
        }
        drop(held);
        for request in requests {
            let (status, reply) = request.await.expect("join request");
            assert_eq!(status, StatusCode::OK, "{reply}");
        }
        let task = bench
            .db
            .get_pm_work_task("slice-copy")
            .expect("get task")
            .expect("task exists");
        assert!(task.is_paused_by_user());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn checks_pause_resume_serializes_rolls_back_and_reconciles_drift() {
        use std::os::unix::fs::PermissionsExt;

        let mut checks = planned("checks");
        checks.completion = WorkCompletion::Checks;
        let bench = Arc::new(Bench::new(vec![checks, planned("copy")]));
        bench
            .db
            .claim_pm_work_run("slice-checks", &[])
            .expect("claim checks run");
        bench
            .db
            .record_pm_swarm_slice_run("slice-checks", "run-checks-1")
            .expect("record run id");

        let desired_file = bench.dir.join("af.desired");
        let ops_log = bench.dir.join("af.ops.log");
        let human_log = bench.dir.join("af.human.log");
        let hold_pause = bench.dir.join("hold.pause");
        let pause_entered = bench.dir.join("pause.entered");
        let pause_release = bench.dir.join("pause.release");
        let hold_resume = bench.dir.join("hold.resume");
        let resume_entered = bench.dir.join("resume.entered");
        let resume_release = bench.dir.join("resume.release");
        std::fs::write(&desired_file, "live").expect("desired");
        for fifo in [&pause_release, &resume_release] {
            let status = std::process::Command::new("mkfifo")
                .arg(fifo)
                .status()
                .expect("mkfifo");
            assert!(status.success(), "mkfifo failed for {}", fifo.display());
        }

        let af = bench.dir.join("af");
        let script = format!(
            "#!/bin/sh\n\
             case \"$1\" in\n\
               state-root)\n\
                 printf '{{\"resolved\":\"{}\",\"source\":\"env\"}}\\n'\n\
                 exit 0\n\
                 ;;\n\
               status)\n\
                 d=$(cat '{}')\n\
                 if [ \"$d\" = \"paused\" ]; then cs=\"PAUSED\"; else cs=\"WORKING\"; fi\n\
                 printf '{{\"schema\":\"af-board/1\",\"projects\":[{{\"id\":\"{}\",\"board\":{{\"runs\":[{{\"run\":\"run-checks-1\",\"origin\":\"card:slice-checks\",\"desired\":\"%s\",\"card_state\":\"%s\"}}],\"cards\":[]}}}}],\"global\":{{}}}}\\n' \"$d\" \"$cs\"\n\
                 exit 0\n\
                 ;;\n\
               pause)\n\
                 if [ -f '{}' ]; then\n\
                   rm -f '{}'\n\
                   printf '1\\n' > '{}'\n\
                   read _ < '{}'\n\
                 fi\n\
                 printf 'paused' > '{}'\n\
                 printf 'pause\\n' >> '{}'\n\
                 printf 'pause:%s\\n' \"${{AF_HUMAN_SURFACE:-0}}\" >> '{}'\n\
                 exit 0\n\
                 ;;\n\
               resume)\n\
                 if [ -f '{}' ]; then\n\
                   rm -f '{}'\n\
                   printf '1\\n' > '{}'\n\
                   read _ < '{}'\n\
                 fi\n\
                 printf 'live' > '{}'\n\
                 printf 'resume\\n' >> '{}'\n\
                 printf 'resume:%s\\n' \"${{AF_HUMAN_SURFACE:-0}}\" >> '{}'\n\
                 exit 0\n\
                 ;;\n\
             esac\n\
             exit 1\n",
            bench.dir.join("state-root").display(),
            desired_file.display(),
            bench.project_id,
            hold_pause.display(),
            hold_pause.display(),
            pause_entered.display(),
            pause_release.display(),
            desired_file.display(),
            ops_log.display(),
            human_log.display(),
            hold_resume.display(),
            hold_resume.display(),
            resume_entered.display(),
            resume_release.display(),
            desired_file.display(),
            ops_log.display(),
            human_log.display(),
        );
        std::fs::write(&af, script).expect("write fake af");
        std::fs::set_permissions(&af, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(
            bench.dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af.display().to_string() } }).to_string(),
        )
        .expect("tools lock");

        let pause_path = format!("/api/sessions/{}/work-tasks/slice-checks/pause", bench.pm);
        let resume_path = format!("/api/sessions/{}/work-tasks/slice-checks/resume", bench.pm);

        std::fs::write(&hold_pause, "1").expect("arm pause gate");
        let b1 = Arc::clone(&bench);
        let p_path = pause_path.clone();
        let pause_task =
            tokio::spawn(async move { b1.call(OWNER, Method::POST, &p_path, None).await });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !pause_entered.exists() {
            assert!(!pause_task.is_finished(), "pause exited before af pause");
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for af pause"
            );
            tokio::task::yield_now().await;
        }

        let b2 = Arc::clone(&bench);
        let r_path = resume_path.clone();
        let resume_task =
            tokio::spawn(async move { b2.call(OWNER, Method::POST, &r_path, None).await });
        bench.wait_for_pause_lock_queue("slice-checks", 2).await;
        assert!(
            !ops_log.exists(),
            "resume must wait on per-task lock before invoking af"
        );

        tokio::fs::write(&pause_release, "go\n")
            .await
            .expect("release pause");
        let (st_pause, pause_body) = pause_task.await.expect("join pause");
        let (st_resume, resume_body) = resume_task.await.expect("join resume");
        assert_eq!(st_pause, StatusCode::OK, "{pause_body}");
        assert_eq!(st_resume, StatusCode::OK, "{resume_body}");
        assert_eq!(
            std::fs::read_to_string(&ops_log).expect("ops log"),
            "pause\nresume\n"
        );
        assert_eq!(
            std::fs::read_to_string(&desired_file).expect("desired"),
            "live"
        );
        let after_race = bench
            .db
            .get_pm_work_task("slice-checks")
            .expect("get task")
            .expect("task exists");
        assert!(!after_race.is_paused_by_user());

        let (st, paused_body) = bench.call(OWNER, Method::POST, &pause_path, None).await;
        assert_eq!(st, StatusCode::OK, "{paused_body}");
        assert_eq!(
            std::fs::read_to_string(&desired_file).expect("desired"),
            "paused"
        );

        std::fs::write(&hold_resume, "1").expect("arm resume gate");
        let b3 = Arc::clone(&bench);
        let r_path2 = resume_path.clone();
        let failing_resume =
            tokio::spawn(async move { b3.call(OWNER, Method::POST, &r_path2, None).await });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !resume_entered.exists() {
            assert!(
                !failing_resume.is_finished(),
                "resume exited before af resume"
            );
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for af resume"
            );
            tokio::task::yield_now().await;
        }

        bench.db.set_estop(true).expect("enable estop");
        tokio::fs::write(&resume_release, "go\n")
            .await
            .expect("release resume");
        let (st, estop_body) = failing_resume.await.expect("join failing resume");
        assert_eq!(st, StatusCode::CONFLICT, "{estop_body}");
        assert_eq!(estop_body["error"]["code"], "estop_active", "{estop_body}");
        assert_eq!(
            std::fs::read_to_string(&desired_file).expect("desired after rollback"),
            "paused"
        );

        bench.db.set_estop(false).expect("disable estop");
        std::fs::write(&desired_file, "live").expect("simulate drift");
        bench
            .b3
            .work_tasks()
            .invalidate_board(&bench.project_id)
            .await;
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let supervisor = crate::orchestration::pm_work::WorkSupervisor {
            db: Arc::clone(&bench.db),
            state: Arc::clone(&bench.b3.session),
            work_tasks: Arc::clone(bench.b3.work_tasks()),
            realtime: Arc::clone(&bench.b4),
            data_dir: bench.dir.clone(),
            shutdown: rx,
            actions: Arc::new(crate::routes_batch3::RouteWorkTaskActions(Arc::clone(
                &bench.b3,
            ))),
        };
        supervisor.advance().await;
        assert_eq!(
            std::fs::read_to_string(&desired_file).expect("desired after reconcile"),
            "paused"
        );
        let human_entries: Vec<String> = std::fs::read_to_string(&human_log)
            .expect("human log")
            .lines()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            human_entries.last().map(String::as_str),
            Some("pause:0"),
            "auto reconcile must not set AF_HUMAN_SURFACE=1: {human_entries:?}"
        );
        assert!(
            human_entries.iter().any(|entry| entry == "pause:1"),
            "explicit pause must set AF_HUMAN_SURFACE=1: {human_entries:?}"
        );
        assert!(
            human_entries.iter().any(|entry| entry == "resume:1"),
            "explicit resume must set AF_HUMAN_SURFACE=1: {human_entries:?}"
        );

        bench
            .db
            .resume_pm_work_task("slice-checks")
            .expect("clear db pause");
        bench
            .b3
            .work_tasks()
            .invalidate_board(&bench.project_id)
            .await;
        let detail = bench.detail("checks").await;
        assert_eq!(detail["task"]["status"], "paused", "{detail}");
        assert_eq!(detail["task"]["reason"], "user", "{detail}");
        assert_eq!(detail["task"]["canResume"], true, "{detail}");
    }

    #[test]
    fn pause_rollback_skips_resume_on_estop_or_archived_project() {
        let mut checks = planned("checks");
        checks.completion = WorkCompletion::Checks;
        let bench = Bench::new(vec![checks, planned("copy")]);
        bench
            .db
            .claim_pm_work_run("slice-checks", &[])
            .expect("claim checks run");
        bench
            .db
            .record_pm_swarm_slice_run("slice-checks", "run-checks-rb")
            .expect("record run id");

        assert!(
            may_rollback_pause_to_live(&bench.db, &bench.project_id, "slice-checks")
                .expect("normal state allows rollback")
        );

        bench.db.set_estop(true).expect("enable estop");
        assert!(
            !may_rollback_pause_to_live(&bench.db, &bench.project_id, "slice-checks")
                .expect("estop blocks rollback resume")
        );
        bench.db.set_estop(false).expect("disable estop");

        bench
            .db
            .archive_project(&bench.project_id)
            .expect("archive project");
        assert!(
            !may_rollback_pause_to_live(&bench.db, &bench.project_id, "slice-checks")
                .expect("archived project blocks rollback resume")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_pauses_board_live_drift_and_returns_409_when_pause_fails() {
        use std::os::unix::fs::PermissionsExt;

        let mut checks = planned("checks");
        checks.completion = WorkCompletion::Checks;
        let bench = Bench::new(vec![checks, planned("copy")]);
        bench
            .db
            .claim_pm_work_run("slice-checks", &[])
            .expect("claim checks run");
        bench
            .db
            .record_pm_swarm_slice_run("slice-checks", "run-checks-drift")
            .expect("record run id");
        bench
            .db
            .pause_pm_work_task("slice-checks")
            .expect("mark checks paused in db");
        bench
            .db
            .pause_pm_work_task("slice-copy")
            .expect("mark copy paused in db");

        let desired_file = bench.dir.join("af.desired");
        let fail_pause = bench.dir.join("fail.pause");
        let ops_log = bench.dir.join("af.ops.log");
        std::fs::write(&desired_file, "live").expect("desired");
        std::fs::write(&fail_pause, "1").expect("arm pause failure");

        let af = bench.dir.join("af");
        let script = format!(
            "#!/bin/sh\n\
             case \"$1\" in\n\
               state-root)\n\
                 printf '{{\"resolved\":\"{}\",\"source\":\"env\"}}\\n'\n\
                 exit 0\n\
                 ;;\n\
               status)\n\
                 d=$(cat '{}')\n\
                 if [ \"$d\" = \"paused\" ]; then cs=\"PAUSED\"; else cs=\"WORKING\"; fi\n\
                 printf '{{\"schema\":\"af-board/1\",\"projects\":[{{\"id\":\"{}\",\"board\":{{\"runs\":[{{\"run\":\"run-checks-drift\",\"origin\":\"card:slice-checks\",\"desired\":\"%s\",\"card_state\":\"%s\"}}],\"cards\":[]}}}}],\"global\":{{}}}}\\n' \"$d\" \"$cs\"\n\
                 exit 0\n\
                 ;;\n\
               pause)\n\
                 printf 'pause\\n' >> '{}'\n\
                 if [ -f '{}' ]; then\n\
                   echo 'board refused pause' >&2\n\
                   exit 1\n\
                 fi\n\
                 printf 'paused' > '{}'\n\
                 exit 0\n\
                 ;;\n\
             esac\n\
             exit 1\n",
            bench.dir.join("state-root").display(),
            desired_file.display(),
            bench.project_id,
            ops_log.display(),
            fail_pause.display(),
            desired_file.display(),
        );
        std::fs::write(&af, script).expect("write fake af");
        std::fs::set_permissions(&af, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(
            bench.dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af.display().to_string() } }).to_string(),
        )
        .expect("tools lock");

        let archive_path = format!("/api/sessions/{}/archive", bench.pm);
        let stop_body = json!({ "workTasks": "stop" });

        let (st, resp) = bench
            .call(OWNER, Method::POST, &archive_path, Some(&stop_body))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{resp}");
        assert_eq!(resp["error"]["code"], "work_tasks_not_stopped", "{resp}");
        assert_eq!(resp["openCount"], 1, "{resp}");
        assert_eq!(
            std::fs::read_to_string(&ops_log).expect("ops log"),
            "pause\n"
        );
        assert!(
            bench
                .db
                .get_session(&bench.pm)
                .expect("get session")
                .archived_at
                .is_none()
        );

        std::fs::remove_file(&fail_pause).expect("disarm pause failure");
        let (st_ok, resp_ok) = bench
            .call(OWNER, Method::POST, &archive_path, Some(&stop_body))
            .await;
        assert_eq!(st_ok, StatusCode::OK, "{resp_ok}");
        assert_eq!(
            std::fs::read_to_string(&desired_file).expect("desired after stop"),
            "paused"
        );
        assert_eq!(
            std::fs::read_to_string(&ops_log).expect("ops log"),
            "pause\npause\n"
        );
        assert!(
            bench
                .db
                .get_session(&bench.pm)
                .expect("get session")
                .archived_at
                .is_some()
        );
    }

    #[tokio::test]
    async fn resume_refuses_missing_submission_before_and_after_session_start() {
        let mut unstarted = planned("unstarted");
        unstarted.slice.pinned_provider = "grok".to_string();
        let mut completed = planned("completed");
        completed.slice.pinned_provider = "grok".to_string();
        let bench = Bench::new(vec![unstarted, completed]);

        let unstarted_detail = bench
            .read(&format!(
                "/api/sessions/{}/work-tasks/slice-unstarted",
                bench.pm
            ))
            .await;
        assert_eq!(unstarted_detail["task"]["status"], "needs_review");
        assert_eq!(
            unstarted_detail["task"]["reason"],
            "provider_mcp_unsupported"
        );
        assert_eq!(unstarted_detail["task"]["canPause"], false);
        assert_eq!(unstarted_detail["task"]["canResume"], false);
        assert!(unstarted_detail["task"]["sessionId"].is_null());

        let (st, body) = bench
            .call(
                OWNER,
                Method::POST,
                &format!(
                    "/api/sessions/{}/work-tasks/slice-unstarted/resume",
                    bench.pm
                ),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "provider_mcp_unsupported");

        let session_id = bench.start("completed");
        bench
            .db
            .append_session_turn_message(
                &session_id,
                "messages",
                &json!({ "input": { "text": "시작" }, "clientMessageId": "grok-done" }),
                TurnOrigin::Host,
            )
            .expect("turn");
        bench
            .db
            .finish_pm_work_message("slice-completed", "work-start-slice-completed")
            .expect("finish message");
        bench
            .db
            .with_conn(|conn| {
                let changed = conn.execute(
                    "UPDATE turns SET status = 'completed', completed_at = ?2 \
                     WHERE session_id = ?1 AND status = 'running'",
                    af_desk_db::rusqlite::params![session_id, FIXED_TIME],
                )?;
                assert_eq!(changed, 1);
                Ok(())
            })
            .expect("complete turn");

        let completed_detail = bench
            .read(&format!(
                "/api/sessions/{}/work-tasks/slice-completed",
                bench.pm
            ))
            .await;
        assert_eq!(completed_detail["task"]["status"], "needs_review");
        assert_eq!(
            completed_detail["task"]["reason"],
            "provider_mcp_unsupported"
        );
        assert_eq!(completed_detail["task"]["canPause"], false);
        assert_eq!(completed_detail["task"]["canResume"], false);

        let (st, body) = bench
            .call(
                OWNER,
                Method::POST,
                &format!(
                    "/api/sessions/{}/work-tasks/slice-completed/resume",
                    bench.pm
                ),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "provider_mcp_unsupported");
    }
}
