use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::DeskDb;
use af_desk_db::derived_sessions::CheckpointRecord;
use af_desk_db::models::SessionRecord;
use af_desk_db::write::now_iso;

use crate::event_hub::sync_db_events_and_notify;
pub use crate::git_checkpoint::{
    checkpoint_ref, git_top_level, is_valid_oid, max_session_checkpoint_ref_index, ref_exists,
    run_isolated_git_env, snapshot_tree, update_checkpoint_ref_cas,
};
pub use crate::isolated_git::{git_resolve_commit, run_isolated_git};
use crate::session_runner::is_everyday_session_record;

const MAX_CHECKPOINT_CAS_ATTEMPTS: usize = 8;

pub fn is_af_run_session(session: &SessionRecord) -> bool {
    session.is_af_bound()
}

pub(crate) struct PreparedGitCheckpoint {
    top: PathBuf,
    session_id: String,
    turn_id: Option<String>,
    tree: String,
}

pub(crate) async fn prepare_git_checkpoint_tree(
    session: &SessionRecord,
    workdir: &Path,
    turn_id: Option<&str>,
) -> Option<PreparedGitCheckpoint> {
    if is_everyday_session_record(session)
        || is_af_run_session(session)
        || !session.role.eq_ignore_ascii_case("agent")
    {
        return None;
    }
    let top = git_top_level(workdir).await.ok()?;
    let tree = snapshot_tree(&top, &session.id).await.ok()?;
    Some(PreparedGitCheckpoint {
        top,
        session_id: session.id.clone(),
        turn_id: turn_id.map(ToString::to_string),
        tree,
    })
}

pub(crate) async fn commit_prepared_git_checkpoint(
    db: &Arc<DeskDb>,
    realtime: &Arc<crate::event_hub::Batch4State>,
    prepared: PreparedGitCheckpoint,
) -> Option<CheckpointRecord> {
    let PreparedGitCheckpoint {
        top,
        session_id,
        turn_id,
        tree,
    } = prepared;
    let sid = session_id.clone();
    let db_idx = Arc::clone(db);
    let mut index = tokio::task::spawn_blocking(move || db_idx.next_checkpoint_index(&sid))
        .await
        .ok()?
        .ok()?;
    let envs = [
        ("GIT_AUTHOR_NAME", "Nara"),
        ("GIT_AUTHOR_EMAIL", "codeden@localhost"),
        ("GIT_COMMITTER_NAME", "Nara"),
        ("GIT_COMMITTER_EMAIL", "codeden@localhost"),
    ];
    let mut chosen = None;
    for _ in 0..MAX_CHECKPOINT_CAS_ATTEMPTS {
        let parent = if index > 0 {
            git_resolve_commit(&top, &checkpoint_ref(&session_id, index - 1)).await
        } else {
            None
        }
        .or(git_resolve_commit(&top, "HEAD").await);

        let mut msg = format!("Nara checkpoint {index}\n\nSession: {session_id}\n");
        if let Some(ref tid) = turn_id {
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
        let ref_name = checkpoint_ref(&session_id, index);
        if update_checkpoint_ref_cas(
            &top,
            &session_id,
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
        let sid_next = session_id.clone();
        let db_next = Arc::clone(db);
        let next_db_index =
            tokio::task::spawn_blocking(move || db_next.next_checkpoint_index(&sid_next))
                .await
                .ok()?
                .ok()?;
        let next_ref_index = max_session_checkpoint_ref_index(&top, &session_id)
            .await
            .map(|m| m.saturating_add(1))
            .unwrap_or(0);
        index = next_db_index
            .max(next_ref_index)
            .max(index.saturating_add(1));
    }
    let (index, ref_name, commit_sha) = chosen?;
    let created_at = now_iso();
    let sid_i = session_id;
    let ref_i = ref_name.clone();
    let sha_i = commit_sha.clone();
    let tid_i = turn_id;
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

pub(crate) async fn capture_git_checkpoint_for_turn(
    db: &Arc<DeskDb>,
    realtime: &Arc<crate::event_hub::Batch4State>,
    session: &SessionRecord,
    workdir: &Path,
    turn_id: Option<&str>,
) -> Option<CheckpointRecord> {
    let prepared = prepare_git_checkpoint_tree(session, workdir, turn_id).await?;
    commit_prepared_git_checkpoint(db, realtime, prepared).await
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

#[cfg(test)]
mod tests {
    use super::*;
    use af_desk_db::write::new_uuid;
    use serde_json::json;

    #[tokio::test]
    async fn capture_jumps_past_ten_orphan_refs_for_two_consecutive_turns() {
        let repo = std::env::temp_dir().join(format!("af-cp-orphan-{}", new_uuid()));
        std::fs::create_dir_all(&repo).expect("create repo");
        let init = run_isolated_git(&repo, &["init", "-b", "main"])
            .await
            .expect("git init");
        assert!(init.status.success());
        let envs = [
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@localhost"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@localhost"),
        ];
        std::fs::write(repo.join("f.txt"), "seed").expect("write");
        let add = run_isolated_git(&repo, &["add", "f.txt"])
            .await
            .expect("add");
        assert!(add.status.success());
        let commit = run_isolated_git_env(&repo, &["commit", "-m", "seed"], &envs, None)
            .await
            .expect("commit");
        assert!(commit.status.success());
        let head = git_resolve_commit(&repo, "HEAD").await.expect("head sha");

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let (session, _) = db
            .create_session(
                &json!({
                    "role": "agent",
                    "provider": "codex",
                    "purpose": "orphan jump test",
                    "cwd": repo,
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        for i in 0..10 {
            let r = checkpoint_ref(&session.id, i);
            update_checkpoint_ref_cas(&repo, &session.id, &r, &head, None, "orphan")
                .await
                .expect("seed orphan");
        }

        let realtime = Arc::new(crate::event_hub::Batch4State::default());
        std::fs::write(repo.join("f.txt"), "turn1").expect("write t1");
        let cp1 = capture_git_checkpoint_for_turn(&db, &realtime, &session, &repo, Some("turn-1"))
            .await
            .expect("checkpoint 1");
        assert_eq!(cp1.index, 10);
        assert!(ref_exists(&repo, &checkpoint_ref(&session.id, 10)).await);

        std::fs::write(repo.join("f.txt"), "turn2").expect("write t2");
        let cp2 = capture_git_checkpoint_for_turn(&db, &realtime, &session, &repo, Some("turn-2"))
            .await
            .expect("checkpoint 2");
        assert_eq!(cp2.index, 11);
        assert!(ref_exists(&repo, &checkpoint_ref(&session.id, 11)).await);

        let _ = std::fs::remove_dir_all(&repo);
    }
}
