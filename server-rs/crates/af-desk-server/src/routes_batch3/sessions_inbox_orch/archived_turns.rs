use std::sync::Arc;

use af_desk_db::{DbError, DeskDb, SessionRecord};
use tokio::sync::OwnedMutexGuard;

use crate::event_hub::sync_db_events_and_notify;
use crate::routes_batch1::run_db;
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
    F: FnOnce(&DeskDb) -> Result<RoleSessionStarted, DbError> + Send + 'static,
{
    let (db, state, realtime) = (
        Arc::clone(ctx.db),
        Arc::clone(ctx.state),
        Arc::clone(ctx.realtime),
    );
    let work = tokio::spawn(async move {
        let leases = lock_open_role_sessions(&db, &state, role, project_id).await?;
        let started = run_db(&db, move |db| {
            let started = start(db)?;
            for session_id in &started.2 {
                crate::policy_shadow::clear_queued_turn_provenance_db(db, session_id);
            }
            Ok(started)
        })
        .await?;
        for session_id in &started.2 {
            cancel_active_turn(&state, session_id);
            state.clear_queued_turn_wakes(session_id);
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
) -> Result<Vec<OwnedMutexGuard<()>>, DbError> {
    loop {
        let open = open_role_sessions(db, role, project_id.clone()).await?;
        let mut leases = Vec::with_capacity(open.len());
        for session_id in &open {
            leases.push(state.session_lock(session_id).lock_owned().await);
        }
        if open_role_sessions(db, role, project_id.clone()).await? == open {
            return Ok(leases);
        }
    }
}

async fn open_role_sessions(
    db: &Arc<DeskDb>,
    role: &'static str,
    project_id: Option<String>,
) -> Result<Vec<String>, DbError> {
    let mut open = run_db(db, move |db| {
        db.open_role_session_ids(role, project_id.as_deref())
    })
    .await?;
    open.sort();
    Ok(open)
}
