use std::path::Path;
use std::sync::Arc;

use af_desk_db::DeskDb;
use af_desk_db::derived_sessions::CheckpointRecord;
use af_desk_db::models::SessionRecord;
use af_desk_db::write::now_iso;

use crate::event_hub::sync_db_events_and_notify;
pub use crate::git_checkpoint::{
    checkpoint_ref, git_top_level, is_valid_oid, ref_exists, run_isolated_git_env, snapshot_tree,
    update_checkpoint_ref_cas,
};
pub use crate::isolated_git::{git_resolve_commit, run_isolated_git};
use crate::session_runner::is_everyday_session_record;

const MAX_CHECKPOINT_CAS_ATTEMPTS: usize = 8;

pub fn is_af_run_session(session: &SessionRecord) -> bool {
    session.is_af_bound()
}

pub(crate) async fn capture_git_checkpoint_for_turn(
    db: &Arc<DeskDb>,
    realtime: &Arc<crate::event_hub::Batch4State>,
    session: &SessionRecord,
    workdir: &Path,
    turn_id: Option<&str>,
) -> Option<CheckpointRecord> {
    if is_everyday_session_record(session)
        || is_af_run_session(session)
        || !session.role.eq_ignore_ascii_case("agent")
    {
        return None;
    }
    let top = git_top_level(workdir).await.ok()?;
    let sid = session.id.clone();
    let db_idx = Arc::clone(db);
    let mut index = tokio::task::spawn_blocking(move || db_idx.next_checkpoint_index(&sid))
        .await
        .ok()?
        .ok()?;
    let tree = snapshot_tree(&top, &session.id).await.ok()?;
    let envs = [
        ("GIT_AUTHOR_NAME", "AgentFlow"),
        ("GIT_AUTHOR_EMAIL", "codeden@localhost"),
        ("GIT_COMMITTER_NAME", "AgentFlow"),
        ("GIT_COMMITTER_EMAIL", "codeden@localhost"),
    ];
    let mut chosen = None;
    for _ in 0..MAX_CHECKPOINT_CAS_ATTEMPTS {
        let parent = if index > 0 {
            git_resolve_commit(&top, &checkpoint_ref(&session.id, index - 1)).await
        } else {
            None
        }
        .or(git_resolve_commit(&top, "HEAD").await);

        let mut msg = format!("AgentFlow checkpoint {index}\n\nSession: {}\n", session.id);
        if let Some(tid) = turn_id {
            msg.push_str(&format!("Turn: {tid}\n"));
        }
        let mut args = vec!["commit-tree", tree.as_str()];
        if let Some(ref p) = parent {
            args.extend(["-p", p.as_str()]);
        }
        args.extend(["-F", "-"]);
        let commit_out = run_isolated_git_env(&top, &args, &envs, Some(msg.as_bytes()))
            .await
            .ok()?;
        if !commit_out.status.success() {
            return None;
        }
        let commit_sha = String::from_utf8_lossy(&commit_out.stdout)
            .trim()
            .to_string();
        if !is_valid_oid(&commit_sha) {
            return None;
        }
        let ref_name = checkpoint_ref(&session.id, index);
        if update_checkpoint_ref_cas(
            &top,
            &session.id,
            &ref_name,
            &commit_sha,
            None,
            "codeden checkpoint",
        )
        .await
        .is_ok()
        {
            chosen = Some((index, ref_name, commit_sha));
            break;
        }
        if !ref_exists(&top, &ref_name).await {
            return None;
        }
        let sid_next = session.id.clone();
        let db_next = Arc::clone(db);
        let next_db_index =
            tokio::task::spawn_blocking(move || db_next.next_checkpoint_index(&sid_next))
                .await
                .ok()?
                .ok()?;
        index = next_db_index.max(index.saturating_add(1));
    }
    let (index, ref_name, commit_sha) = chosen?;
    let created_at = now_iso();
    let sid_i = session.id.clone();
    let ref_i = ref_name.clone();
    let sha_i = commit_sha.clone();
    let tid_i = turn_id.map(ToString::to_string);
    let db_i = Arc::clone(db);
    let rec = tokio::task::spawn_blocking(move || {
        db_i.insert_session_checkpoint(&sid_i, index, &ref_i, &sha_i, tid_i.as_deref(), &created_at)
    })
    .await
    .ok()?
    .ok()?
    .0;
    sync_db_events_and_notify(db, realtime).await;
    Some(rec)
}

pub(crate) async fn ensure_baseline_git_checkpoint(
    db: &Arc<DeskDb>,
    realtime: &Arc<crate::event_hub::Batch4State>,
    session: &SessionRecord,
    workdir: &Path,
) {
    if is_everyday_session_record(session)
        || is_af_run_session(session)
        || !session.role.eq_ignore_ascii_case("agent")
    {
        return;
    }
    let sid = session.id.clone();
    let db_c = Arc::clone(db);
    let has_any = tokio::task::spawn_blocking(move || {
        db_c.list_session_checkpoints(&sid)
            .map(|list| !list.is_empty())
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(true);
    if !has_any {
        let _ = capture_git_checkpoint_for_turn(db, realtime, session, workdir, None).await;
    }
}
