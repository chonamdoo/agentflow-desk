use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::DbError;
use af_desk_db::session_schedules::DeleteSchedules;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Response, StatusCode};
use serde_json::json;

use crate::agent_instructions::session_skill_receipts_path;
use crate::batch1_context::db_error_response;
use crate::chat_attachments::session_attachments_dir_if_exists;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::orchestration::pm_work_view::{DeleteHold, WorkSnapshot};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::session_schedule_routes::{DeleteSessionBody, delete_refusal};
use crate::routes_wave0::json_response_opts;

pub fn remove_deleted_session_files(data_dir: &Path, session_id: &str) {
    if let Some(dir) = session_attachments_dir_if_exists(data_dir, session_id) {
        let _ = std::fs::remove_dir_all(dir);
    }
    let _ = std::fs::remove_file(session_skill_receipts_path(data_dir, session_id));
    crate::agy_account::remove_private_chat_gemini_dir(data_dir, session_id);
}

pub(super) async fn handle_delete_session(
    ctx: &Batch3Context<'_>,
    session_id: String,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match DeleteSessionBody::read(ctx.body) {
        Ok(body) => body,
        Err(err) => return db_error_response(err, &b1),
    };
    let session_lease = ctx.state.session_lock(&session_id).lock_owned().await;
    let has_live_turn = ctx
        .state
        .session
        .active_turns
        .lock()
        .ok()
        .is_some_and(|turns| turns.contains_key(&session_id));
    if has_live_turn {
        return db_error_response(
            DbError::Conflict {
                code: "session_busy",
                message: "답하는 중이에요. 멈춘 뒤 지울 수 있어요".to_string(),
            },
            &b1,
        );
    }
    if ctx.realtime.pty_sessions.has_live_terminal(&session_id) {
        return db_error_response(
            DbError::Conflict {
                code: "session_has_open_terminal",
                message: "이 대화의 터미널이 열려 있어요. 닫은 뒤 지울 수 있어요".to_string(),
            },
            &b1,
        );
    }
    let runs = match super::work_tasks::run_facts_for_delete(&session_id, ctx).await {
        Ok(runs) => runs,
        Err(err) => return db_error_response(err, &b1),
    };
    let db_task = Arc::clone(ctx.db);
    let state_task = Arc::clone(ctx.state);
    let realtime_task = Arc::clone(ctx.realtime);
    let data_dir_task = ctx.data_dir.to_path_buf();
    let sid_task = session_id.clone();
    let work = tokio::spawn(async move {
        let _guard = session_lease;
        let id = sid_task.clone();
        let deleted = run_db(&db_task, move |db| {
            let schedules = match body.expected_schedules_revision.as_deref() {
                Some(expected_revision) if body.cascade_schedules => {
                    DeleteSchedules::Cascade { expected_revision }
                }
                _ => DeleteSchedules::RefuseActive,
            };
            db.delete_session_with_schedules(&id, schedules, move |work| {
                let hold = WorkSnapshot::for_delete(work.tasks, runs, work.estop, work.estop_epoch)
                    .delete_hold(work.own_task.as_deref())?;
                Some(match hold {
                    DeleteHold::Answer => (
                        "session_has_open_work",
                        "끝나지 않은 작업이 있어 지울 수 없어요. 결과를 승인해 끝내면 지울 수 있어요. 지금은 보관할 수 있어요.",
                    ),
                    DeleteHold::Run => (
                        "session_has_running_work",
                        "실행 중인 작업이 있어 지울 수 없어요. 작업을 멈추거나 끝낸 뒤 지울 수 있어요.",
                    ),
                })
            })
        })
        .await?;
        state_task.clear_queued_turn_wakes(&sid_task);
        super::live_surface::cleanup_session_detached(
            &state_task,
            &sid_task,
            "session_deleted",
            "Session deleted; live surface closed.",
        )
        .await;
        remove_deleted_session_files(&data_dir_task, &sid_task);
        let vault_for_del = state_task.vault();
        crate::secret_requests::cleanup_collected_secret_request_artifacts(
            vault_for_del.as_deref(),
            &deleted.secret_request_file_paths,
            &deleted.secret_request_vault_keys,
        );
        let mut repo_candidates = Vec::new();
        if let Some(ref wt) = deleted.worktree_path {
            repo_candidates.push(PathBuf::from(wt));
        }
        if !deleted.cwd.trim().is_empty() {
            repo_candidates.push(PathBuf::from(&deleted.cwd));
        }
        if let Some(ref proj) = deleted.project_path
            && !proj.trim().is_empty()
        {
            repo_candidates.push(PathBuf::from(proj));
        }
        let report = crate::git_checkpoint::cleanup_session_checkpoint_refs(
            &repo_candidates,
            &deleted.id,
            &deleted.checkpoint_refs,
            deleted.has_shared_ref_component,
        )
        .await;
        if report.failed_refs > 0 {
            eprintln!(
                "session delete: failed to clean {} checkpoint ref(s) for {}",
                report.failed_refs, deleted.id
            );
        }
        sync_db_events_and_notify(&db_task, &realtime_task).await;
        Ok::<_, DbError>(deleted)
    });
    let deleted = match work.await {
        Ok(res) => res,
        Err(err) => Err(DbError::Io(std::io::Error::other(err.to_string()))),
    };
    match deleted {
        Ok(deleted) => json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "sessionId": deleted.id,
                "purgeQueued": true,
                "worktree": {
                    "removed": false,
                    "reason": deleted.worktree_path.as_ref().map(|_| "kept_on_delete"),
                    "path": deleted.worktree_path
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => delete_refusal(ctx, &session_id, err),
    }
}
