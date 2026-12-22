use std::path::PathBuf;

use af_desk_db::{DbError, PmWorkTask, SliceState};
use af_protocol::host_mode::HostMode;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::Batch3Context;
use super::sessions_inbox_orch::interrupt_work_session;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, build_af_op_argv, invoke_af_with_options, resolve_af_project_cwd,
};
use crate::features::read_api::registry::Registry;
use crate::orchestration::pm_work::READ_BOARD_MAX_AGE;
use crate::orchestration::pm_work_view::WorkSnapshot;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_wave0::json_response_opts;

type Reply = Response<Full<Bytes>>;

pub(crate) fn may_answer(actor: &str) -> bool {
    crate::oncall_repro::is_owner_approval_actor(actor)
        || actor == crate::routes_batch2::SCOPE_MOBILE_STANDARD
}

fn owner_required(ctx: &Batch3Context<'_>) -> Reply {
    ctx.err(
        StatusCode::FORBIDDEN,
        "owner_required",
        "Only the owner can do this",
    )
}

async fn check_scope(ctx: &Batch3Context<'_>, session_id: &str) -> Result<(), Reply> {
    let scope = crate::approved_recall::recall_scope_for_request(ctx)
        .map_err(|err| err.into_response(ctx.csp_host, ctx.skip_csp))?;
    let id = session_id.to_string();
    let allowed = run_db(ctx.db, move |db| {
        let session = db.get_session(&id)?;
        Ok(scope.allows(session.project_id.as_deref(), &Registry::aliases(db)?))
    })
    .await
    .map_err(|err| db_error_response(err, &ctx.as_batch1()))?;
    if allowed {
        Ok(())
    } else {
        Err(ctx.err(
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "This session is not permitted to access this project.",
        ))
    }
}

pub(crate) async fn load_snapshot(
    ctx: &Batch3Context<'_>,
    session_id: &str,
) -> Result<Option<WorkSnapshot>, DbError> {
    ctx.state
        .work_tasks()
        .load(
            ctx.db,
            ctx.data_dir,
            session_id,
            ctx.host_state.current_mode() != HostMode::Normal,
            READ_BOARD_MAX_AGE,
        )
        .await
}

fn not_found(ctx: &Batch3Context<'_>, code: &'static str, message: &str) -> Reply {
    ctx.err(StatusCode::NOT_FOUND, code, message)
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
    if let Err(reply) = check_scope(ctx, session_id).await {
        return Some(reply);
    }
    let snapshot = match load_snapshot(ctx, session_id).await {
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
    let Some(pause) = action else {
        return Some(task_detail(ctx, &snapshot, task));
    };
    if !may_answer(ctx.actor) {
        return Some(owner_required(ctx));
    }
    if let Err(err) = change_pause(ctx, task, pause).await {
        return Some(db_error_response(err, &ctx.as_batch1()));
    }
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    ctx.state.work_tasks().nudge();
    Some(match load_snapshot(ctx, session_id).await {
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

fn task_detail(ctx: &Batch3Context<'_>, snapshot: &WorkSnapshot, task: &PmWorkTask) -> Reply {
    let view = snapshot.one_task_json(&task.slice.slice_id, chrono::Utc::now());
    let mut request = view
        .as_ref()
        .map(|view| view["request"].clone())
        .unwrap_or(Value::Null);
    if let Some(open) = task.open_request() {
        request["content"] = open.content.clone();
    }
    json_response_opts(
        StatusCode::OK,
        &json!({ "task": view, "request": request, "result": task.result }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub(crate) async fn change_pause(
    ctx: &Batch3Context<'_>,
    task: &PmWorkTask,
    pause: bool,
) -> Result<(), DbError> {
    if !pause && run_db(ctx.db, |db| db.is_estop_active()).await? {
        return Err(DbError::Conflict {
            code: "estop_active",
            message: "Desk emergency stop is active".to_string(),
        });
    }
    if !task.runs_in_session() && task.slice.state != SliceState::Approved {
        change_run_pause(ctx, task, pause).await?;
    }
    let task_id = task.slice.slice_id.clone();
    let changed = run_db(ctx.db, move |db| {
        if pause {
            db.pause_pm_work_task(&task_id)
        } else {
            db.resume_pm_work_task(&task_id)
        }
    })
    .await?;
    if pause
        && changed.has_active_turn()
        && let Some(session_id) = changed.session_id.as_deref()
    {
        interrupt_work_session(ctx.db, ctx.state, ctx.realtime, ctx.data_dir, session_id)
            .await
            .map_err(|(_, message)| DbError::Conflict {
                code: "work_task_still_running",
                message,
            })?;
    }
    Ok(())
}

async fn change_run_pause(
    ctx: &Batch3Context<'_>,
    task: &PmWorkTask,
    pause: bool,
) -> Result<(), DbError> {
    let refused = |message: String| DbError::Conflict {
        code: "run_pause_failed",
        message,
    };
    let Some(run_id) = task.slice.af_run_id.as_deref() else {
        return Err(refused("The run of this task is not known".to_string()));
    };
    let project_id = task.slice.project_id.clone();
    let lookup = project_id.clone();
    let root = run_db(ctx.db, move |db| {
        Ok(PathBuf::from(db.get_project(&lookup)?.path))
    })
    .await?;
    let cwd = resolve_af_project_cwd(ctx.data_dir, &project_id).unwrap_or(root);
    let op = if pause { "pause" } else { "resume" };
    let Ok(Some((argv, _))) = build_af_op_argv(op, &json!({ "run": run_id })) else {
        return Err(refused(format!("af {op} is not supported")));
    };
    let out = invoke_af_with_options(AfInvokeOptions {
        home_dir: ctx.data_dir,
        cwd: &cwd,
        argv: &argv,
        kind: AfCallKind::Write,
        human: true,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    .map_err(|err| refused(err.message))?;
    if out.timed_out || out.code != Some(0) {
        return Err(refused(af_redact::redact_sensitive_text(out.stderr.trim())));
    }
    Ok(())
}

pub(crate) enum ArchiveChoice {
    Ask,
    Keep,
    Stop,
}

pub(crate) fn archive_choice(body: &Value) -> Result<ArchiveChoice, DbError> {
    match body.get("workTasks").map(Value::as_str) {
        None => Ok(ArchiveChoice::Ask),
        Some(Some("keep")) => Ok(ArchiveChoice::Keep),
        Some(Some("stop")) => Ok(ArchiveChoice::Stop),
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_work_tasks",
            message: "workTasks must be keep or stop".to_string(),
        }),
    }
}

pub(crate) async fn settle_before_archive(
    session_id: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Reply> {
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(ctx.data_dir)) {
        return None;
    }
    let db_reply = |err| Some(db_error_response(err, &ctx.as_batch1()));
    let body = match ctx.parse_json_or_empty() {
        Ok(body) => body,
        Err(reply) => return Some(*reply),
    };
    let choice = match archive_choice(&body) {
        Ok(choice) => choice,
        Err(err) => return db_reply(err),
    };
    let snapshot = match load_snapshot(ctx, session_id).await {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) => return None,
        Err(err) => return db_reply(err),
    };
    let open: Vec<&PmWorkTask> = snapshot
        .tasks
        .iter()
        .filter(|task| snapshot.is_unfinished(task))
        .collect();
    if open.is_empty() {
        return None;
    }
    match choice {
        ArchiveChoice::Keep => None,
        ArchiveChoice::Ask => {
            let now = chrono::Utc::now();
            let tasks: Vec<Value> = open
                .iter()
                .filter_map(|task| snapshot.one_task_json(&task.slice.slice_id, now))
                .collect();
            Some(json_response_opts(
                StatusCode::CONFLICT,
                &json!({
                    "error": {
                        "code": "work_tasks_active",
                        "message": "Some work tasks of this conversation are not finished",
                    },
                    "tasks": tasks,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        ArchiveChoice::Stop => {
            for task in open {
                if task.is_paused_by_user() {
                    continue;
                }
                if let Err(err) = change_pause(ctx, task, true).await {
                    return db_reply(err);
                }
            }
            ctx.state.work_tasks().nudge();
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use af_desk_db::{
        DeskDb, NewPmSwarmSlice, NewPmWorkTask, NewWorkRequest, PmWorkPlanInput, SliceMode,
        SliceProvenance, WorkCompletion, WorkRequestType,
    };
    use http_body_util::BodyExt;

    use super::*;
    use crate::auth::IngressMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch2::Batch2State;
    use crate::routes_batch3::Batch3State;
    use crate::routes_wave0::HostRuntimeState;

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

    #[tokio::test]
    async fn only_people_answer_pause_and_resume_work_tasks() {
        let dir = std::env::temp_dir().join(format!("af-work-actors-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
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
        let tasks = ["one", "two"].map(|name| {
            let mut task = planned(name);
            task.slice.project_id = project.id.clone();
            task
        });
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
        let started = db
            .start_pm_work_session("slice-one", &[], "시작")
            .expect("start");
        let session_id = started.session_id.expect("session");
        let request = db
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

        let model_discovery = ModelDiscoveryCache::new(None);
        let (b2, b3) = (
            Arc::new(Batch2State::default()),
            Arc::new(Batch3State::default()),
        );
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let answer = serde_json::to_vec(&json!({
            "requestId": request.id,
            "response": { "kind": "answer", "answers": { "answer": ["네"] } },
        }))
        .expect("body");
        let respond = format!("/sessions/{session_id}/respond");
        let pause = format!("/sessions/{}/work-tasks/slice-two/pause", pm.id);
        for (actor, allowed) in [
            ("bot:publisher", false),
            ("proxy", false),
            ("anonymous", false),
            ("qa:node", false),
            ("mobile:readonly", false),
            ("desktop_owner:local-human", true),
        ] {
            for (path, body) in [(&respond, answer.as_slice()), (&pause, &[])] {
                let ctx = Batch3Context {
                    model_discovery: &model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &dir,
                    host_state: &host_state,
                    ingress_mode: &ingress,
                    actor,
                    install_token: "install",
                    version: "0.0.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body,
                };
                let reply = crate::routes_batch3::try_handle_batch3(
                    &Method::POST,
                    &format!("/api{path}"),
                    &ctx,
                )
                .await
                .expect("handled");
                let status = reply.status();
                let raw = reply.into_body().collect().await.expect("body").to_bytes();
                assert_eq!(
                    status == StatusCode::OK,
                    allowed,
                    "{actor} {path}: {status} {}",
                    String::from_utf8_lossy(&raw)
                );
                if !allowed {
                    assert!(
                        matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
                        "{actor} {path}: {status}"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_choice_accepts_only_the_two_answers() {
        assert!(matches!(archive_choice(&json!({})), Ok(ArchiveChoice::Ask)));
        let choice = |value: Value| archive_choice(&json!({ "workTasks": value }));
        assert!(matches!(choice(json!("keep")), Ok(ArchiveChoice::Keep)));
        assert!(matches!(choice(json!("stop")), Ok(ArchiveChoice::Stop)));
        for wrong in [json!("later"), json!(true), Value::Null] {
            assert!(choice(wrong).is_err());
        }
    }
}
