use std::path::Path;

use af_desk_db::DbError;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Response, StatusCode};
use serde_json::json;

use crate::agent_instructions::session_skill_receipts_path;
use crate::chat_attachments::session_attachments_dir_if_exists;
use crate::event_hub::sync_db_events_and_notify;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

pub(crate) fn remove_deleted_session_files(data_dir: &Path, session_id: &str) {
    if let Some(dir) = session_attachments_dir_if_exists(data_dir, session_id) {
        let _ = std::fs::remove_dir_all(dir);
    }
    let _ = std::fs::remove_file(session_skill_receipts_path(data_dir, session_id));
}

pub(super) async fn handle_delete_session(
    ctx: &Batch3Context<'_>,
    session_id: String,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let lock = ctx.state.session_lock(&session_id);
    let _guard = lock.lock().await;
    let has_live_turn = ctx
        .state
        .active_turns
        .lock()
        .ok()
        .is_some_and(|turns| turns.contains_key(&session_id));
    if has_live_turn {
        return db_error_response(
            DbError::Conflict {
                code: "session_busy",
                message: "Stop the running turn first".to_string(),
            },
            &b1,
        );
    }
    if ctx.realtime.pty_sessions.has_live_terminal(&session_id) {
        return db_error_response(
            DbError::Conflict {
                code: "session_has_open_terminal",
                message: "Close the terminal of this conversation first".to_string(),
            },
            &b1,
        );
    }
    if let Some(reply) = super::work_tasks::refuse_delete_with_open_work(&session_id, ctx).await {
        return reply;
    }
    let id = session_id.clone();
    match run_db(ctx.db, move |db| db.delete_session(&id)).await {
        Ok(deleted) => {
            ctx.state.clear_queued_turn_wakes(&session_id);
            remove_deleted_session_files(ctx.data_dir, &session_id);
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(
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
            )
        }
        Err(err) => db_error_response(err, &b1),
    }
}
