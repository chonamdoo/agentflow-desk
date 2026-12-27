use std::sync::Arc;

use af_desk_db::archived_turns::ROLE_SESSIONS_CHANGED_CODE;
use af_desk_db::{DbError, DeskDb, SessionRecord};
use tokio::sync::OwnedMutexGuard;

use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::routes_batch3::{Batch3Context, Batch3State};
use crate::session_runner::cancel_active_turn;

pub(super) type RoleSessionStarted = (SessionRecord, i64, Vec<String>);

pub(super) async fn start_fresh_role_session<F>(
    ctx: &Batch3Context<'_>,
    role: &'static str,
    project_id: Option<String>,
    start: F,
) -> Result<RoleSessionStarted, DbError>
where
    F: Fn(&DeskDb, Option<&[String]>) -> Result<RoleSessionStarted, DbError>
        + Send
        + Sync
        + 'static,
{
    let (db, state, realtime) = (
        Arc::clone(ctx.db),
        Arc::clone(ctx.state),
        Arc::clone(ctx.realtime),
    );
    let start = Arc::new(start);
    let work = tokio::spawn(async move {
        let (started, leases) = loop {
            let (held, leases) =
                lock_open_role_sessions(&db, &state, role, project_id.clone()).await?;
            let start = Arc::clone(&start);
            let started = run_db(&db, move |db| {
                let mut non_held_by_session = Vec::new();
                for session_id in &held {
                    non_held_by_session.push((
                        session_id.clone(),
                        db.list_non_held_queued_turn_ids(session_id)?,
                    ));
                }
                let started = start(db, Some(&held))?;
                for session_id in &started.2 {
                    crate::policy_shadow::clear_queued_turn_provenance_db(db, session_id);
                }
                Ok((started, non_held_by_session))
            })
            .await;
            match started {
                Err(DbError::Conflict { code, .. }) if code == ROLE_SESSIONS_CHANGED_CODE => {}
                started => break (started?, leases),
            }
        };
        let (started, non_held_by_session) = started;
        for session_id in &started.2 {
            cancel_active_turn(&state.session, session_id);
            let _ = state
                .session
                .secret_requests
                .cancel_pending_for_session(&db, &realtime, session_id, "session_archived")
                .await;
            let vault_sr = state.vault();
            let sid_sr = session_id.clone();
            let _ = run_db(&db, move |d| {
                let _ = crate::secret_requests::cleanup_session_secret_requests(
                    d,
                    vault_sr.as_deref(),
                    &sid_sr,
                );
                Ok(())
            })
            .await;
            crate::routes_batch3::live_surface::cleanup_session_detached(
                &state,
                session_id,
                "session_archived",
                "Session archived; live surface closed.",
            )
            .await;
            if let Some((_, non_held_ids)) = non_held_by_session
                .iter()
                .find(|(sid, _)| sid == session_id)
            {
                crate::held_queue::remove_queued_turn_wakes(
                    &state.session,
                    session_id,
                    non_held_ids,
                );
            }
        }
        drop(leases);
        sync_db_events_and_notify(&db, &realtime).await;
        Ok::<RoleSessionStarted, DbError>(started)
    });
    work.await
        .map_err(|err| DbError::Io(std::io::Error::other(err.to_string())))?
}

async fn lock_open_role_sessions(
    db: &Arc<DeskDb>,
    state: &Batch3State,
    role: &'static str,
    project_id: Option<String>,
) -> Result<(Vec<String>, Vec<OwnedMutexGuard<()>>), DbError> {
    let mut open = run_db(db, move |db| {
        db.open_role_session_ids(role, project_id.as_deref())
    })
    .await?;
    open.sort();
    let mut leases = Vec::with_capacity(open.len());
    for session_id in &open {
        leases.push(state.session_lock(session_id).lock_owned().await);
    }
    Ok((open, leases))
}
