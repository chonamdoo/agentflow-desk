use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3Context;
use crate::session_runner::cancel_active_turn;

pub(super) async fn end_archived_role_sessions(ctx: &Batch3Context<'_>, archived_ids: &[String]) {
    for session_id in archived_ids {
        let _lease = ctx.state.session_lock(session_id).lock_owned().await;
        cancel_active_turn(ctx.state, session_id);
        ctx.state.clear_queued_turn_wakes(session_id);
        let sid = session_id.clone();
        let ended = run_db(ctx.db, move |db| {
            crate::policy_shadow::clear_queued_turn_provenance_db(db, &sid);
            db.end_archived_session_turns(&sid)
        })
        .await;
        if let Err(err) = ended {
            eprintln!(
                "start-fresh could not end the turns of archived session {session_id}: {err}"
            );
        }
    }
}
