use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use af_desk_db::DeskDb;
use af_desk_db::worktree_claims::CreatedWorktree;
use serde_json::json;

use crate::event_hub::Batch4State;
use crate::pty_registry::{ManagedPtyEntry, PtySessionSharedState, ScrollbackBuffer};
use crate::worktree_identity::{WorktreeIdentity, WorktreeProbe};

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    worktree: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("af-wt-retire-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp root");
        let root = fs::canonicalize(root).expect("canonical root");
        let repo = root.join("repo");
        fs::create_dir(&repo).expect("repo dir");
        let fixture = Self {
            worktree: root.join("wt"),
            repo,
            root,
        };
        fixture.git(&["init"]);
        fs::write(fixture.repo.join("README.md"), "initial\n").expect("readme");
        fs::write(fixture.repo.join(".gitignore"), "target/\n").expect("gitignore");
        fs::create_dir_all(fixture.repo.join("src/deep")).expect("source dirs");
        fs::write(fixture.repo.join("src/deep/lib.txt"), "tracked\n").expect("source");
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-m", "init"]);
        fixture.add_worktree();
        fixture
    }

    fn git(&self, args: &[&str]) {
        let out = crate::git_env::git_std_command()
            .arg("-C")
            .arg(&self.repo)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn add_worktree(&self) {
        let path = self.worktree.to_str().expect("utf8 path");
        self.git(&["worktree", "add", "--force", "--detach", path, "HEAD"]);
    }

    fn identity(&self) -> Arc<WorktreeIdentity> {
        match WorktreeIdentity::capture(&self.worktree) {
            WorktreeProbe::Present(identity) => identity,
            other => panic!("worktree must exist: {other:?}"),
        }
    }

    fn session_db(&self) -> Arc<DeskDb> {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let (project, _) = db
            .create_project(&json!({
                "name": "wt-fixture",
                "path": self.repo.display().to_string()
            }))
            .expect("create project");
        let identity = self.identity();
        let worktree_path = identity.path().display().to_string();
        let fingerprint = identity.fingerprint().expect("fingerprint");
        let session_id = af_desk_db::write::new_uuid();
        let proof = CreatedWorktree {
            session_id: session_id.clone(),
            project_id: project.id.clone(),
            path: worktree_path.clone(),
            fingerprint,
        };
        let (session, _) = db
            .create_derived_session_with_worktree(
                &json!({
                    "id": session_id,
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": worktree_path,
                    "worktreePath": worktree_path
                }),
                None,
                None,
                None,
                af_desk_db::UsageInitiatorKind::Unknown,
                &proof,
            )
            .expect("create session");
        db.set_session_archived(&session.id, true).expect("archive");
        db
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn terminal(session_id: Option<String>) -> (ManagedPtyEntry, Arc<Mutex<PtySessionSharedState>>) {
    let state = Arc::new(Mutex::new(PtySessionSharedState {
        scrollback: ScrollbackBuffer::new(16),
        cols: 80,
        rows: 24,
        active_client: None,
        detached_at: None,
        exited: false,
        exit_code: None,
        exited_at: None,
    }));
    let entry = ManagedPtyEntry {
        pid: 0,
        session_id,
        cmd_tx: tokio::sync::mpsc::channel(1).0,
        state: Arc::clone(&state),
        detach_notify: Arc::new(tokio::sync::Notify::new()),
        task: tokio::spawn(std::future::pending()),
    };
    (entry, state)
}

#[tokio::test]
async fn worktree_retirement_scheduler_waits_for_live_terminals() {
    let fixture = Fixture::new();
    let db = fixture.session_db();
    let data_dir = fixture.root.join("data");
    fs::create_dir(&data_dir).expect("data dir");
    db.patch_settings_json(
        &data_dir,
        &json!({ "worktrees": { "cleanup": true, "afterDays": 3 } }),
    )
    .expect("enable cleanup");
    let (project, _) = db
        .create_project(&json!({
            "name": "terminals",
            "path": fixture.repo.display().to_string()
        }))
        .expect("project");
    let session_id = db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET project_id = ?1, updated_at = '2020-01-01T00:00:00Z'",
                [&project.id],
            )?;
            Ok(conn.query_row("SELECT id FROM sessions", [], |row| row.get::<_, String>(0))?)
        })
        .expect("stale session");
    let realtime = Arc::new(Batch4State::default());
    let (entry, state) = terminal(Some(session_id));
    assert!(
        realtime
            .pty_sessions
            .insert_entry("pty-test".to_string(), entry)
            .is_ok()
    );
    let tick = || {
        crate::schedule::run_worktree_cleanup_tick(
            &db,
            &data_dir,
            af_desk_db::write::now_millis(),
            None,
            Some(Arc::clone(&realtime)),
        )
    };

    assert_eq!(tick().await, 0);
    assert!(fixture.worktree.join("README.md").exists());

    state.lock().expect("terminal state").exited = true;
    assert_eq!(tick().await, 1);
    assert!(!fixture.worktree.exists());
}
