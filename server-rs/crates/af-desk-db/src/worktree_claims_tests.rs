use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_core::models::SessionRecord;
use af_desk_db_core::now_iso;
use rusqlite::params;
use serde_json::{Value, json};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use crate::worktree_claims::*;
use crate::write_sessions::TurnOrigin;
use crate::write_usage::UsageInitiatorKind;

struct Fixture {
    root: PathBuf,
    worktree: PathBuf,
    db: DeskDb,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("af-claim-{}", uuid::Uuid::new_v4()));
        let worktree = root.join("wt");
        let migrations = crate::test_support::migrations_dir();
        let fixture = Self {
            root,
            worktree,
            db: DeskDb::open_in_memory(Some(&migrations)).expect("db"),
        };
        fixture.add_worktree();
        fixture
    }

    fn add_worktree(&self) {
        fs::create_dir_all(self.worktree.join("sub")).expect("worktree");
        fs::write(self.worktree.join(".git"), "gitdir: /elsewhere\n").expect("gitfile");
    }

    fn replace_worktree(&self) {
        fs::rename(&self.worktree, self.root.join("moved")).expect("move original");
        self.add_worktree();
    }

    fn register_worktree(&self) {
        let admin = self.root.join("admin");
        if admin.exists() {
            fs::rename(&admin, self.root.join("old-admin")).expect("set old admin aside");
        }
        fs::create_dir(&admin).expect("admin folder");
        let git_entry = self.worktree.join(".git");
        fs::write(&git_entry, format!("gitdir: {}\n", admin.display())).expect("gitfile");
        fs::write(admin.join("gitdir"), git_entry.display().to_string()).expect("gitdir");
    }

    fn fingerprint(&self) -> Option<String> {
        let meta = fs::metadata(&self.worktree).expect("worktree metadata");
        worktree_fingerprint(&self.worktree, &meta)
    }

    fn recorded(&self, id: &str) -> Option<String> {
        self.db
            .with_conn(|conn| recorded_identity_on_conn(conn, id, &self.path()))
            .expect("recorded identity")
    }

    fn set_identity(&self, id: &str, identity: &str) {
        let value = json!({ "path": self.path(), "id": identity }).to_string();
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE desk_flags SET value = ?2 WHERE key = ?1",
                    [format!("{IDENTITY_KEY_PREFIX}{id}"), value],
                )?;
                Ok(())
            })
            .expect("set identity");
    }

    fn fork(&self, id: &str) -> SessionRecord {
        self.db
            .fork_session(id, &json!({}), UsageInitiatorKind::Unknown)
            .expect("fork")
            .0
    }

    fn archive(&self, id: &str) {
        self.db.set_session_archived(id, true).expect("archive");
    }

    fn path(&self) -> String {
        self.worktree.display().to_string()
    }

    fn try_session(&self, cwd: &str, worktree: Option<&str>) -> Result<String, DbError> {
        self.db
            .create_session(
                &json!({ "provider": "claude", "cwd": cwd, "worktreePath": worktree }),
                UsageInitiatorKind::Unknown,
            )
            .map(|(session, _)| session.id)
    }

    fn session(&self) -> String {
        self.try_session(&self.path(), Some(&self.path()))
            .expect("session")
    }

    fn claim(&self, id: &str) -> Option<WorktreeRetirementClaim> {
        self.db
            .claim_worktree_retirement(id, &self.path(), None)
            .expect("claim")
    }

    fn claim_inactive(&self, id: &str) -> Option<WorktreeRetirementClaim> {
        self.db
            .claim_worktree_retirement(id, &self.path(), Some("9999-12-31T00:00:00Z"))
            .expect("inactive claim")
    }

    fn set_worktree_path(&self, id: &str, path: &str) {
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
                    [id, path],
                )?;
                Ok(())
            })
            .expect("set worktree path");
    }

    fn set_project(&self, id: &str, project_id: &str) {
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET project_id = ?2 WHERE id = ?1",
                    [id, project_id],
                )?;
                Ok(())
            })
            .expect("set project");
    }

    fn set_session_column(&self, id: &str, column: &str, value: Option<&str>) {
        self.db
            .with_conn(|conn| {
                conn.execute(
                    &format!("UPDATE sessions SET {column} = ?2 WHERE id = ?1"),
                    params![id, value],
                )?;
                Ok(())
            })
            .expect("set session column");
    }

    fn ttl_claim(&self, id: &str) -> WorktreeRetirementClaim {
        self.set_session_column(id, "updated_at", Some("2026-01-01T00:00:00Z"));
        self.db
            .claim_worktree_retirement_for(
                id,
                &self.path(),
                RetirementIntent::Ttl {
                    cutoff: "2026-02-01T00:00:00Z",
                },
            )
            .expect("ttl claim")
    }

    fn recheck_code(&self, claim: &WorktreeRetirementClaim) -> Option<&'static str> {
        match self.db.recheck_worktree_retirement(claim) {
            Ok(()) => None,
            Err(DbError::Conflict { code, .. }) => Some(code),
            Err(err) => panic!("recheck must refuse with a conflict: {err:?}"),
        }
    }

    fn ensure_project(&self, project_id: &str) {
        let repo_path = self.root.join("repo").display().to_string();
        let now = now_iso();
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT OR IGNORE INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at) \
                     VALUES (?1, 'repo', ?1, ?1, ?2, 1, ?3, ?3)",
                    params![project_id, repo_path, now],
                )?;
                Ok(())
            })
            .expect("insert project");
    }

    fn create_desk_created(&self, id: &str, project_id: &str) -> SessionRecord {
        self.ensure_project(project_id);
        let fp = self.fingerprint().expect("fingerprint");
        let proof = CreatedWorktree {
            session_id: id.to_string(),
            project_id: project_id.to_string(),
            path: self.path(),
            fingerprint: fp,
        };
        self.db
            .create_derived_session_with_worktree(
                &json!({
                    "id": id,
                    "projectId": project_id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": self.path(),
                    "worktreePath": self.path(),
                }),
                Some("af/test"),
                Some("main"),
                UsageInitiatorKind::Unknown,
                &proof,
            )
            .expect("desk_created session")
            .0
    }

    fn desk_created_session(&self) -> String {
        self.register_worktree();
        let id = format!("dc-{}", uuid::Uuid::new_v4());
        self.create_desk_created(&id, "proj-a").id
    }

    fn insert_legacy_session(
        &self,
        id: &str,
        worktree_path: Option<&str>,
        (origin, retire_state): (&str, &str),
        archived: bool,
        updated_at: &str,
        pr: Option<&str>,
    ) {
        let project_id = "proj-a";
        self.ensure_project(project_id);
        let archived_at = archived.then_some(updated_at);
        let status = if archived { "archived" } else { "idle" };
        let cwd = worktree_path.unwrap_or("/tmp");
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, worktree_path, created_at, updated_at, archived_at, pr, worktree_origin, worktree_retire_state) \
                     VALUES (?1, ?2, 'agent', '{\"kind\":\"user\"}', 'test', ?1, '{}', 'claude', 'ask', ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        id,
                        project_id,
                        status,
                        cwd,
                        worktree_path,
                        updated_at,
                        archived_at,
                        pr,
                        origin,
                        retire_state
                    ],
                )?;
                Ok(())
            })
            .expect("insert legacy session");
    }

    fn is_detached(&self, id: &str) -> bool {
        let session = self.db.get_session(id).expect("session");
        session.worktree_removed_at.is_some()
    }

    fn retire_state(&self, id: &str) -> WorktreeRetireState {
        self.db
            .get_session_worktree_retire_state(id)
            .expect("retire state")
    }

    fn origin(&self, id: &str) -> WorktreeOrigin {
        self.db.get_session_worktree_origin(id).expect("origin")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn is_retiring<T>(result: Result<T, DbError>) -> bool {
    matches!(
        result,
        Err(DbError::Conflict {
            code: "worktree_retiring",
            ..
        })
    )
}

#[test]
fn worktree_claim_blocks_every_acquisition_until_it_is_released() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    let peer = fixture.session();
    fixture.archive(&owner);
    fixture
        .db
        .set_session_archived(&peer, true)
        .expect("archive peer");
    let claim = fixture.claim_inactive(&owner).expect("only live owner");
    assert_eq!(claim.peer_ids, std::slice::from_ref(&peer));
    assert!(fixture.claim_inactive(&owner).is_none());

    let sub = fixture.worktree.join("sub").display().to_string();
    let turn = || {
        fixture.db.append_session_turn_message(
            &owner,
            "messages",
            &json!({ "input": { "text": "go" } }),
            TurnOrigin::Owner,
        )
    };
    assert!(is_retiring(fixture.try_session(&sub, None)));
    assert!(is_retiring(fixture.db.set_session_archived(&peer, false)));
    assert!(is_retiring(fixture.db.set_session_archived(&owner, false)));
    assert!(is_retiring(fixture.db.fork_session(
        &owner,
        &json!({}),
        UsageInitiatorKind::Unknown
    )));
    assert!(is_retiring(
        fixture.db.ensure_session_worktree_available(&owner)
    ));
    assert!(matches!(
        turn(),
        Err(DbError::Conflict {
            code: "session_archived",
            ..
        })
    ));
    assert!(matches!(
        fixture.db.resume_session_recovery(&owner),
        Err(DbError::Conflict {
            code: "session_archived",
            ..
        })
    ));

    drop(claim);
    let unarchived = fixture
        .db
        .set_session_archived(&owner, false)
        .expect("unarchive after release");
    assert!(unarchived.0.worktree_removed_at.is_none());
    turn().expect("turn after release");
    assert!(fixture.claim_inactive(&owner).is_none());
}

#[test]
fn worktree_claim_keeps_a_waiting_message_from_being_sent_now() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    let elsewhere = fixture.root.join("elsewhere").display().to_string();
    let chat = fixture.try_session(&elsewhere, None).expect("chat");
    let add = |text: &str| {
        fixture
            .db
            .append_session_turn_message(
                &chat,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Owner,
            )
            .expect("append")
    };
    let running = add("one");
    let waiting = add("two");
    assert_eq!(waiting["status"], "queued");
    let turn = |sent: &Value| sent["turnId"].as_str().expect("turn").to_string();
    let send_now = || {
        fixture
            .db
            .put_queued_owner_turn_first(&chat, &turn(&waiting))
    };
    let status = |sent: &Value| {
        fixture
            .db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM turns WHERE id = ?1",
                    [turn(sent)],
                    |row| row.get::<_, String>(0),
                )?)
            })
            .expect("turn status")
    };

    fixture.archive(&owner);
    let claim = fixture.claim(&owner).expect("claim");
    fixture.set_worktree_path(&chat, &fixture.path());
    let before = status(&running);
    assert!(is_retiring(send_now()));
    assert_eq!(status(&running), before);
    assert_eq!(status(&waiting), "queued");

    drop(claim);
    assert!(send_now().is_ok());
    assert_eq!(status(&running), "interrupted");
    assert_eq!(status(&waiting), "queued");
}

#[test]
fn worktree_claim_refuses_a_session_restored_just_before_the_claim() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    fixture
        .db
        .set_session_archived(&owner, false)
        .expect("restore");

    assert!(fixture.claim(&owner).is_none());
    assert!(ensure_paths_not_retiring(&[&fixture.path()]).is_ok());
    assert!(!fixture.is_detached(&owner));

    fixture.archive(&owner);
    assert!(fixture.claim(&owner).is_some());
}

#[test]
fn worktree_removal_is_not_recorded_for_sessions_that_moved_to_another_path() {
    let fixture = Fixture::new();
    let owner = fixture.session();
    let peer = fixture.session();
    fixture.archive(&owner);
    fixture.archive(&peer);
    let elsewhere = fixture.root.join("elsewhere").display().to_string();
    let replaced = || {
        fixture
            .db
            .record_replaced_worktree(&owner, &fixture.path(), None)
            .expect("record replacement")
    };
    fixture.set_worktree_path(&owner, &elsewhere);
    fixture.set_worktree_path(&peer, &elsewhere);
    fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move original");
    let absent = fixture
        .db
        .record_absent_worktree(&owner, &fixture.path())
        .expect("record absence");
    assert!(absent.is_none());
    fixture.add_worktree();
    assert!(replaced().worktree_removed_at.is_none());
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Idle);

    fixture.set_worktree_path(&owner, &fixture.path());
    assert!(replaced().worktree_removed_at.is_none());
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Replaced);
    assert!(!fixture.is_detached(&peer));
    assert_eq!(fixture.retire_state(&peer), WorktreeRetireState::Idle);
}

#[test]
fn worktree_identity_does_not_follow_a_symlink_at_the_worktree_path() {
    let fixture = Fixture::new();
    let owner = fixture.session();
    fixture.archive(&owner);
    let moved = fixture.root.join("moved");
    fs::rename(&fixture.worktree, &moved).expect("move original");
    std::os::unix::fs::symlink(&moved, &fixture.worktree).expect("link to original");

    let aliased = fixture.session();
    assert!(fixture.recorded(&aliased).is_none());
    let absent = fixture
        .db
        .record_absent_worktree(&owner, &fixture.path())
        .expect("record absence");
    assert!(absent.is_none());
    let replaced = fixture
        .db
        .record_replaced_worktree(&owner, &fixture.path(), None)
        .expect("record replacement");
    assert!(replaced.worktree_removed_at.is_none());
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Replaced);
    assert!(!fixture.is_detached(&aliased));
    assert_eq!(fixture.retire_state(&aliased), WorktreeRetireState::Idle);
}

#[test]
fn worktree_claim_refuses_a_live_session_below_the_worktree_and_fresh_activity() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    assert!(
        fixture
            .db
            .claim_worktree_retirement(&owner, &fixture.path(), Some("2000-01-01T00:00:00Z"))
            .expect("stale check")
            .is_none()
    );
    fixture.archive(&owner);
    let sub = fixture.worktree.join("sub").display().to_string();
    let below = fixture.try_session(&sub, None).expect("nested session");
    assert!(fixture.claim(&owner).is_none());
    fixture
        .db
        .set_session_archived(&below, true)
        .expect("archive nested");
    assert!(fixture.claim(&owner).is_some());
}

#[test]
fn worktree_identity_detaches_archived_sessions_from_a_reused_path() {
    let fixture = Fixture::new();
    let old = fixture.session();
    let peer = fixture.session();
    let forked_from = fixture.session();
    for id in [&old, &peer, &forked_from] {
        fixture.db.set_session_archived(id, true).expect("archive");
    }
    fixture.replace_worktree();
    let newcomer = fixture.session();
    fixture
        .db
        .set_session_archived(&newcomer, true)
        .expect("archive newcomer");

    let (fork, _) = fixture
        .db
        .fork_session(&forked_from, &json!({}), UsageInitiatorKind::Unknown)
        .expect("fork");
    assert_ne!(fork.worktree_path.as_deref(), Some(fixture.path().as_str()));
    assert_ne!(fork.cwd, fixture.path());

    let err = fixture
        .db
        .set_session_archived(&old, false)
        .expect_err("unarchive must refuse replaced worktree");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "worktree_identity_mismatch",
            ..
        }
    ));
    assert!(!fixture.is_detached(&old));
    fixture
        .db
        .record_replaced_worktree(&old, &fixture.path(), None)
        .expect("record replacement");
    assert_eq!(fixture.retire_state(&old), WorktreeRetireState::Replaced);
    assert!(!fixture.is_detached(&old));
    assert!(!fixture.is_detached(&peer));
    assert_eq!(fixture.retire_state(&peer), WorktreeRetireState::Idle);
    assert!(!fixture.is_detached(&newcomer));
}

#[test]
fn worktree_fork_never_gains_ownership_from_an_unknown_identity() {
    let fixture = Fixture::new();
    fixture.register_worktree();
    let source = fixture.session();
    let owned = fixture.fork(&source);
    assert!(fixture.recorded(&source).is_some());
    assert_eq!(fixture.recorded(&owned.id), fixture.recorded(&source));
    assert_eq!(fixture.origin(&owned.id), WorktreeOrigin::External);

    fixture.set_identity(&source, "1:1");
    let legacy_fork = fixture.fork(&source);
    let nested_fork = fixture.fork(&legacy_fork.id);
    for fork in [&legacy_fork, &nested_fork] {
        assert_eq!(fork.worktree_path.as_deref(), Some(fixture.path().as_str()));
        assert!(fixture.recorded(&fork.id).is_none());
        assert_eq!(fixture.origin(&fork.id), WorktreeOrigin::External);
    }
    for id in [&source, &owned.id, &legacy_fork.id, &nested_fork.id] {
        fixture.archive(id);
    }
    assert!(fixture.claim(&legacy_fork.id).is_none());
}

#[test]
fn worktree_derived_from_a_legacy_session_owns_its_own_new_folder() {
    let fixture = Fixture::new();
    let legacy_path = fixture.root.join("legacy").display().to_string();
    let source = fixture
        .try_session(&legacy_path, Some(&legacy_path))
        .expect("legacy session");
    let (derived, _) = fixture
        .db
        .create_derived_session(
            &json!({
                "provider": "claude",
                "cwd": fixture.path(),
                "worktreePath": fixture.path(),
                "forkedFrom": { "sessionId": source, "kind": "fork" }
            }),
            None,
            None,
            UsageInitiatorKind::Unknown,
        )
        .expect("derived session");
    assert!(fixture.recorded(&derived.id).is_some());
    assert_eq!(fixture.recorded(&derived.id), fixture.fingerprint());
    assert_eq!(fixture.origin(&derived.id), WorktreeOrigin::External);
}

#[test]
fn worktree_identity_changes_with_its_registration_in_the_same_folder() {
    let fixture = Fixture::new();
    let session = fixture.desk_created_session();
    let recorded = fixture.recorded(&session);
    assert!(recorded.is_some());
    assert_eq!(recorded, fixture.fingerprint());

    fixture.register_worktree();
    fixture.archive(&session);
    assert!(fixture.claim(&session).is_none());
    let kept = fixture
        .db
        .record_replaced_worktree(&session, &fixture.path(), None)
        .expect("same folder");
    assert!(kept.worktree_removed_at.is_none());
    assert_eq!(
        fixture.retire_state(&session),
        WorktreeRetireState::Replaced
    );

    let fork = fixture.fork(&session);
    assert_eq!(fork.worktree_path.as_deref(), Some(fixture.path().as_str()));
    assert!(fixture.recorded(&fork.id).is_none());
    assert_eq!(fixture.origin(&fork.id), WorktreeOrigin::External);
}

#[test]
fn worktree_moved_by_another_claim_is_not_recorded_as_removed() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    let peer = fixture.session();
    fixture.archive(&owner);
    fixture.archive(&peer);
    let moved = fixture.root.join("moved");
    let replaced = |id: &str, claim: Option<&WorktreeRetirementClaim>| {
        fixture
            .db
            .record_replaced_worktree(id, &fixture.path(), claim)
            .expect("record replacement")
    };

    let claim = fixture.claim(&owner).expect("claim");
    fs::rename(&fixture.worktree, &moved).expect("move aside");
    let sub = fixture.worktree.join("sub").display().to_string();
    assert!(is_retiring(ensure_paths_not_retiring(&[&sub])));
    assert!(is_retiring(
        fixture.db.ensure_session_worktree_available(&owner)
    ));
    for id in [&owner, &peer] {
        let absent = fixture
            .db
            .record_absent_worktree(id, &fixture.path())
            .expect("record absence");
        assert!(absent.is_none());
        assert!(replaced(id, None).worktree_removed_at.is_none());
    }
    fixture.add_worktree();
    assert!(replaced(&owner, None).worktree_removed_at.is_none());
    assert!(replaced(&peer, None).worktree_removed_at.is_none());
    fs::remove_dir_all(&fixture.worktree).expect("remove newcomer");

    fs::rename(&moved, &fixture.worktree).expect("move back");
    drop(claim);
    assert!(ensure_paths_not_retiring(&[&sub]).is_ok());
    assert!(fixture.db.ensure_session_worktree_available(&owner).is_ok());
    assert!(replaced(&peer, None).worktree_removed_at.is_none());
    assert!(!fixture.is_detached(&owner));

    let second_claim = fixture.claim(&owner).expect("second claim");
    fs::rename(&fixture.worktree, &moved).expect("lose worktree");
    assert!(replaced(&owner, None).worktree_removed_at.is_none());
    assert!(!fixture.is_detached(&peer));
    assert!(
        replaced(&owner, Some(&second_claim))
            .worktree_removed_at
            .is_none()
    );
    assert!(!fixture.is_detached(&peer));
    let finished = fixture
        .db
        .finish_worktree_retirement(&second_claim)
        .expect("finish verified claim");
    assert!(finished.worktree_removed_at.is_some());
    assert!(!fixture.is_detached(&peer));
}

#[test]
fn worktree_identity_preserves_link_on_device_only_shift_and_still_blocks_deletion() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    let meta = fs::symlink_metadata(&fixture.worktree).expect("metadata");
    let dir_key = directory_key(&meta).expect("directory key");
    let other_dev = meta.dev().wrapping_add(1);
    let current_fp = fixture.fingerprint().expect("current fingerprint");
    let other_device_id = format!("{FINGERPRINT_PREFIX}{dir_key}|{other_dev}|unregistered:x");

    assert_ne!(current_fp, other_device_id);
    assert!(!holds_other_directory(&fixture.path(), &other_device_id));

    fixture.set_identity(&owner, &other_device_id);
    fixture.archive(&owner);
    assert!(fixture.claim(&owner).is_none());
    assert!(
        fixture
            .db
            .ensure_session_worktree_available("missing-session")
            .is_ok()
    );
    let kept = fixture
        .db
        .record_replaced_worktree(&owner, &fixture.path(), None)
        .expect("device-only shift must not detach");
    assert!(kept.worktree_removed_at.is_none());

    let (restored, _) = fixture
        .db
        .set_session_archived(&owner, false)
        .expect("unarchive");
    assert!(restored.worktree_removed_at.is_none());

    let other_dir_id = format!(
        "{FINGERPRINT_PREFIX}{}:0|{}|unregistered:x",
        meta.ino().wrapping_add(1),
        meta.dev()
    );
    assert!(holds_other_directory(&fixture.path(), &other_dir_id));
}

#[test]
fn absent_worktree_is_recorded_before_its_path_can_be_reused() {
    let fixture = Fixture::new();
    let old = fixture.session();
    let live = fixture.session();
    fixture
        .db
        .set_session_archived(&old, true)
        .expect("archive");
    let record = || {
        fixture
            .db
            .record_absent_worktree(&old, &fixture.path())
            .expect("record absence")
    };
    assert!(record().is_none());
    fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move away");
    let updated = record().expect("mark missing");
    assert!(updated.worktree_removed_at.is_none());
    assert_eq!(fixture.retire_state(&old), WorktreeRetireState::Missing);
    assert!(!fixture.is_detached(&live));
    assert_eq!(fixture.retire_state(&live), WorktreeRetireState::Idle);

    fixture.add_worktree();
    let newcomer = fixture.session();
    assert!(record().is_none());
    assert!(!fixture.is_detached(&old));
    assert!(!fixture.is_detached(&newcomer));
}

#[test]
fn legacy_worktree_origin_backfills_unknown() {
    let root = std::env::temp_dir().join(format!("af-mig-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("temp dir");
    let db_path = root.join("legacy.db");
    let migrations = crate::test_support::migrations_dir();
    let mut entries: Vec<_> = fs::read_dir(&migrations)
        .expect("read migrations")
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .collect();
    entries.sort_by_key(|e| e.file_name());
    let pre_mig = root.join("pre-migrations");
    fs::create_dir_all(&pre_mig).expect("pre migrations dir");
    for entry in &entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "20261222010000_session_worktree_origin" {
            continue;
        }
        let dest = pre_mig.join(&name);
        fs::create_dir_all(&dest).expect("copy dir");
        fs::copy(
            entry.path().join("migration.sql"),
            dest.join("migration.sql"),
        )
        .expect("copy sql");
    }
    {
        let pre_db = DeskDb::open(&db_path, Some(&pre_mig)).expect("open pre-migration db");
        pre_db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, worktree_path, branch, created_at, updated_at) \
                     VALUES ('legacy-wt', 'agent', '{\"kind\":\"user\"}', 'p', 'k', '{}', 'claude', 'ask', 'idle', '/tmp/desk/wt', '/tmp/desk/wt', 'af/managed', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                    [],
                )?;
                conn.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES ('session_worktree_identity:legacy-wt', '{\"path\":\"/tmp/desk/wt\",\"id\":\"v2|1:1|1|1:1:1:/a\"}', '2026-01-01T00:00:00Z')",
                    [],
                )?;
                Ok(())
            })
            .expect("insert legacy row");
    }
    let upgraded = DeskDb::open(&db_path, Some(&migrations)).expect("upgrade db");
    assert_eq!(
        upgraded
            .get_session_worktree_origin("legacy-wt")
            .expect("origin"),
        WorktreeOrigin::Unknown
    );
    assert_eq!(
        upgraded
            .get_session_worktree_retire_state("legacy-wt")
            .expect("retire state"),
        WorktreeRetireState::Idle
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn public_registration_cannot_forge_desk_created() {
    let fixture = Fixture::new();
    fixture.register_worktree();
    for key in ["worktreePath", "worktree_path"] {
        let mut body = json!({
            "provider": "claude",
            "cwd": fixture.path(),
            "owned": true,
            "managed": true,
            "origin": "desk_created",
            "worktreeOrigin": "desk_created",
            "worktree_origin": "desk_created",
            "startMeta": {
                "owned": true,
                "managed": true,
                "origin": "desk_created",
                "worktreeOrigin": "desk_created",
                "worktree_origin": "desk_created"
            },
            "workspace": {
                "owned": true,
                "managed": true,
                "origin": "desk_created",
                "worktreeOrigin": "desk_created",
                "worktree_origin": "desk_created"
            }
        });
        body[key] = json!(fixture.path());
        let (session, _) = fixture
            .db
            .create_session(&body, UsageInitiatorKind::Unknown)
            .expect("create session");
        assert_eq!(fixture.origin(&session.id), WorktreeOrigin::External);
        fixture.archive(&session.id);
        assert!(fixture.claim(&session.id).is_none());
    }
    let (no_wt, _) = fixture
        .db
        .create_session(
            &json!({
                "provider": "claude",
                "cwd": fixture.path(),
                "owned": true,
                "worktreeOrigin": "desk_created",
                "worktree_origin": "desk_created"
            }),
            UsageInitiatorKind::Unknown,
        )
        .expect("create session without worktreePath");
    assert_eq!(fixture.origin(&no_wt.id), WorktreeOrigin::Unknown);
}

#[test]
fn checked_start_cannot_forge_worktree_origin() {
    let fixture = Fixture::new();
    fixture.register_worktree();
    fixture.ensure_project("proj-chk");
    let input = json!({
        "projectId": "proj-chk",
        "role": "agent",
        "workKey": "wk-1",
        "provider": "claude",
        "cwd": fixture.path(),
        "worktreePath": fixture.path(),
        "owned": true,
        "managed": true,
        "origin": "desk_created",
        "worktreeOrigin": "desk_created",
        "worktree_origin": "desk_created",
        "startMeta": { "worktree_origin": "desk_created" }
    });
    let result = fixture
        .db
        .create_checked_session(
            &input,
            UsageInitiatorKind::Unknown,
            &json!({}),
            Some("owner"),
            None,
            false,
        )
        .expect("checked start");
    let session = match result {
        crate::write_sessions::conflicts::CheckedStart::Created(s, _) => *s,
        _ => panic!("expected created"),
    };
    assert_eq!(fixture.origin(&session.id), WorktreeOrigin::External);
}

#[test]
fn created_worktree_requires_matching_initial_fingerprint() {
    let fixture = Fixture::new();
    fixture.register_worktree();
    fixture.ensure_project("proj-a");
    let valid_fp = fixture.fingerprint().expect("fp");
    let bad_cases = vec![
        CreatedWorktree {
            session_id: "wrong-id".to_string(),
            project_id: "proj-a".to_string(),
            path: fixture.path(),
            fingerprint: valid_fp.clone(),
        },
        CreatedWorktree {
            session_id: "s-proof".to_string(),
            project_id: "wrong-proj".to_string(),
            path: fixture.path(),
            fingerprint: valid_fp.clone(),
        },
        CreatedWorktree {
            session_id: "s-proof".to_string(),
            project_id: "proj-a".to_string(),
            path: fixture.root.join("other").display().to_string(),
            fingerprint: valid_fp.clone(),
        },
        CreatedWorktree {
            session_id: "s-proof".to_string(),
            project_id: "proj-a".to_string(),
            path: fixture.path(),
            fingerprint: format!("{valid_fp}-mismatch"),
        },
    ];
    for proof in bad_cases {
        let err = fixture
            .db
            .create_derived_session_with_worktree(
                &json!({
                    "id": "s-proof",
                    "projectId": "proj-a",
                    "role": "agent",
                    "provider": "claude",
                    "cwd": fixture.path(),
                    "worktreePath": fixture.path()
                }),
                None,
                None,
                UsageInitiatorKind::Unknown,
                &proof,
            )
            .expect_err("bad proof must fail");
        assert!(matches!(err, DbError::Conflict { .. }));
        assert!(fixture.db.get_session("s-proof").is_err());
        assert!(fixture.recorded("s-proof").is_none());
    }

    let no_req_wt_proof = CreatedWorktree {
        session_id: "s-no-wt".to_string(),
        project_id: "proj-a".to_string(),
        path: fixture.path(),
        fingerprint: valid_fp.clone(),
    };
    assert!(matches!(
        fixture.db.create_derived_session_with_worktree(
            &json!({
                "id": "s-no-wt",
                "projectId": "proj-a",
                "role": "agent",
                "provider": "claude",
                "cwd": fixture.path()
            }),
            None,
            None,
            UsageInitiatorKind::Unknown,
            &no_req_wt_proof,
        ),
        Err(DbError::Conflict { .. })
    ));

    let unreg_dir = fixture.root.join("unreg");
    fs::create_dir_all(&unreg_dir).expect("unreg dir");
    fs::write(unreg_dir.join(".git"), "gitdir: /nonexistent\n").expect("unreg git");
    let unreg_meta = fs::symlink_metadata(&unreg_dir).expect("meta");
    let unreg_fp = worktree_fingerprint(&unreg_dir, &unreg_meta).expect("unreg fp");
    assert!(!is_registered_fingerprint(&unreg_fp));
    let unreg_proof = CreatedWorktree {
        session_id: "s-unreg".to_string(),
        project_id: "proj-a".to_string(),
        path: unreg_dir.display().to_string(),
        fingerprint: unreg_fp,
    };
    assert!(matches!(
        fixture.db.create_derived_session_with_worktree(
            &json!({
                "id": "s-unreg",
                "projectId": "proj-a",
                "role": "agent",
                "provider": "claude",
                "cwd": unreg_dir.display().to_string(),
                "worktreePath": unreg_dir.display().to_string()
            }),
            None,
            None,
            UsageInitiatorKind::Unknown,
            &unreg_proof,
        ),
        Err(DbError::Conflict {
            code: "worktree_unapproved_repository",
            ..
        })
    ));

    let created = fixture.create_desk_created("s-ok", "proj-a");
    assert_eq!(fixture.origin(&created.id), WorktreeOrigin::DeskCreated);
    let shared_proof = CreatedWorktree {
        session_id: "s-shared".to_string(),
        project_id: "proj-a".to_string(),
        path: fixture.path(),
        fingerprint: valid_fp,
    };
    assert!(matches!(
        fixture.db.create_derived_session_with_worktree(
            &json!({
                "id": "s-shared",
                "projectId": "proj-a",
                "role": "agent",
                "provider": "claude",
                "cwd": fixture.path(),
                "worktreePath": fixture.path()
            }),
            None,
            None,
            UsageInitiatorKind::Unknown,
            &shared_proof,
        ),
        Err(DbError::Conflict {
            code: "worktree_binding_mismatch",
            ..
        })
    ));
}

#[test]
fn fork_and_reregistration_never_inherit_creation() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    assert_eq!(fixture.origin(&owner), WorktreeOrigin::DeskCreated);

    let forked = fixture.fork(&owner);
    assert_eq!(fixture.origin(&forked.id), WorktreeOrigin::External);

    let reregistered = fixture.session();
    assert_eq!(fixture.origin(&reregistered), WorktreeOrigin::External);

    fixture.archive(&owner);
    fixture.archive(&forked.id);
    fixture.archive(&reregistered);
    assert!(fixture.claim(&forked.id).is_none());
    assert!(fixture.claim(&reregistered).is_none());
}

#[test]
fn automatic_claim_requires_origin_and_matching_identity() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_origin = 'external' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("set external");
    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &owner,
            &fixture.path(),
            RetirementIntent::Archive
        ),
        Err(DbError::Conflict {
            code: "external_origin",
            ..
        })
    ));

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_origin = 'unknown' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("set unknown");
    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &owner,
            &fixture.path(),
            RetirementIntent::Archive
        ),
        Err(DbError::Conflict {
            code: "unknown_origin",
            ..
        })
    ));

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_origin = 'desk_created' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("restore desk_created");

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'waiting' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("set waiting");
    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &owner,
            &fixture.path(),
            RetirementIntent::Archive
        ),
        Err(DbError::Conflict {
            code: "worktree_active_session",
            ..
        })
    ));

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'archived' WHERE id = ?1",
                [&owner],
            )?;
            conn.execute(
                "UPDATE sessions SET af_run = 'run-1' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("set af_run");
    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &owner,
            &fixture.path(),
            RetirementIntent::Archive
        ),
        Err(DbError::Conflict {
            code: "af_worktree_forbidden",
            ..
        })
    ));

    fixture
        .db
        .with_conn(|conn| {
            conn.execute("UPDATE sessions SET af_run = NULL WHERE id = ?1", [&owner])?;
            Ok(())
        })
        .expect("clear af_run");

    let real_fp = fixture.fingerprint().expect("real fp");
    fixture.set_identity(&owner, &format!("{real_fp}-tampered"));
    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &owner,
            &fixture.path(),
            RetirementIntent::Archive
        ),
        Err(DbError::Conflict {
            code: "worktree_identity_mismatch",
            ..
        })
    ));

    fixture.set_identity(&owner, &real_fp);
    let claim = fixture
        .db
        .claim_worktree_retirement_for(&owner, &fixture.path(), RetirementIntent::Archive)
        .expect("valid desk_created claim");
    assert_eq!(claim.origin, WorktreeOrigin::DeskCreated);
    assert_eq!(claim.verified_fingerprint, real_fp);
}

#[test]
fn ttl_excludes_unarchived_and_preserved_rows_before_limit() {
    let fixture = Fixture::new();
    for i in 0..200 {
        fixture.insert_legacy_session(
            &format!("ext-{i:03}"),
            Some(&format!("/tmp/ext-{i}")),
            ("external", "idle"),
            true,
            "2026-01-01T00:00:00Z",
            None,
        );
        fixture.insert_legacy_session(
            &format!("unk-{i:03}"),
            Some(&format!("/tmp/unk-{i}")),
            ("unknown", "idle"),
            true,
            "2026-01-01T00:00:00Z",
            None,
        );
        fixture.insert_legacy_session(
            &format!("live-{i:03}"),
            Some(&format!("/tmp/live-{i}")),
            ("desk_created", "idle"),
            false,
            "2026-01-01T00:00:00Z",
            None,
        );
    }
    fixture.insert_legacy_session(
        "miss-001",
        Some("/tmp/miss-1"),
        ("desk_created", "missing"),
        true,
        "2026-01-01T00:00:00Z",
        None,
    );
    fixture.insert_legacy_session(
        "repl-001",
        Some("/tmp/repl-1"),
        ("desk_created", "replaced"),
        true,
        "2026-01-01T00:00:00Z",
        None,
    );
    fixture.insert_legacy_session(
        "target-ok",
        Some("/tmp/target-ok"),
        ("desk_created", "idle"),
        true,
        "2026-01-02T00:00:00Z",
        None,
    );

    let rows = fixture
        .db
        .list_stale_inactive_session_worktrees("2026-02-01T00:00:00Z")
        .expect("ttl list");
    let ids: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(ids, vec!["target-ok"]);
}

#[test]
fn ttl_pages_past_open_pull_requests() {
    let fixture = Fixture::new();
    for i in 0..205 {
        fixture.insert_legacy_session(
            &format!("pr-{i:03}"),
            Some(&format!("/tmp/pr-{i}")),
            ("desk_created", "idle"),
            true,
            "2026-01-01T00:00:00Z",
            Some(r#"{"state":"open"}"#),
        );
    }
    fixture.insert_legacy_session(
        "eligible-after-pr",
        Some("/tmp/eligible"),
        ("desk_created", "idle"),
        true,
        "2026-01-02T00:00:00Z",
        Some(r#"{"state":"merged"}"#),
    );

    let rows = fixture
        .db
        .list_stale_inactive_session_worktrees("2026-02-01T00:00:00Z")
        .expect("ttl list");
    let ids: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(ids, vec!["eligible-after-pr"]);
}

#[test]
fn ttl_recheck_refuses_activity_past_the_cutoff_after_the_claim() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    let claim = fixture.ttl_claim(&owner);

    fixture.set_session_column(&owner, "updated_at", Some("2026-02-01T00:00:01Z"));

    assert_eq!(
        fixture.recheck_code(&claim),
        Some("worktree_active_session")
    );
    assert!(!fixture.is_detached(&owner));
}

#[test]
fn ttl_recheck_refuses_a_pull_request_opened_after_the_claim() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    let claim = fixture.ttl_claim(&owner);

    fixture.set_session_column(&owner, "pr", Some(r#"{"state":"open"}"#));
    assert_eq!(
        fixture.recheck_code(&claim),
        Some("worktree_active_session")
    );
    assert!(!fixture.is_detached(&owner));

    fixture.set_session_column(&owner, "pr", Some(r#"{"state":"merged"}"#));
    assert_eq!(fixture.recheck_code(&claim), None);
}

#[test]
fn ttl_recheck_allows_an_unchanged_row() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    let claim = fixture.ttl_claim(&owner);

    assert_eq!(fixture.recheck_code(&claim), None);
    assert!(!fixture.is_detached(&owner));
    let finished = fixture
        .db
        .finish_worktree_retirement(&claim)
        .expect("finish after recheck");
    assert!(finished.worktree_removed_at.is_some());
}

#[test]
fn ttl_recheck_refuses_a_row_that_left_the_claimed_state() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    let claim = fixture.ttl_claim(&owner);
    let session = fixture.db.get_session(&owner).expect("session");
    let archived_at = session.archived_at.as_deref();
    let project_id = session.project_id.as_deref();
    let worktree_path = session.worktree_path.as_deref();
    let stamp = Some("2026-01-01T00:00:00Z");

    for (column, changed, original, code) in [
        ("archived_at", None, archived_at, "session_not_archived"),
        ("worktree_removed_at", stamp, None, "worktree_removed"),
        (
            "worktree_path",
            Some("/tmp/elsewhere"),
            worktree_path,
            "worktree_binding_mismatch",
        ),
        (
            "project_id",
            Some("proj-other"),
            project_id,
            "worktree_binding_mismatch",
        ),
        (
            "worktree_origin",
            Some("external"),
            Some("desk_created"),
            "external_origin",
        ),
        (
            "worktree_retire_state",
            Some("replaced"),
            Some("pending"),
            "worktree_identity_mismatch",
        ),
    ] {
        fixture.set_session_column(&owner, column, changed);
        assert_eq!(fixture.recheck_code(&claim), Some(code), "{column}");
        fixture.set_session_column(&owner, column, original);
        assert_eq!(fixture.recheck_code(&claim), None, "{column} restored");
    }
}

#[test]
fn ttl_recheck_refuses_a_recorded_fingerprint_changed_after_the_claim() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    let claim = fixture.ttl_claim(&owner);
    let recorded = fixture.recorded(&owner).expect("recorded");

    fixture.set_identity(&owner, &format!("{recorded}-changed"));
    assert_eq!(
        fixture.recheck_code(&claim),
        Some("worktree_identity_mismatch")
    );
    assert!(matches!(
        fixture.db.finish_worktree_retirement(&claim),
        Err(DbError::Conflict {
            code: "worktree_identity_mismatch",
            ..
        })
    ));
    assert!(!fixture.is_detached(&owner));

    fixture.set_identity(&owner, &recorded);
    assert_eq!(fixture.recheck_code(&claim), None);
}

#[test]
fn ttl_recheck_leaves_archive_and_manual_claims_unaffected() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    let recorded = fixture.recorded(&owner).expect("recorded");
    let expected = expected_worktree_fingerprint(&owner, "proj-a", &fixture.path(), &recorded)
        .expect("expected");

    for intent in [
        RetirementIntent::Archive,
        RetirementIntent::Manual {
            project_id: "proj-a",
            expected_fingerprint: &expected,
        },
    ] {
        fixture.set_session_column(&owner, "updated_at", Some("2026-01-01T00:00:00Z"));
        fixture.set_session_column(&owner, "pr", None);
        let claim = fixture
            .db
            .claim_worktree_retirement_for(&owner, &fixture.path(), intent)
            .expect("claim");
        fixture.set_session_column(&owner, "updated_at", Some("9999-12-31T00:00:00Z"));
        fixture.set_session_column(&owner, "pr", Some(r#"{"state":"open"}"#));

        assert_eq!(fixture.recheck_code(&claim), None, "{intent:?}");
    }
}

#[test]
fn sweep_option_d_zero_starvation_with_200_plus_open_prs_and_refusals() {
    let fixture = Fixture::new();
    for i in 0..201 {
        fixture.insert_legacy_session(
            &format!("open-pr-{i:03}"),
            Some(&format!("/tmp/open-pr-{i}")),
            ("desk_created", "idle"),
            true,
            "2026-01-01T00:00:00Z",
            Some(r#"{"state":"open"}"#),
        );
        fixture.insert_legacy_session(
            &format!("refused-{i:03}"),
            Some(&format!("/tmp/refused-{i}")),
            ("desk_created", "idle"),
            true,
            "2026-01-01T00:00:00Z",
            None,
        );
    }
    fixture.insert_legacy_session(
        "target-after-all",
        Some("/tmp/target-after-all"),
        ("desk_created", "idle"),
        true,
        "2026-01-01T00:00:00Z",
        None,
    );

    assert!(
        fixture
            .db
            .begin_worktree_retirement_sweep("2026-02-01T00:00:00Z")
            .expect("admit")
    );

    fixture
        .db
        .with_conn(|conn| {
            for i in 0..201 {
                conn.execute(
                    "UPDATE sessions SET status = 'waiting' WHERE id = ?1",
                    [format!("refused-{i:03}")],
                )?;
            }
            Ok(())
        })
        .expect("activate refused rows");

    let mut page_sizes = Vec::new();
    let mut refused_count = 0usize;
    let mut saw_target = false;
    loop {
        let page = fixture
            .db
            .list_pending_worktree_retirements(200)
            .expect("page");
        if page.is_empty() {
            break;
        }
        page_sizes.push(page.len());
        for item in page {
            if item.session_id == "target-after-all" {
                saw_target = true;
            } else if item.session_id.starts_with("refused-") {
                let err = fixture
                    .db
                    .claim_worktree_retirement_for(
                        &item.session_id,
                        &item.worktree_path,
                        RetirementIntent::Ttl {
                            cutoff: "2026-02-01T00:00:00Z",
                        },
                    )
                    .err()
                    .expect("refused row must fail claim");
                assert!(
                    matches!(
                        err,
                        DbError::Conflict {
                            code: "worktree_active_session",
                            ..
                        }
                    ),
                    "{err:?}"
                );
                refused_count += 1;
            }
            let updated = fixture
                .db
                .complete_pending_worktree_retirement(
                    &item.session_id,
                    &item.project_id,
                    &item.worktree_path,
                    WorktreeRetireState::Idle,
                )
                .expect("complete");
            assert!(updated);
        }
    }
    assert_eq!(page_sizes, vec![200, 200, 3]);
    assert_eq!(refused_count, 201);
    assert!(saw_target);
    assert_eq!(
        fixture.retire_state("target-after-all"),
        WorktreeRetireState::Idle
    );
}

#[test]
fn sweep_option_d_resumes_pending_across_reopen_and_defers_new_arrivals() {
    let root = std::env::temp_dir().join(format!("af-sweep-{}", uuid::Uuid::new_v4()));
    let missing_wt = root.join("missing-wt");
    let missing_wt_str = missing_wt.display().to_string();
    fs::create_dir_all(&root).expect("temp dir");
    let db_path = root.join("sweep.db");
    let migrations = crate::test_support::migrations_dir();
    let db = DeskDb::open(&db_path, Some(&migrations)).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at) \
             VALUES ('proj-a', 'repo', 'proj-a', 'proj-a', '/tmp/repo', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )?;
        for id in ["s1", "s2"] {
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, worktree_path, created_at, updated_at, archived_at, worktree_origin) \
                 VALUES (?1, 'proj-a', 'agent', '{\"kind\":\"user\"}', 'p', ?1, '{}', 'claude', 'ask', 'archived', ?2, ?2, '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z', 'desk_created')",
                params![id, missing_wt_str],
            )?;
        }
        Ok(())
    })
    .expect("seed");
    assert!(
        db.begin_worktree_retirement_sweep("2026-02-01T00:00:00Z")
            .expect("admit")
    );
    let first = db.list_pending_worktree_retirements(1).expect("first");
    assert_eq!(first[0].session_id, "s1");
    assert!(matches!(
        db.complete_pending_worktree_retirement(
            "s1",
            "proj-a",
            &missing_wt_str,
            WorktreeRetireState::Missing,
        ),
        Err(DbError::InvalidInput {
            code: "invalid_worktree_retire_state",
            ..
        })
    ));
    assert!(matches!(
        db.complete_pending_worktree_retirement(
            "s1",
            "proj-a",
            &missing_wt_str,
            WorktreeRetireState::Replaced,
        ),
        Err(DbError::InvalidInput {
            code: "invalid_worktree_retire_state",
            ..
        })
    ));
    assert!(
        db.record_absent_worktree("s1", &missing_wt_str)
            .expect("mark missing via fs check")
            .is_some()
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, worktree_path, created_at, updated_at, archived_at, worktree_origin) \
             VALUES ('s0-new', 'proj-a', 'agent', '{\"kind\":\"user\"}', 'p', 's0-new', '{}', 'claude', 'ask', 'archived', ?1, ?1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'desk_created')",
            [&missing_wt_str],
        )?;
        Ok(())
    })
    .expect("insert earlier arrival");
    drop(db);

    let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen");
    assert!(
        reopened
            .begin_worktree_retirement_sweep("2026-02-01T00:00:00Z")
            .expect("resume")
    );
    let remaining = reopened
        .list_pending_worktree_retirements(200)
        .expect("remaining");
    let rem_ids: Vec<&str> = remaining.iter().map(|r| r.session_id.as_str()).collect();
    assert_eq!(rem_ids, vec!["s2"]);
    assert_eq!(
        reopened
            .get_session_worktree_retire_state("s0-new")
            .expect("new state"),
        WorktreeRetireState::Idle
    );
    assert_eq!(
        reopened
            .get_session_worktree_retire_state("s1")
            .expect("s1 state"),
        WorktreeRetireState::Missing
    );
    let s1 = reopened.get_session("s1").expect("s1");
    assert_eq!(s1.updated_at, "2026-01-02T00:00:00Z");
    assert!(s1.worktree_removed_at.is_none());

    assert!(
        reopened
            .complete_pending_worktree_retirement(
                "s2",
                "proj-a",
                &missing_wt_str,
                WorktreeRetireState::Idle,
            )
            .expect("finish s2")
    );
    assert!(
        reopened
            .begin_worktree_retirement_sweep("2026-02-01T00:00:00Z")
            .expect("next sweep")
    );
    let next = reopened
        .list_pending_worktree_retirements(200)
        .expect("next page");
    let next_ids: Vec<&str> = next.iter().map(|r| r.session_id.as_str()).collect();
    assert_eq!(next_ids, vec!["s0-new", "s2"]);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sweep_option_d_explain_query_plan_uses_partial_index_without_temp_sort() {
    let fixture = Fixture::new();
    let explain = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Vec<String> {
        fixture
            .db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let rows = stmt
                    .query_map(args, |row| row.get::<_, String>(3))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .expect("explain")
    };

    let probe_plan = explain(SWEEP_PENDING_PROBE_SQL, &[]).join("\n");
    assert!(
        probe_plan.contains("sessions_worktree_retirement_idx"),
        "{probe_plan}"
    );
    assert!(!probe_plan.contains("TEMP B-TREE"), "{probe_plan}");

    let cutoff = "2026-02-01T00:00:00Z";
    let admit_plan = explain(SWEEP_ADMIT_SQL, &[&cutoff]).join("\n");
    assert!(
        admit_plan.contains("sessions_worktree_retirement_idx"),
        "{admit_plan}"
    );
    assert!(!admit_plan.contains("TEMP B-TREE"), "{admit_plan}");

    let limit: i64 = 200;
    let page_plan = explain(SWEEP_PENDING_PAGE_SQL, &[&limit]).join("\n");
    assert!(
        page_plan.contains("sessions_worktree_retirement_idx"),
        "{page_plan}"
    );
    assert!(!page_plan.contains("TEMP B-TREE"), "{page_plan}");

    let none_cursor: Option<&str> = None;
    let compat_plan = explain(
        crate::write_sessions::COMPAT_STALE_WORKTREES_SQL,
        &[&cutoff, &none_cursor, &none_cursor],
    )
    .join("\n");
    assert!(
        compat_plan.contains("sessions_worktree_retirement_idx"),
        "{compat_plan}"
    );
    assert!(!compat_plan.contains("TEMP B-TREE"), "{compat_plan}");
}

#[test]
fn sweep_option_d_clears_out_of_scope_pending_rows_without_deadlock() {
    let fixture = Fixture::new();
    for id in ["drop-proj", "drop-wt", "set-af"] {
        fixture.insert_legacy_session(
            id,
            Some(&format!("/tmp/{id}")),
            ("desk_created", "idle"),
            true,
            "2026-01-01T00:00:00Z",
            None,
        );
    }
    fixture.insert_legacy_session(
        "eligible-next",
        Some("/tmp/eligible-next"),
        ("desk_created", "idle"),
        true,
        "2026-01-02T00:00:00Z",
        None,
    );
    assert!(
        fixture
            .db
            .begin_worktree_retirement_sweep("2026-02-01T00:00:00Z")
            .expect("admit")
    );
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET project_id = NULL WHERE id = 'drop-proj'",
                [],
            )?;
            conn.execute(
                "UPDATE sessions SET worktree_path = '' WHERE id = 'drop-wt'",
                [],
            )?;
            conn.execute(
                "UPDATE sessions SET af_run = 'run-1' WHERE id = 'set-af'",
                [],
            )?;
            Ok(())
        })
        .expect("mutate out of scope");

    assert!(
        fixture
            .db
            .complete_pending_worktree_retirement(
                "drop-proj",
                "",
                "/tmp/drop-proj",
                WorktreeRetireState::Idle,
            )
            .expect("clear null project mid-sweep")
    );
    assert!(
        fixture
            .db
            .complete_pending_worktree_retirement(
                "drop-wt",
                "proj-a",
                "",
                WorktreeRetireState::Idle,
            )
            .expect("clear empty worktree mid-sweep")
    );
    assert_eq!(fixture.retire_state("drop-proj"), WorktreeRetireState::Idle);
    assert_eq!(fixture.retire_state("drop-wt"), WorktreeRetireState::Idle);
    assert!(
        fixture
            .db
            .complete_pending_worktree_retirement(
                "eligible-next",
                "proj-a",
                "/tmp/eligible-next",
                WorktreeRetireState::Idle,
            )
            .expect("finish eligible")
    );

    assert!(
        fixture
            .db
            .begin_worktree_retirement_sweep("2026-02-01T00:00:00Z")
            .expect("clear stale af pending and admit next sweep")
    );
    assert_eq!(fixture.retire_state("set-af"), WorktreeRetireState::Idle);
    let next = fixture
        .db
        .list_pending_worktree_retirements(200)
        .expect("next page");
    let next_ids: Vec<&str> = next.iter().map(|r| r.session_id.as_str()).collect();
    assert_eq!(next_ids, vec!["eligible-next"]);
}

#[test]
fn manual_and_archive_claim_and_finish_clear_remounted_excluded_state() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_retire_state = 'replaced' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("mark replaced");
    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &owner,
            &fixture.path(),
            RetirementIntent::Ttl {
                cutoff: "9999-12-31T00:00:00Z"
            },
        ),
        Err(DbError::Conflict {
            code: "worktree_identity_mismatch",
            ..
        })
    ));
    let claim = fixture
        .db
        .claim_worktree_retirement_for(&owner, &fixture.path(), RetirementIntent::Archive)
        .expect("archive claim succeeds when live identity matches");
    let finished = fixture
        .db
        .finish_worktree_retirement(&claim)
        .expect("finish clears prior replaced state");
    assert!(finished.worktree_removed_at.is_some());
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Idle);
    drop(claim);

    let manual_owner = fixture.desk_created_session();
    fixture.archive(&manual_owner);
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_retire_state = 'missing' WHERE id = ?1",
                [&manual_owner],
            )?;
            Ok(())
        })
        .expect("mark missing");
    let recorded = fixture.recorded(&manual_owner).expect("recorded");
    let expected =
        expected_worktree_fingerprint(&manual_owner, "proj-a", &fixture.path(), &recorded)
            .expect("expected");
    let manual_claim = fixture
        .db
        .claim_worktree_retirement_for(
            &manual_owner,
            &fixture.path(),
            RetirementIntent::Manual {
                project_id: "proj-a",
                expected_fingerprint: &expected,
            },
        )
        .expect("manual claim succeeds when remounted identity matches");
    let mut flipped_claim = manual_claim;
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_retire_state = 'replaced' WHERE id = ?1",
                [&manual_owner],
            )?;
            Ok(())
        })
        .expect("concurrent transition after claim");
    assert!(matches!(
        fixture.db.finish_worktree_retirement(&flipped_claim),
        Err(DbError::Conflict {
            code: "worktree_binding_mismatch",
            ..
        })
    ));
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_retire_state = 'missing' WHERE id = ?1",
                [&manual_owner],
            )?;
            Ok(())
        })
        .expect("restore initial state");
    let finished_manual = fixture
        .db
        .finish_worktree_retirement(&flipped_claim)
        .expect("finish clears prior missing state");
    assert!(finished_manual.worktree_removed_at.is_some());
    assert_eq!(
        fixture.retire_state(&manual_owner),
        WorktreeRetireState::Idle
    );
    flipped_claim.peer_ids.clear();
    drop(flipped_claim);
}

#[test]
fn absent_worktree_without_identity_returns_not_found_before_identity_unavailable() {
    let fixture = Fixture::new();
    let id = "missing-no-fp";
    fixture.insert_legacy_session(
        id,
        Some(&fixture.root.join("gone").display().to_string()),
        ("external", "idle"),
        true,
        "2026-01-01T00:00:00Z",
        None,
    );
    let gone_path = fixture.root.join("gone").display().to_string();
    let err = fixture
        .db
        .claim_worktree_retirement_for(
            id,
            &gone_path,
            RetirementIntent::Manual {
                project_id: "proj-a",
                expected_fingerprint: "0000000000000000000000000000000000000000000000000000000000000000",
            },
        )
        .err()
        .expect("absent must fail");
    assert!(matches!(
        err,
        DbError::NotFound {
            code: "worktree_missing",
            ..
        }
    ));
}

#[test]
fn created_worktree_rejects_project_root_and_missing_or_archived_project() {
    let fixture = Fixture::new();
    fixture.register_worktree();
    let fp = fixture.fingerprint().expect("fp");
    let now = now_iso();

    let missing_proj_proof = CreatedWorktree {
        session_id: "s-miss-proj".to_string(),
        project_id: "no-such-proj".to_string(),
        path: fixture.path(),
        fingerprint: fp.clone(),
    };
    assert!(matches!(
        fixture.db.create_derived_session_with_worktree(
            &json!({
                "id": "s-miss-proj",
                "projectId": "no-such-proj",
                "role": "agent",
                "provider": "claude",
                "cwd": fixture.path(),
                "worktreePath": fixture.path()
            }),
            None,
            None,
            UsageInitiatorKind::Unknown,
            &missing_proj_proof,
        ),
        Err(DbError::Conflict {
            code: "worktree_unapproved_repository",
            ..
        })
    ));

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
                 VALUES ('proj-arch', 'repo', 'proj-arch', 'proj-arch', ?1, 1, ?2, ?2, ?2)",
                params![fixture.root.join("other-repo").display().to_string(), now],
            )?;
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at) \
                 VALUES ('proj-same-wt', 'repo', 'proj-same-wt', 'proj-same-wt', ?1, 1, ?2, ?2)",
                params![fixture.path(), now],
            )?;
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at) \
                 VALUES ('proj-nested', 'repo', 'proj-nested', 'proj-nested', ?1, 1, ?2, ?2)",
                params![fixture.worktree.join("sub").display().to_string(), now],
            )?;
            Ok(())
        })
        .expect("insert projects");

    for (sid, pid) in [
        ("s-arch-proj", "proj-arch"),
        ("s-same-wt", "proj-same-wt"),
        ("s-nested", "proj-nested"),
    ] {
        let proof = CreatedWorktree {
            session_id: sid.to_string(),
            project_id: pid.to_string(),
            path: fixture.path(),
            fingerprint: fp.clone(),
        };
        assert!(matches!(
            fixture.db.create_derived_session_with_worktree(
                &json!({
                    "id": sid,
                    "projectId": pid,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": fixture.path(),
                    "worktreePath": fixture.path()
                }),
                None,
                None,
                UsageInitiatorKind::Unknown,
                &proof,
            ),
            Err(DbError::Conflict {
                code: "worktree_unapproved_repository",
                ..
            })
        ));
    }
}

#[test]
fn preserved_worktree_never_stamps_removed_at() {
    let fixture = Fixture::new();
    fixture.register_worktree();
    let owner = fixture.session();
    let peer = fixture.session();
    fixture.archive(&owner);
    fixture.archive(&peer);
    let before_updated = fixture.db.get_session(&owner).expect("owner").updated_at;

    fixture.replace_worktree();
    let kept = fixture
        .db
        .record_replaced_worktree(&owner, &fixture.path(), None)
        .expect("replaced");
    assert!(kept.worktree_removed_at.is_none());
    assert_eq!(kept.updated_at, before_updated);
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Replaced);
    assert!(!fixture.is_detached(&peer));
    assert_eq!(fixture.retire_state(&peer), WorktreeRetireState::Idle);
}

#[test]
fn manual_claim_requires_bound_project_and_identity() {
    let fixture = Fixture::new();
    fixture.register_worktree();
    let ext = fixture.session();
    fixture.set_project(&ext, "proj-manual");
    fixture.archive(&ext);
    let recorded = fixture.recorded(&ext).expect("recorded");
    let expected = expected_worktree_fingerprint(&ext, "proj-manual", &fixture.path(), &recorded)
        .expect("expected fingerprint");
    assert_eq!(expected.len(), 64);

    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &ext,
            &fixture.path(),
            RetirementIntent::Manual {
                project_id: "proj-other",
                expected_fingerprint: &expected,
            },
        ),
        Err(DbError::Conflict {
            code: "worktree_binding_mismatch",
            ..
        })
    ));
    assert!(matches!(
        fixture.db.claim_worktree_retirement_for(
            &ext,
            &fixture.path(),
            RetirementIntent::Manual {
                project_id: "proj-manual",
                expected_fingerprint: "0000000000000000000000000000000000000000000000000000000000000000",
            },
        ),
        Err(DbError::Conflict {
            code: "worktree_identity_mismatch",
            ..
        })
    ));

    let claim = fixture
        .db
        .claim_worktree_retirement_for(
            &ext,
            &fixture.path(),
            RetirementIntent::Manual {
                project_id: "proj-manual",
                expected_fingerprint: &expected,
            },
        )
        .expect("manual claim on external session");
    assert_eq!(claim.origin, WorktreeOrigin::External);
    let finished = fixture
        .db
        .finish_worktree_retirement(&claim)
        .expect("finish manual");
    assert!(finished.worktree_removed_at.is_some());
}

#[test]
fn unarchive_rejects_replaced_only_when_unremoved_and_allows_absent() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);

    fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move away");
    assert!(
        fixture
            .db
            .record_absent_worktree(&owner, &fixture.path())
            .expect("mark missing")
            .is_some()
    );
    let (restored_absent, _) = fixture
        .db
        .set_session_archived(&owner, false)
        .expect("unarchive absent allowed");
    assert!(restored_absent.worktree_removed_at.is_none());
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Missing);

    fixture.archive(&owner);
    fixture.add_worktree();
    assert!(matches!(
        fixture.db.set_session_archived(&owner, false),
        Err(DbError::Conflict {
            code: "worktree_identity_mismatch",
            ..
        })
    ));
    assert!(!fixture.is_detached(&owner));

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_removed_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("mark removed");
    let (restored_removed, _) = fixture
        .db
        .set_session_archived(&owner, false)
        .expect("unarchive already-removed allowed");
    assert!(restored_removed.worktree_removed_at.is_some());
}

#[test]
fn finish_worktree_retirement_stamps_only_claimed_session_without_peer_cascade() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    let ext_peer = fixture.session();
    fixture.archive(&owner);
    fixture.archive(&ext_peer);
    let claim = fixture
        .db
        .claim_worktree_retirement_for(&owner, &fixture.path(), RetirementIntent::Archive)
        .expect("claim");
    let finished = fixture
        .db
        .finish_worktree_retirement(&claim)
        .expect("finish");
    assert!(finished.worktree_removed_at.is_some());
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Idle);
    assert!(!fixture.is_detached(&ext_peer));
}

#[test]
fn manual_finish_succeeds_after_sweep_flips_idle_to_pending() {
    let fixture = Fixture::new();
    let owner = fixture.desk_created_session();
    fixture.archive(&owner);
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET updated_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                [&owner],
            )?;
            Ok(())
        })
        .expect("backdate updated_at");
    let recorded = fixture.recorded(&owner).expect("recorded");
    let expected = expected_worktree_fingerprint(&owner, "proj-a", &fixture.path(), &recorded)
        .expect("expected");
    let claim = fixture
        .db
        .claim_worktree_retirement_for(
            &owner,
            &fixture.path(),
            RetirementIntent::Manual {
                project_id: "proj-a",
                expected_fingerprint: &expected,
            },
        )
        .expect("manual claim on idle row");
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Idle);
    assert!(
        fixture
            .db
            .begin_worktree_retirement_sweep("2026-02-01T00:00:00Z")
            .expect("sweep admits idle row")
    );
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Pending);
    let finished = fixture
        .db
        .finish_worktree_retirement(&claim)
        .expect("finish succeeds despite benign idle->pending flip");
    assert!(finished.worktree_removed_at.is_some());
    assert_eq!(fixture.retire_state(&owner), WorktreeRetireState::Idle);
}
