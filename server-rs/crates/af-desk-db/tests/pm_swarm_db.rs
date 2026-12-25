#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::write_sessions::TurnEffortPatch;
use af_desk_db::{
    BindingStatus, DbError, DeskDb, NewHomeTargetBinding, NewPmSwarmSlice, RoleTurnGuard,
    SliceMode, SliceProvenance, SliceState,
};
use serde_json::json;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_db_path(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-pmswarm-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("agentflow.db")
}

fn open_at(path: &Path) -> DeskDb {
    DeskDb::open(path, Some(&af_desk_db::test_support::migrations_dir())).expect("open db")
}

fn open_memory() -> DeskDb {
    DeskDb::open_in_memory(None).expect("open in-memory db")
}

fn seed_project(db: &DeskDb, id: &str, name: &str, created_at: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) \
             VALUES (?1, ?1, ?2, ?3, 'app', ?4, ?4)",
            rusqlite::params![id, name, format!("/tmp/{id}"), created_at],
        )?;
        Ok(())
    })
    .expect("seed project");
}

fn archive_project(db: &DeskDb, id: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET archived_at = '2026-12-09T00:00:00Z' WHERE id = ?1",
            [id],
        )?;
        Ok(())
    })
    .expect("archive project");
}

fn code_of(err: &DbError) -> &'static str {
    match err {
        DbError::Conflict { code, .. }
        | DbError::NotFound { code, .. }
        | DbError::InvalidInput { code, .. }
        | DbError::Forbidden { code, .. } => code,
        other => panic!("unexpected error: {other:?}"),
    }
}

fn new_binding(message: &str, request: &str, sha: &str) -> NewHomeTargetBinding {
    NewHomeTargetBinding {
        home_message_id: message.to_string(),
        request_id: request.to_string(),
        raw_sha256: sha.to_string(),
        target: None,
        candidates: Vec::new(),
    }
}

fn new_slice(slice_id: &str, request: &str, epoch: i64) -> NewPmSwarmSlice {
    NewPmSwarmSlice {
        slice_id: slice_id.to_string(),
        project_id: "proj-a".to_string(),
        mode: SliceMode::Single,
        provenance: SliceProvenance::User,
        declared_owned_paths_json: "[\"src/a.rs\"]".to_string(),
        plan_id: None,
        plan_sha: None,
        authorized_estop_epoch: epoch,
        request_id: request.to_string(),
        pinned_provider: "claude".to_string(),
        pinned_model: "model-x".to_string(),
        pinned_effort: Some("high".to_string()),
    }
}

fn approve_slice(db: &DeskDb, slice_id: &str) {
    db.transition_pm_swarm_slice(slice_id, SliceState::Draft, SliceState::Scoped)
        .expect("scope");
    db.transition_pm_swarm_slice(slice_id, SliceState::Scoped, SliceState::Approved)
        .expect("approve");
}

#[test]
fn schema_names_avoid_reserved_tokens() {
    let db = open_memory();
    let forbidden = [
        "abort",
        "cancel",
        "pause",
        "hold",
        "card_state",
        "approval_answer",
        "desired",
    ];
    let tables = ["pm_swarm_slices", "pm_swarm_notes", "home_target_bindings"];
    db.with_conn(|conn| {
        for table in tables {
            let mut names = vec![table.to_string()];
            let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
            let cols = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for col in cols {
                names.push(col?);
            }
            assert!(names.len() > 5, "table {table} must exist with columns");
            for name in names {
                for token in forbidden {
                    assert!(!name.contains(token), "{name} contains {token}");
                }
            }
        }
        Ok(())
    })
    .expect("inspect schema");
}

#[test]
fn pm_plan_decision_is_single_use_across_connections() {
    let path = temp_db_path("plan-race");
    let first = open_at(&path);
    let second = open_at(&path);
    first
        .create_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-1",
            "sha-1",
            "{\"steps\":[]}",
            vec![
                plan_slice(
                    "race-s1",
                    &af_desk_db::plan_slice_request_id("plan-1", "a", 0),
                ),
                plan_slice(
                    "race-s2",
                    &af_desk_db::plan_slice_request_id("plan-1", "b", 0),
                ),
            ],
        )
        .expect("create plan with slices");

    let barrier = Arc::new(Barrier::new(2));
    let spawn = |db: DeskDb| {
        let barrier = Arc::clone(&barrier);
        thread::spawn(move || {
            barrier.wait();
            db.decide_pm_batch("proj-a", "plan-1", "sha-1", true, |_, _| Ok(()))
        })
    };
    let results = [spawn(first), spawn(second)]
        .into_iter()
        .map(|h| h.join().expect("join"))
        .collect::<Vec<_>>();
    let oks = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(oks, 1);
    let err = results
        .iter()
        .find_map(|r| r.as_ref().err())
        .expect("loser");
    assert_eq!(code_of(err), "plan_already_consumed");
    let reopened = open_at(&path);
    let plan = reopened.get_pm_plan("plan-1").expect("get").expect("plan");
    assert!(plan.approved_at.is_some());
    assert!(plan.consumed_at.is_some());
    let slices = reopened.list_pm_plan_slices("proj-a", "plan-1").unwrap();
    assert_eq!(slices.len(), 2);
    assert!(slices.iter().all(|s| s.state == SliceState::Approved));
}

#[test]
fn home_binding_is_consumed_exactly_once_across_handles() {
    let path = temp_db_path("binding-race");
    let first = open_at(&path);
    let second = open_at(&path);
    seed_project(&first, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    let created = first
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), "2026-12-01T00:00:00Z".to_string())),
            ..new_binding("msg-1", "req-1", "hash-1")
        })
        .expect("create");
    assert_eq!(created.status, BindingStatus::Bound);

    let barrier = Arc::new(Barrier::new(2));
    let spawn = |db: DeskDb| {
        let barrier = Arc::clone(&barrier);
        let id = created.binding_id.clone();
        thread::spawn(move || {
            barrier.wait();
            db.consume_home_target_binding(&id, "hash-1")
        })
    };
    let results = [spawn(first), spawn(second)]
        .into_iter()
        .map(|h| h.join().expect("join"))
        .collect::<Vec<_>>();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let err = results
        .iter()
        .find_map(|r| r.as_ref().err())
        .expect("loser");
    assert_eq!(code_of(err), "binding_already_consumed");
    let winner = results
        .iter()
        .find_map(|r| r.as_ref().ok())
        .expect("winner");
    assert_eq!(winner.binding.status, BindingStatus::Consumed);
    assert_eq!(winner.binding.turn_count, 1);
    assert_eq!(winner.binding.wake_estop_epoch, Some(winner.estop_epoch));
}

#[test]
fn claim_slot_enforces_estop_epoch_and_single_attempt() {
    let db = open_memory();
    db.create_pm_swarm_slice(new_slice("slice-1", "req-1", 0))
        .expect("create");
    approve_slice(&db, "slice-1");

    db.set_estop(true).expect("estop on");
    let err = db.claim_pm_swarm_slice_slot("slice-1").expect_err("estop");
    assert_eq!(code_of(&err), "estop_active");
    let unchanged = db.get_pm_swarm_slice("slice-1").unwrap().unwrap();
    assert_eq!(unchanged.state, SliceState::Approved);
    assert!(!unchanged.start_attempted);

    db.set_estop(false).expect("estop off");
    let err = db.claim_pm_swarm_slice_slot("slice-1").expect_err("epoch");
    assert_eq!(code_of(&err), "estop_epoch_changed");
    let withdrawn = db.get_pm_swarm_slice("slice-1").unwrap().unwrap();
    assert_eq!(withdrawn.state, SliceState::Withdrawn);
    assert!(!withdrawn.start_attempted);

    let (_, _, epoch) = db.get_estop_state().expect("estop state");
    db.create_pm_swarm_slice(new_slice("slice-2", "req-2", epoch))
        .expect("create");
    approve_slice(&db, "slice-2");
    let claimed = db.claim_pm_swarm_slice_slot("slice-2").expect("claim");
    assert_eq!(claimed.state, SliceState::Submitting);
    assert!(claimed.start_attempted);
    let err = db.claim_pm_swarm_slice_slot("slice-2").expect_err("second");
    assert_eq!(code_of(&err), "slice_not_approved");

    let submitted = db
        .record_pm_swarm_slice_run("slice-2", "run-9")
        .expect("record run");
    assert_eq!(submitted.state, SliceState::Submitted);
    assert_eq!(submitted.af_run_id.as_deref(), Some("run-9"));

    db.create_pm_swarm_slice(new_slice("slice-3", "req-3", epoch))
        .expect("create");
    approve_slice(&db, "slice-3");
    db.claim_pm_swarm_slice_slot("slice-3").expect("claim");
    let err = db
        .transition_pm_swarm_slice("slice-3", SliceState::Submitting, SliceState::Submitted)
        .expect_err("submitted only via recorded run");
    assert_eq!(code_of(&err), "invalid_slice_transition");
}

#[test]
fn slice_transitions_follow_allowed_edges() {
    let db = open_memory();
    db.create_pm_swarm_slice(new_slice("slice-1", "req-1", 0))
        .expect("create");
    let err = db
        .transition_pm_swarm_slice("slice-1", SliceState::Draft, SliceState::Approved)
        .expect_err("skip edge");
    assert_eq!(code_of(&err), "invalid_slice_transition");
    let err = db
        .transition_pm_swarm_slice("slice-1", SliceState::Scoped, SliceState::Approved)
        .expect_err("stale from");
    assert_eq!(code_of(&err), "slice_state_changed");
    let err = db
        .create_pm_swarm_slice(new_slice("slice-3", "req-1", 0))
        .expect_err("reused request id");
    assert_eq!(code_of(&err), "request_id_reused");
    assert_eq!(db.list_pm_swarm_slices("proj-a").unwrap().len(), 1);
}

#[test]
fn consumed_batch_recovery_releases_only_unstarted_leases() {
    let db = open_memory();
    db.create_pm_plan("proj-a", "plan-a", "sha", "{}").unwrap();
    for id in ["first", "second"] {
        let mut slice = new_slice(id, id, 0);
        slice.plan_id = Some("plan-a".into());
        slice.plan_sha = Some("sha".into());
        slice.mode = SliceMode::Plan;
        db.create_pm_swarm_slice(slice).unwrap();
        db.transition_pm_swarm_slice(id, SliceState::Draft, SliceState::Scoped)
            .unwrap();
    }
    db.decide_pm_batch("proj-a", "plan-a", "sha", true, |_, _| Ok(()))
        .unwrap();
    db.claim_pm_swarm_slice_slot("first").unwrap();
    let changed = db.recover_pm_swarm_slices_on_restart().unwrap();
    assert_eq!(changed[0].state, SliceState::Unknown);
    assert_eq!(changed[1].state, SliceState::Withdrawn);
    assert!(!changed[1].start_attempted);
    assert!(db.recover_pm_swarm_slices_on_restart().unwrap().is_empty());
}

#[test]
fn restart_recovery_marks_in_flight_submissions_unknown() {
    let db = open_memory();
    db.create_pm_swarm_slice(new_slice("slice-sub", "req-1", 0))
        .expect("create");
    db.create_pm_swarm_slice(new_slice("slice-appr", "req-2", 0))
        .expect("create");
    approve_slice(&db, "slice-sub");
    approve_slice(&db, "slice-appr");
    db.claim_pm_swarm_slice_slot("slice-sub").expect("claim");

    let changed = db.recover_pm_swarm_slices_on_restart().expect("recover");
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].slice_id, "slice-sub");
    assert_eq!(changed[0].state, SliceState::Unknown);
    let approved = db.get_pm_swarm_slice("slice-appr").unwrap().unwrap();
    assert_eq!(approved.state, SliceState::Approved);
    assert!(db.recover_pm_swarm_slices_on_restart().unwrap().is_empty());
}

#[test]
fn binding_rejected_after_target_archived_and_hash_checked() {
    let db = open_memory();
    seed_project(&db, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    let epoch = db.project_target_epoch("proj-a").unwrap().expect("epoch");
    let stale = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), "other".to_string())),
            ..new_binding("msg-0", "req-0", "hash")
        })
        .expect_err("stale epoch at create");
    assert_eq!(code_of(&stale), "target_epoch_mismatch");

    let bound = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), epoch.clone())),
            ..new_binding("msg-1", "req-1", "hash-1")
        })
        .expect("create");
    let again = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), epoch.clone())),
            ..new_binding("msg-1", "req-1", "hash-1")
        })
        .expect("idempotent");
    assert_eq!(again, bound);
    let err = db
        .create_home_target_binding(new_binding("msg-1", "req-1", "hash-other"))
        .expect_err("same request different hash");
    assert_eq!(code_of(&err), "request_id_reused");
    let err = db
        .create_home_target_binding(new_binding("msg-1", "req-2", "hash-1"))
        .expect_err("same message different request");
    assert_eq!(code_of(&err), "home_message_already_bound");

    let err = db
        .consume_home_target_binding(&bound.binding_id, "wrong")
        .expect_err("hash");
    assert_eq!(code_of(&err), "raw_sha256_mismatch");
    assert_eq!(
        db.get_home_target_binding(&bound.binding_id)
            .unwrap()
            .unwrap()
            .status,
        BindingStatus::Bound
    );

    db.set_estop(true).expect("estop on");
    let err = db
        .consume_home_target_binding(&bound.binding_id, "hash-1")
        .expect_err("estop");
    assert_eq!(code_of(&err), "estop_active");
    db.set_estop(false).expect("estop off");

    archive_project(&db, "proj-a");
    let err = db
        .consume_home_target_binding(&bound.binding_id, "hash-1")
        .expect_err("archived");
    assert_eq!(code_of(&err), "target_epoch_mismatch");
    let stored = db
        .get_home_target_binding(&bound.binding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, BindingStatus::Rejected);
    let err = db
        .consume_home_target_binding(&bound.binding_id, "hash-1")
        .expect_err("rejected");
    assert_eq!(code_of(&err), "binding_not_bound");
}

#[test]
fn pending_binding_confirmation_flow() {
    let db = open_memory();
    seed_project(&db, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    seed_project(&db, "proj-b", "Beta", "2026-12-02T00:00:00Z");
    let pending = db
        .create_home_target_binding(NewHomeTargetBinding {
            candidates: vec!["proj-a".to_string()],
            ..new_binding("msg-1", "req-1", "hash-1")
        })
        .expect("create pending");
    assert_eq!(pending.status, BindingStatus::PendingConfirmation);
    assert_eq!(pending.candidates, vec!["proj-a".to_string()]);

    let err = db
        .confirm_home_target_binding(&pending.binding_id, "proj-b", "2026-12-02T00:00:00Z")
        .expect_err("not a candidate");
    assert_eq!(code_of(&err), "target_not_candidate");
    let err = db
        .confirm_home_target_binding(&pending.binding_id, "proj-a", "wrong-epoch")
        .expect_err("epoch");
    assert_eq!(code_of(&err), "target_epoch_mismatch");
    assert_eq!(
        db.get_home_target_binding(&pending.binding_id)
            .unwrap()
            .unwrap()
            .status,
        BindingStatus::PendingConfirmation
    );

    let bound = db
        .confirm_home_target_binding(&pending.binding_id, "proj-a", "2026-12-01T00:00:00Z")
        .expect("confirm");
    assert_eq!(bound.status, BindingStatus::Bound);
    assert_eq!(bound.target_project_id.as_deref(), Some("proj-a"));
    let again = db
        .confirm_home_target_binding(&pending.binding_id, "proj-a", "2026-12-01T00:00:00Z")
        .expect("idempotent re-confirm");
    assert_eq!(again.binding_id, bound.binding_id);
    assert_eq!(again.status, BindingStatus::Bound);
    let err = db
        .confirm_home_target_binding(&pending.binding_id, "proj-a", "wrong-epoch")
        .expect_err("bound to another epoch");
    assert_eq!(code_of(&err), "binding_not_pending");
    let err = db
        .confirm_home_target_binding("missing", "proj-a", "2026-12-01T00:00:00Z")
        .expect_err("missing");
    assert_eq!(code_of(&err), "binding_not_found");
}

#[test]
fn find_active_projects_matches_name_or_slug_case_insensitively() {
    let db = open_memory();
    seed_project(&db, "proj-b", "Alpha", "2026-12-01T00:00:00Z");
    seed_project(&db, "proj-a", "alpha", "2026-12-01T00:00:00Z");
    seed_project(&db, "proj-z", "Zed", "2026-12-01T00:00:00Z");
    archive_project(&db, "proj-z");
    let hits = db.find_active_projects_by_name("  ALPHA ").unwrap();
    let ids: Vec<&str> = hits.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["proj-a", "proj-b"]);
    assert!(db.find_active_projects_by_name("zed").unwrap().is_empty());
    assert_eq!(db.find_active_projects_by_name("proj-a").unwrap().len(), 1);
    assert!(db.project_target_epoch("proj-z").unwrap().is_none());
}

#[test]
fn reserve_turn_caps_at_max() {
    let db = open_memory();
    seed_project(&db, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    let epoch = db.project_target_epoch("proj-a").unwrap().unwrap();
    let bound = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), epoch)),
            ..new_binding("msg-1", "req-1", "hash-1")
        })
        .unwrap();
    let err = db
        .reserve_home_binding_turn(&bound.binding_id, 3)
        .expect_err("not consumed");
    assert_eq!(code_of(&err), "binding_not_consumed");
    db.consume_home_target_binding(&bound.binding_id, "hash-1")
        .unwrap();
    assert_eq!(
        db.reserve_home_binding_turn(&bound.binding_id, 3).unwrap(),
        2
    );
    assert_eq!(
        db.reserve_home_binding_turn(&bound.binding_id, 3).unwrap(),
        3
    );
    let err = db
        .reserve_home_binding_turn(&bound.binding_id, 3)
        .expect_err("cap");
    assert_eq!(code_of(&err), "turn_budget_exhausted");
    assert_eq!(
        db.get_home_target_binding(&bound.binding_id)
            .unwrap()
            .unwrap()
            .turn_count,
        3
    );
}

#[test]
fn role_scoped_project_reads_honor_allowed_set() {
    use std::collections::BTreeSet;
    let db = open_memory();
    seed_project(&db, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    seed_project(&db, "proj-b", "Beta", "2026-12-01T00:00:00Z");
    archive_project(&db, "proj-b");
    let allowed: BTreeSet<String> = ["proj-a", "proj-b"].map(String::from).into();
    assert!(
        db.check_role_project_readable(&allowed, "proj-a")
            .unwrap()
            .is_some()
    );
    assert!(
        db.check_role_project_readable(&allowed, "proj-b")
            .unwrap()
            .is_none()
    );
    assert!(
        db.check_role_project_readable(&allowed, "proj-c")
            .unwrap()
            .is_none()
    );
    let outcome = db.get_latest_project_qa_brief("proj-a").unwrap();
    assert_eq!(outcome.access, af_desk_db::ProjectQaReadAccess::Allowed);
    assert!(outcome.brief.is_none());
    assert!(
        db.list_project_open_inbox_items("proj-a", 5)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn confirm_is_refused_during_estop_and_stays_pending() {
    let db = open_memory();
    seed_project(&db, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    let epoch = db.project_target_epoch("proj-a").unwrap().expect("epoch");
    let pending = db
        .create_home_target_binding(new_binding("msg-1", "req-1", "hash"))
        .expect("pending");
    db.set_estop(true).expect("estop on");
    let err = db
        .confirm_home_target_binding(&pending.binding_id, "proj-a", &epoch)
        .expect_err("estop");
    assert_eq!(code_of(&err), "estop_active");
    let still = db
        .get_home_target_binding(&pending.binding_id)
        .unwrap()
        .expect("binding");
    assert_eq!(still.status, BindingStatus::PendingConfirmation);
    db.set_estop(false).expect("estop off");
    let bound = db
        .confirm_home_target_binding(&pending.binding_id, "proj-a", &epoch)
        .expect("confirm after release");
    assert_eq!(bound.status, BindingStatus::Bound);
}

#[test]
fn request_id_replay_must_keep_the_same_target() {
    let db = open_memory();
    seed_project(&db, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    seed_project(&db, "proj-b", "Beta", "2026-12-02T00:00:00Z");
    let epoch_a = db.project_target_epoch("proj-a").unwrap().expect("a");
    let epoch_b = db.project_target_epoch("proj-b").unwrap().expect("b");
    let first = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), epoch_a.clone())),
            ..new_binding("msg-1", "req-1", "hash")
        })
        .expect("bind a");
    let err = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-b".to_string(), epoch_b)),
            ..new_binding("msg-1", "req-1", "hash")
        })
        .expect_err("retarget");
    assert_eq!(code_of(&err), "request_id_reused");
    let replay = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), epoch_a)),
            ..new_binding("msg-1", "req-1", "hash")
        })
        .expect("same target replay");
    assert_eq!(replay.binding_id, first.binding_id);
    let err = db
        .create_home_target_binding(new_binding("msg-1", "req-1", "hash"))
        .expect_err("targetless replay of a bound binding");
    assert_eq!(code_of(&err), "request_id_reused");
}

#[test]
fn guarded_role_turn_append_checks_estop_epoch_and_consumes_binding_in_one_tx() {
    let db = open_memory();
    seed_project(&db, "proj-a", "Alpha", "2026-12-01T00:00:00Z");
    let epoch = db.project_target_epoch("proj-a").unwrap().expect("epoch");
    let binding = db
        .create_home_target_binding(NewHomeTargetBinding {
            target: Some(("proj-a".to_string(), epoch)),
            ..new_binding("msg-1", "req-1", "hash")
        })
        .expect("bound");
    let (pm, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "pm", "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("pm session");
    let (worker, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("worker session");
    let body = json!({ "text": "do it" });
    let (_, _, e0) = db.get_estop_state().expect("state");
    let stale = RoleTurnGuard {
        home_relay: None,
        estop_epoch: e0 + 1,
        binding: Some((binding.binding_id.clone(), "hash".to_string())),
    };
    let err = db
        .append_session_turn_guarded(
            &pm.id,
            "messages",
            &body,
            (None, &TurnEffortPatch::Unchanged),
            Some(&stale),
            TurnOrigin::Host,
        )
        .expect_err("stale epoch");
    assert_eq!(code_of(&err), "estop_epoch_changed");
    let unchanged = db
        .get_home_target_binding(&binding.binding_id)
        .unwrap()
        .expect("binding");
    assert_eq!(unchanged.status, BindingStatus::Bound);
    assert!(db.list_turns(&pm.id).expect("turns").is_empty());

    db.set_estop(true).expect("estop on");
    let err = db
        .append_session_turn_message(&pm.id, "respond", &body, TurnOrigin::Host)
        .expect_err("role turn during estop");
    assert_eq!(code_of(&err), "estop_active");
    db.append_session_turn_message(&pm.id, "interrupt", &json!({}), TurnOrigin::Host)
        .expect("control during estop");
    db.append_session_turn_message(&worker.id, "messages", &body, TurnOrigin::Host)
        .expect("worker turn is not a role wake");
    db.set_estop(false).expect("estop off");

    let (_, _, e1) = db.get_estop_state().expect("state");
    let guard = RoleTurnGuard {
        home_relay: None,
        estop_epoch: e1,
        binding: Some((binding.binding_id.clone(), "hash".to_string())),
    };
    db.append_session_turn_guarded(
        &pm.id,
        "messages",
        &body,
        (None, &TurnEffortPatch::Unchanged),
        Some(&guard),
        TurnOrigin::Host,
    )
    .expect("guarded delivery");
    let consumed = db
        .get_home_target_binding(&binding.binding_id)
        .unwrap()
        .expect("binding");
    assert_eq!(consumed.status, BindingStatus::Consumed);
    assert_eq!(consumed.wake_estop_epoch, Some(e1));
    let err = db
        .append_session_turn_guarded(
            &pm.id,
            "messages",
            &body,
            (None, &TurnEffortPatch::Unchanged),
            Some(&guard),
            TurnOrigin::Host,
        )
        .expect_err("replay");
    assert_eq!(code_of(&err), "binding_already_consumed");
    assert_eq!(
        db.list_role_session_ids().expect("ids"),
        vec![pm.id.clone()]
    );
}

#[test]
fn user_turn_slot_admits_exactly_one_single_slice_across_handles() {
    let path = temp_db_path("turn-slot-race");
    let first = open_at(&path);
    let second = open_at(&path);
    for (slice, request) in [("slice-a", "req-a"), ("slice-b", "req-b")] {
        first
            .create_pm_swarm_slice(new_slice(slice, request, 0))
            .expect("create");
        approve_slice(&first, slice);
    }
    let barrier = Arc::new(Barrier::new(2));
    let spawn = |db: DeskDb, slice: &'static str| {
        let barrier = Arc::clone(&barrier);
        thread::spawn(move || {
            barrier.wait();
            db.claim_pm_swarm_single_slice_slot(slice, "turn-1")
        })
    };
    let results = [spawn(first, "slice-a"), spawn(second, "slice-b")]
        .into_iter()
        .map(|h| h.join().expect("join"))
        .collect::<Vec<_>>();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let loser = results
        .iter()
        .find_map(|r| r.as_ref().err())
        .expect("loser");
    assert_eq!(code_of(loser), "stage4_approval_required");

    let db = open_at(&path);
    assert_eq!(db.count_pm_user_turn_slots("turn-1").unwrap(), 1);
    let states = db
        .list_pm_swarm_slices("proj-a")
        .unwrap()
        .into_iter()
        .map(|s| (s.state, s.start_attempted))
        .collect::<Vec<_>>();
    assert!(states.contains(&(SliceState::Submitting, true)));
    assert!(states.contains(&(SliceState::Approved, false)));
}

#[test]
fn user_turn_slot_is_not_consumed_by_refused_claims_and_is_per_turn() {
    let db = open_memory();
    db.create_pm_swarm_slice(new_slice("slice-1", "req-1", 0))
        .expect("create");
    approve_slice(&db, "slice-1");
    db.set_estop(true).expect("estop on");
    let err = db
        .claim_pm_swarm_single_slice_slot("slice-1", "turn-1")
        .expect_err("estop");
    assert_eq!(code_of(&err), "estop_active");
    assert_eq!(db.count_pm_user_turn_slots("turn-1").unwrap(), 0);
    db.set_estop(false).expect("estop off");
    let err = db
        .claim_pm_swarm_single_slice_slot("slice-1", "turn-1")
        .expect_err("epoch");
    assert_eq!(code_of(&err), "estop_epoch_changed");
    assert_eq!(db.count_pm_user_turn_slots("turn-1").unwrap(), 0);

    let (_, _, epoch) = db.get_estop_state().expect("estop state");
    for (slice, request, turn) in [
        ("slice-2", "req-2", "turn-1"),
        ("slice-3", "req-3", "turn-2"),
    ] {
        db.create_pm_swarm_slice(new_slice(slice, request, epoch))
            .expect("create");
        approve_slice(&db, slice);
        db.claim_pm_swarm_single_slice_slot(slice, turn)
            .expect("claim per turn");
    }
    db.create_pm_swarm_slice(new_slice("slice-4", "req-4", epoch))
        .expect("create");
    approve_slice(&db, "slice-4");
    let err = db
        .claim_pm_swarm_single_slice_slot("slice-4", "turn-2")
        .expect_err("same turn");
    assert_eq!(code_of(&err), "stage4_approval_required");
    assert!(
        err.to_string().contains("slice-3") && err.to_string().contains("proj-a"),
        "expected existing slot slice/project in error, got: {err}"
    );
    assert_eq!(
        db.get_pm_swarm_slice("slice-4").unwrap().unwrap().state,
        SliceState::Approved
    );
}

#[test]
fn user_turn_slot_rejects_plan_mode_slices() {
    let db = open_memory();
    let mut plan_slice = new_slice("slice-1", "req-1", 0);
    plan_slice.mode = SliceMode::Plan;
    db.create_pm_swarm_slice(plan_slice).expect("create");
    approve_slice(&db, "slice-1");
    let err = db
        .claim_pm_swarm_single_slice_slot("slice-1", "turn-1")
        .expect_err("plan mode");
    assert_eq!(code_of(&err), "slice_not_single");
    assert_eq!(db.count_pm_user_turn_slots("turn-1").unwrap(), 0);
}

#[test]
fn recheck_estop_epoch_refuses_flip_between_claim_and_start() {
    let db = open_memory();
    let (_, _, epoch) = db.get_estop_state().expect("estop state");
    db.recheck_estop_epoch(epoch).expect("unchanged");
    db.set_estop(true).expect("estop on");
    let err = db.recheck_estop_epoch(epoch).expect_err("active");
    assert_eq!(code_of(&err), "estop_active");
    db.set_estop(false).expect("estop off");
    let err = db.recheck_estop_epoch(epoch).expect_err("epoch moved");
    assert_eq!(code_of(&err), "estop_epoch_changed");
    let (_, _, moved) = db.get_estop_state().expect("estop state");
    db.recheck_estop_epoch(moved).expect("fresh epoch");
}

#[test]
fn slice_lookup_by_request_id_and_notes_roundtrip() {
    let db = open_memory();
    assert!(
        db.get_pm_swarm_slice_by_request_id("req-1")
            .unwrap()
            .is_none()
    );
    db.create_pm_swarm_slice(new_slice("slice-1", "req-1", 0))
        .expect("create");
    let found = db
        .get_pm_swarm_slice_by_request_id("req-1")
        .unwrap()
        .expect("found");
    assert_eq!(found.slice_id, "slice-1");

    let err = db
        .create_pm_swarm_note("proj-a", "not json")
        .expect_err("invalid body");
    assert_eq!(code_of(&err), "invalid_note_body");
    db.create_pm_swarm_note("proj-a", "{\"event\":\"one\"}")
        .expect("note one");
    db.create_pm_swarm_note("proj-a", "{\"event\":\"two\"}")
        .expect("note two");
    db.create_pm_plan("proj-a", "plan-1", "sha-1", "{}")
        .expect("plan");
    let notes = db.list_pm_swarm_notes("proj-a").expect("list");
    let bodies = notes
        .iter()
        .map(|n| n.body_json.as_str())
        .collect::<Vec<_>>();
    assert_eq!(bodies, ["{\"event\":\"one\"}", "{\"event\":\"two\"}"]);
    assert!(db.list_pm_swarm_notes("proj-b").unwrap().is_empty());
}

fn plan_slice(slice_id: &str, request: &str) -> NewPmSwarmSlice {
    NewPmSwarmSlice {
        mode: SliceMode::Plan,
        plan_id: Some("plan-1".to_string()),
        plan_sha: Some("sha-1".to_string()),
        ..new_slice(slice_id, request, 0)
    }
}

#[test]
fn plan_with_scoped_slices_is_all_or_nothing() {
    let db = open_memory();
    let err = db
        .create_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-1",
            "sha-1",
            "{}",
            vec![plan_slice("s1", "plan-1:a"), plan_slice("s2", "plan-1:a")],
        )
        .expect_err("duplicate request id");
    assert_eq!(code_of(&err), "request_id_reused");
    assert!(db.get_pm_plan("plan-1").unwrap().is_none());
    assert!(db.get_pm_swarm_slice("s1").unwrap().is_none());
    assert!(db.list_pm_swarm_slices("proj-a").unwrap().is_empty());

    let created = db
        .create_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-1",
            "sha-1",
            "{}",
            vec![plan_slice("s1", "plan-1:a"), plan_slice("s2", "plan-1:b")],
        )
        .expect("create");
    assert_eq!(created.len(), 2);
    assert!(
        created
            .iter()
            .all(|slice| slice.state == SliceState::Scoped)
    );
    assert!(db.get_pm_plan("plan-1").unwrap().is_some());
}

#[test]
fn home_relay_count_uses_numeric_turns_and_an_exact_turn_id() {
    let db = open_memory();
    db.with_conn(|conn| {
        for (turn_id, turn_no) in [("home_%", 2), ("home_%", 9), ("home_%", 10), ("home_%", 11), ("home_%:2", 2), ("home_X", 2)] {
            conn.execute(
                "INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, created_at, updated_at) VALUES (?1, 'project', 'note', ?2, 'now', 'now')",
                rusqlite::params![format!("home-relay:{turn_id}:{turn_no}"), json!({"turnNo": turn_no}).to_string()],
            )?;
        }
        Ok(())
    }).unwrap();
    assert_eq!(db.home_relay_count("home_%", 1).unwrap(), 0);
    assert_eq!(db.home_relay_count("home_%", 10).unwrap(), 3);
    assert_eq!(db.home_relay_count("home_%", 11).unwrap(), 4);
}

#[test]
fn c53_prepare_batch_retry_cas_blocks_concurrent_duplicate_and_rejected_batch() {
    assert_eq!(
        af_desk_db::slice_ref_for_plan("plan-1", "plan-1:a"),
        Some("a")
    );
    assert_eq!(
        af_desk_db::slice_ref_for_plan("plan-1", "plan-1:a:retry-1"),
        Some("a:retry-1")
    );
    assert_eq!(
        af_desk_db::slice_ref_for_plan(
            "plan-1",
            &af_desk_db::plan_slice_request_id("plan-1", "a", 0)
        ),
        Some("a")
    );
    assert_eq!(
        af_desk_db::slice_ref_for_plan(
            "plan-1",
            &af_desk_db::plan_slice_request_id("plan-1", "a:retry-1", 0)
        ),
        Some("a:retry-1")
    );
    assert_eq!(
        af_desk_db::slice_attempt_for_plan(
            "plan-1",
            &af_desk_db::plan_slice_request_id("plan-1", "step:two", 3)
        ),
        Some(("step:two", 3))
    );
    assert_eq!(
        af_desk_db::slice_attempt_for_plan(
            "plan-1",
            &af_desk_db::plan_slice_request_id("plan-1", "attempt-0:x", 1)
        ),
        Some(("attempt-0:x", 1))
    );
    assert_eq!(af_desk_db::slice_ref_for_plan("plan-1", "plan-2:a"), None);

    let db = open_memory();
    db.create_pm_plan_with_scoped_slices(
        "proj-a",
        "plan-rej",
        "sha-rej",
        "{}",
        vec![
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-rej".to_string()),
                plan_sha: Some("sha-rej".to_string()),
                ..new_slice(
                    "sr-1",
                    &af_desk_db::plan_slice_request_id("plan-rej", "a", 0),
                    0,
                )
            },
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-rej".to_string()),
                plan_sha: Some("sha-rej".to_string()),
                ..new_slice(
                    "sr-2",
                    &af_desk_db::plan_slice_request_id("plan-rej", "b", 0),
                    0,
                )
            },
        ],
    )
    .expect("create rejected plan");
    db.decide_pm_batch("proj-a", "plan-rej", "sha-rej", false, |_, _| Ok(()))
        .expect("reject batch");
    let err = db
        .prepare_pm_batch_retry(
            "proj-a",
            "plan-rej",
            "sha-rej",
            &[("b".to_string(), "sr-2".to_string())],
            vec![NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-rej".to_string()),
                plan_sha: Some("sha-rej".to_string()),
                ..new_slice(
                    "sr-2-r1",
                    &af_desk_db::plan_slice_request_id("plan-rej", "b", 1),
                    0,
                )
            }],
            |_, _| Ok(()),
        )
        .expect_err("rejected batch cannot retry");
    assert_eq!(code_of(&err), "batch_rejected");

    let path = temp_db_path("retry-cas");
    let first = open_at(&path);
    let second = open_at(&path);
    first
        .create_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-1",
            "sha-1",
            "{}",
            vec![
                plan_slice("s1", &af_desk_db::plan_slice_request_id("plan-1", "a", 0)),
                plan_slice("s2", &af_desk_db::plan_slice_request_id("plan-1", "b", 0)),
            ],
        )
        .expect("create plan");
    first
        .decide_pm_batch("proj-a", "plan-1", "sha-1", true, |_, _| Ok(()))
        .expect("approve");
    first.claim_pm_swarm_slice_slot("s1").expect("claim s1");
    first
        .record_pm_swarm_slice_run("s1", "run-1")
        .expect("record run-1");
    let obs = first
        .record_pm_swarm_slice_model_observation("s1", "match")
        .expect("record observation");
    assert_eq!(obs.model_observation_status, "match");
    first
        .transition_pm_swarm_slice("s2", SliceState::Approved, SliceState::Withdrawn)
        .expect("withdraw s2");

    let retry_req_id = af_desk_db::plan_slice_request_id("plan-1", "b", 1);
    let barrier = Arc::new(Barrier::new(2));
    let spawn = |handle: DeskDb, new_id: &'static str, req_id: String| {
        let barrier = Arc::clone(&barrier);
        thread::spawn(move || {
            barrier.wait();
            handle.prepare_pm_batch_retry(
                "proj-a",
                "plan-1",
                "sha-1",
                &[("b".to_string(), "s2".to_string())],
                vec![plan_slice(new_id, &req_id)],
                |_, _| Ok(()),
            )
        })
    };
    let results = [
        spawn(first, "s2-retry-1", retry_req_id.clone()),
        spawn(second, "s2-retry-2", retry_req_id.clone()),
    ]
    .into_iter()
    .map(|h| h.join().expect("join"))
    .collect::<Vec<_>>();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let loser = results
        .iter()
        .find_map(|r| r.as_ref().err())
        .expect("loser");
    assert_eq!(code_of(loser), "retry_already_in_progress");

    let reopened = open_at(&path);
    let all = reopened.list_pm_plan_slices("proj-a", "plan-1").unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[2].state, SliceState::Approved);
    assert_eq!(all[2].request_id, retry_req_id);
}

#[test]
fn c53_retry_suffix_slice_ref_stays_distinct_from_base_ref() {
    let db = open_memory();
    db.create_pm_plan_with_scoped_slices(
        "proj-a",
        "plan-collide",
        "sha-collide",
        "{}",
        vec![
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-collide".to_string()),
                plan_sha: Some("sha-collide".to_string()),
                ..new_slice(
                    "sa-0",
                    &af_desk_db::plan_slice_request_id("plan-collide", "a", 0),
                    0,
                )
            },
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-collide".to_string()),
                plan_sha: Some("sha-collide".to_string()),
                ..new_slice(
                    "sa-r1-0",
                    &af_desk_db::plan_slice_request_id("plan-collide", "a:retry-1", 0),
                    0,
                )
            },
        ],
    )
    .expect("create plan");
    db.decide_pm_batch("proj-a", "plan-collide", "sha-collide", true, |_, _| Ok(()))
        .expect("approve");
    let retried = db
        .prepare_pm_batch_retry(
            "proj-a",
            "plan-collide",
            "sha-collide",
            &[("a".to_string(), "sa-0".to_string())],
            vec![NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-collide".to_string()),
                plan_sha: Some("sha-collide".to_string()),
                ..new_slice(
                    "sa-1",
                    &af_desk_db::plan_slice_request_id("plan-collide", "a", 1),
                    0,
                )
            }],
            |_, _| Ok(()),
        )
        .expect("retry only a");
    assert_eq!(retried.len(), 1);
    assert_eq!(
        af_desk_db::slice_attempt_for_plan("plan-collide", &retried[0].request_id),
        Some(("a", 1))
    );
    let listed = db.list_pm_plan_slices("proj-a", "plan-collide").unwrap();
    assert_eq!(listed.len(), 3);
    assert_eq!(
        af_desk_db::slice_attempt_for_plan("plan-collide", &listed[1].request_id),
        Some(("a:retry-1", 0))
    );
}

#[test]
fn c21_list_pm_batches_and_revise_plan_with_scoped_slices_cas() {
    let db = open_memory();
    let p1_slices = vec![
        NewPmSwarmSlice {
            mode: SliceMode::Plan,
            plan_id: Some("plan-rev".to_string()),
            plan_sha: Some("sha-v1".to_string()),
            ..new_slice(
                "rev-a-1",
                &af_desk_db::plan_slice_request_id("plan-rev", "a", 0),
                0,
            )
        },
        NewPmSwarmSlice {
            mode: SliceMode::Plan,
            plan_id: Some("plan-rev".to_string()),
            plan_sha: Some("sha-v1".to_string()),
            ..new_slice(
                "rev-b-1",
                &af_desk_db::plan_slice_request_id("plan-rev", "b", 0),
                0,
            )
        },
    ];
    db.create_pm_plan_with_scoped_slices("proj-a", "plan-rev", "sha-v1", "{\"v\":1}", p1_slices)
        .expect("create plan-rev");

    let one_err = db
        .revise_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-rev",
            Some("sha-v1"),
            "sha-v2-bad",
            "{\"v\":2}",
            vec![NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-rev".to_string()),
                plan_sha: Some("sha-v2-bad".to_string()),
                ..new_slice(
                    "rev-only-one",
                    &af_desk_db::plan_slice_request_id("plan-rev", "a", 0),
                    0,
                )
            }],
        )
        .expect_err("revision with < 2 slices must fail");
    assert_eq!(code_of(&one_err), "batch_not_proposed");

    let stale_err = db
        .revise_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-rev",
            Some("sha-stale"),
            "sha-v2",
            "{\"v\":2}",
            vec![
                NewPmSwarmSlice {
                    mode: SliceMode::Plan,
                    plan_id: Some("plan-rev".to_string()),
                    plan_sha: Some("sha-v2".to_string()),
                    ..new_slice(
                        "rev-a-2",
                        &af_desk_db::plan_slice_request_id("plan-rev", "a", 0),
                        0,
                    )
                },
                NewPmSwarmSlice {
                    mode: SliceMode::Plan,
                    plan_id: Some("plan-rev".to_string()),
                    plan_sha: Some("sha-v2".to_string()),
                    ..new_slice(
                        "rev-c-2",
                        &af_desk_db::plan_slice_request_id("plan-rev", "c", 0),
                        0,
                    )
                },
            ],
        )
        .expect_err("stale expected sha must fail");
    assert_eq!(code_of(&stale_err), "plan_sha_mismatch");

    let (revised_plan, revised_slices) = db
        .revise_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-rev",
            Some("sha-v1"),
            "sha-v2",
            "{\"v\":2}",
            vec![
                NewPmSwarmSlice {
                    mode: SliceMode::Plan,
                    plan_id: Some("plan-rev".to_string()),
                    plan_sha: Some("sha-v2".to_string()),
                    ..new_slice(
                        "rev-a-2",
                        &af_desk_db::plan_slice_request_id("plan-rev", "a", 0),
                        0,
                    )
                },
                NewPmSwarmSlice {
                    mode: SliceMode::Plan,
                    plan_id: Some("plan-rev".to_string()),
                    plan_sha: Some("sha-v2".to_string()),
                    ..new_slice(
                        "rev-c-2",
                        &af_desk_db::plan_slice_request_id("plan-rev", "c", 0),
                        0,
                    )
                },
            ],
        )
        .expect("revise plan-rev");
    assert_eq!(revised_plan.plan_sha, "sha-v2");
    assert_eq!(revised_slices.len(), 2);
    assert!(revised_slices.iter().all(|s| s.state == SliceState::Scoped));

    let old_approve = db
        .decide_pm_batch("proj-a", "plan-rev", "sha-v1", true, |_, _| Ok(()))
        .expect_err("old plan_sha approve must fail");
    assert_eq!(code_of(&old_approve), "plan_sha_mismatch");

    let approved = db
        .decide_pm_batch("proj-a", "plan-rev", "sha-v2", true, |_, _| Ok(()))
        .expect("latest plan_sha approve must succeed");
    assert_eq!(approved.len(), 2);

    let after_consumed = db
        .revise_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-rev",
            Some("sha-v2"),
            "sha-v3",
            "{\"v\":3}",
            vec![
                NewPmSwarmSlice {
                    mode: SliceMode::Plan,
                    plan_id: Some("plan-rev".to_string()),
                    plan_sha: Some("sha-v3".to_string()),
                    ..new_slice(
                        "rev-a-3",
                        &af_desk_db::plan_slice_request_id("plan-rev", "a", 0),
                        0,
                    )
                },
                NewPmSwarmSlice {
                    mode: SliceMode::Plan,
                    plan_id: Some("plan-rev".to_string()),
                    plan_sha: Some("sha-v3".to_string()),
                    ..new_slice(
                        "rev-c-3",
                        &af_desk_db::plan_slice_request_id("plan-rev", "c", 0),
                        0,
                    )
                },
            ],
        )
        .expect_err("consumed plan cannot be revised");
    assert_eq!(code_of(&after_consumed), "plan_already_consumed");

    assert!(db.proposed_pm_batches("proj-a").unwrap().is_empty());
    let all_batches = db.list_pm_batches("proj-a", 50).unwrap();
    assert_eq!(all_batches.len(), 1);
    assert_eq!(all_batches[0].plan_id, "plan-rev");
    assert!(all_batches[0].approved_at.is_some());
}

#[test]
fn pm_plan_decision_rolls_back_when_slice_transition_fails() {
    let db = open_memory();
    db.create_pm_plan_with_scoped_slices(
        "proj-a",
        "plan-rb",
        "sha-rb",
        "{}",
        vec![
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-rb".to_string()),
                plan_sha: Some("sha-rb".to_string()),
                ..new_slice(
                    "rb-1",
                    &af_desk_db::plan_slice_request_id("plan-rb", "a", 0),
                    0,
                )
            },
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-rb".to_string()),
                plan_sha: Some("sha-rb".to_string()),
                ..new_slice(
                    "rb-2",
                    &af_desk_db::plan_slice_request_id("plan-rb", "b", 0),
                    0,
                )
            },
        ],
    )
    .expect("create plan");
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_rb_2 BEFORE UPDATE ON pm_swarm_slices \
             WHEN NEW.slice_id = 'rb-2' AND NEW.state = 'approved' \
             BEGIN SELECT RAISE(ABORT, 'forced slice failure'); END;",
        )?;
        Ok(())
    })
    .expect("install trigger");

    let err = db
        .decide_pm_batch("proj-a", "plan-rb", "sha-rb", true, |_, _| Ok(()))
        .expect_err("slice transition failure must abort decision");
    assert!(err.to_string().contains("forced slice failure"));

    let plan = db.get_pm_plan("plan-rb").unwrap().unwrap();
    assert!(plan.approved_at.is_none());
    assert!(plan.approved_estop_epoch.is_none());
    assert!(plan.consumed_at.is_none());
    let slices = db.list_pm_plan_slices("proj-a", "plan-rb").unwrap();
    assert_eq!(slices.len(), 2);
    assert!(slices.iter().all(|s| s.state == SliceState::Scoped));
}

#[test]
fn pm_plan_claim_requires_consumed_approval() {
    let db = open_memory();
    let (_, _, epoch) = db.get_estop_state().expect("estop state");

    let mut no_plan = new_slice("p-no-plan", "req-no-plan", epoch);
    no_plan.mode = SliceMode::Plan;
    db.create_pm_swarm_slice(no_plan).unwrap();
    approve_slice(&db, "p-no-plan");
    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-no-plan").unwrap_err()),
        "plan_not_approved"
    );

    db.create_pm_plan("proj-a", "plan-claim", "sha-claim", "{}")
        .unwrap();
    let mut missing_plan_row = new_slice("p-missing", "req-missing", epoch);
    missing_plan_row.mode = SliceMode::Plan;
    missing_plan_row.plan_id = Some("plan-missing".to_string());
    missing_plan_row.plan_sha = Some("sha-claim".to_string());
    db.create_pm_swarm_slice(missing_plan_row).unwrap();
    approve_slice(&db, "p-missing");
    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-missing").unwrap_err()),
        "plan_not_approved"
    );

    let mut wrong_sha = new_slice("p-wrong-sha", "req-wrong-sha", epoch);
    wrong_sha.mode = SliceMode::Plan;
    wrong_sha.plan_id = Some("plan-claim".to_string());
    wrong_sha.plan_sha = Some("sha-other".to_string());
    db.create_pm_swarm_slice(wrong_sha).unwrap();
    approve_slice(&db, "p-wrong-sha");

    let mut valid_slice = new_slice("p-valid", "req-valid", epoch);
    valid_slice.mode = SliceMode::Plan;
    valid_slice.plan_id = Some("plan-claim".to_string());
    valid_slice.plan_sha = Some("sha-claim".to_string());
    db.create_pm_swarm_slice(valid_slice).unwrap();
    approve_slice(&db, "p-valid");

    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-valid").unwrap_err()),
        "plan_not_approved"
    );

    db.with_write_tx(|conn| {
        conn.execute(
            "UPDATE pm_swarm_notes SET approved_at = '2026-12-01T00:00:00Z', \
             approved_estop_epoch = ?1, consumed_at = NULL WHERE plan_id = 'plan-claim'",
            [epoch],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-valid").unwrap_err()),
        "plan_not_approved"
    );

    db.with_write_tx(|conn| {
        conn.execute(
            "UPDATE pm_swarm_notes SET consumed_at = '2026-12-01T00:00:01Z', \
             approved_estop_epoch = ?1 WHERE plan_id = 'plan-claim'",
            [epoch + 1],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-valid").unwrap_err()),
        "plan_not_approved"
    );

    db.with_write_tx(|conn| {
        conn.execute(
            "UPDATE pm_swarm_notes SET approved_estop_epoch = NULL WHERE plan_id = 'plan-claim'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-valid").unwrap_err()),
        "plan_not_approved"
    );

    db.with_write_tx(|conn| {
        conn.execute(
            "UPDATE pm_swarm_notes SET approved_estop_epoch = ?1, project_id = 'proj-other' \
             WHERE plan_id = 'plan-claim'",
            [epoch],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-valid").unwrap_err()),
        "plan_not_approved"
    );

    db.with_write_tx(|conn| {
        conn.execute(
            "UPDATE pm_swarm_notes SET project_id = 'proj-a' WHERE plan_id = 'plan-claim'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        code_of(&db.claim_pm_swarm_slice_slot("p-wrong-sha").unwrap_err()),
        "plan_not_approved"
    );

    let claimed = db
        .claim_pm_swarm_slice_slot("p-valid")
        .expect("consumed approved plan allows claim");
    assert_eq!(claimed.state, SliceState::Submitting);
    assert!(claimed.start_attempted);
}

#[test]
fn pm_plan_rejection_withdraws_all_slices() {
    let db = open_memory();
    db.create_pm_plan_with_scoped_slices(
        "proj-a",
        "plan-withdraw",
        "sha-w",
        "{}",
        vec![
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-withdraw".to_string()),
                plan_sha: Some("sha-w".to_string()),
                ..new_slice(
                    "w-1",
                    &af_desk_db::plan_slice_request_id("plan-withdraw", "a", 0),
                    0,
                )
            },
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-withdraw".to_string()),
                plan_sha: Some("sha-w".to_string()),
                ..new_slice(
                    "w-2",
                    &af_desk_db::plan_slice_request_id("plan-withdraw", "b", 0),
                    0,
                )
            },
        ],
    )
    .expect("create plan");

    let withdrawn = db
        .decide_pm_batch("proj-a", "plan-withdraw", "sha-w", false, |_, _| {
            panic!("validate must not run on rejection");
        })
        .expect("reject batch");
    assert_eq!(withdrawn.len(), 2);
    assert!(withdrawn.iter().all(|s| s.state == SliceState::Withdrawn));

    let plan = db.get_pm_plan("plan-withdraw").unwrap().unwrap();
    assert!(plan.consumed_at.is_some());
    assert!(plan.approved_at.is_none());
    assert!(plan.approved_estop_epoch.is_none());

    let err = db
        .decide_pm_batch("proj-a", "plan-withdraw", "sha-w", true, |_, _| Ok(()))
        .expect_err("consumed rejection cannot be approved");
    assert_eq!(code_of(&err), "plan_already_consumed");
}

#[test]
fn pm_plan_stale_epoch_commits_withdrawal() {
    let db = open_memory();
    let (_, _, initial_epoch) = db.get_estop_state().expect("estop state");
    db.create_pm_plan_with_scoped_slices(
        "proj-a",
        "plan-stale",
        "sha-s",
        "{}",
        vec![
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-stale".to_string()),
                plan_sha: Some("sha-s".to_string()),
                ..new_slice(
                    "st-1",
                    &af_desk_db::plan_slice_request_id("plan-stale", "a", 0),
                    initial_epoch,
                )
            },
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-stale".to_string()),
                plan_sha: Some("sha-s".to_string()),
                ..new_slice(
                    "st-2",
                    &af_desk_db::plan_slice_request_id("plan-stale", "b", 0),
                    initial_epoch,
                )
            },
        ],
    )
    .expect("create plan");

    db.set_estop(true).expect("estop on");
    db.set_estop(false).expect("estop off");

    let err = db
        .decide_pm_batch("proj-a", "plan-stale", "sha-s", true, |_, _| Ok(()))
        .expect_err("stale epoch must refuse approval");
    assert_eq!(code_of(&err), "estop_epoch_changed");

    let plan = db.get_pm_plan("plan-stale").unwrap().unwrap();
    assert!(plan.consumed_at.is_some());
    assert!(plan.approved_at.is_none());
    assert!(plan.approved_estop_epoch.is_none());
    let slices = db.list_pm_plan_slices("proj-a", "plan-stale").unwrap();
    assert_eq!(slices.len(), 2);
    assert!(slices.iter().all(|s| s.state == SliceState::Withdrawn));
}

#[test]
fn pm_plan_retry_requires_original_consumed_approval() {
    let db = open_memory();
    let (_, _, epoch) = db.get_estop_state().expect("estop state");
    db.create_pm_plan_with_scoped_slices(
        "proj-a",
        "plan-retry",
        "sha-r",
        "{}",
        vec![
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-retry".to_string()),
                plan_sha: Some("sha-r".to_string()),
                ..new_slice(
                    "rt-a-0",
                    &af_desk_db::plan_slice_request_id("plan-retry", "a", 0),
                    epoch,
                )
            },
            NewPmSwarmSlice {
                mode: SliceMode::Plan,
                plan_id: Some("plan-retry".to_string()),
                plan_sha: Some("sha-r".to_string()),
                ..new_slice(
                    "rt-b-0",
                    &af_desk_db::plan_slice_request_id("plan-retry", "b", 0),
                    epoch,
                )
            },
        ],
    )
    .expect("create plan");

    let make_retry = |id: &str, attempt: u32, ep: i64| NewPmSwarmSlice {
        mode: SliceMode::Plan,
        plan_id: Some("plan-retry".to_string()),
        plan_sha: Some("sha-r".to_string()),
        ..new_slice(
            id,
            &af_desk_db::plan_slice_request_id("plan-retry", "b", attempt),
            ep,
        )
    };

    let unconsumed = db
        .prepare_pm_batch_retry(
            "proj-a",
            "plan-retry",
            "sha-r",
            &[("b".to_string(), "rt-b-0".to_string())],
            vec![make_retry("rt-b-1", 1, epoch)],
            |_, _| Ok(()),
        )
        .expect_err("unconsumed plan cannot retry");
    assert_eq!(code_of(&unconsumed), "batch_not_consumed");

    db.decide_pm_batch("proj-a", "plan-retry", "sha-r", true, |_, _| Ok(()))
        .expect("approve batch");
    db.transition_pm_swarm_slice("rt-b-0", SliceState::Approved, SliceState::Withdrawn)
        .expect("withdraw rt-b-0");

    let retried = db
        .prepare_pm_batch_retry(
            "proj-a",
            "plan-retry",
            "sha-r",
            &[("b".to_string(), "rt-b-0".to_string())],
            vec![make_retry("rt-b-1", 1, epoch)],
            |_, _| Ok(()),
        )
        .expect("retry after consumed approval");
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].state, SliceState::Approved);
    let claimed = db
        .claim_pm_swarm_slice_slot("rt-b-1")
        .expect("claim retry slice backed by consumed approval");
    assert_eq!(claimed.state, SliceState::Submitting);

    db.transition_pm_swarm_slice("rt-b-1", SliceState::Submitting, SliceState::Unknown)
        .expect("mark unknown");
    db.transition_pm_swarm_slice("rt-b-1", SliceState::Unknown, SliceState::Withdrawn)
        .expect("withdraw retry 1");
    let retried_two = db
        .prepare_pm_batch_retry(
            "proj-a",
            "plan-retry",
            "sha-r",
            &[("b".to_string(), "rt-b-1".to_string())],
            vec![make_retry("rt-b-2", 2, epoch)],
            |_, _| Ok(()),
        )
        .expect("prepare retry 2");
    assert_eq!(retried_two[0].slice_id, "rt-b-2");

    db.with_write_tx(|conn| {
        conn.execute(
            "UPDATE pm_swarm_notes SET consumed_at = NULL WHERE plan_id = 'plan-retry'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let claim_err = db
        .claim_pm_swarm_slice_slot("rt-b-2")
        .expect_err("retry slice must fail closed if original consumed_at is missing");
    assert_eq!(code_of(&claim_err), "plan_not_approved");
}

mod work_attempts_tests {
    use super::*;
    use af_desk_db::{
        NewPmWorkTask, PmWorkPlanInput, UsageInitiatorKind, WorkCompletion, plan_slice_request_id,
    };

    fn make_work_task(
        project_id: &str,
        plan_id: &str,
        plan_sha: &str,
        slice_id: &str,
        slice_ref: &str,
        attempt: u32,
    ) -> NewPmWorkTask {
        NewPmWorkTask {
            slice: NewPmSwarmSlice {
                slice_id: slice_id.to_string(),
                project_id: project_id.to_string(),
                mode: SliceMode::Plan,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: "[]".to_string(),
                plan_id: Some(plan_id.to_string()),
                plan_sha: Some(plan_sha.to_string()),
                authorized_estop_epoch: 0,
                request_id: plan_slice_request_id(plan_id, slice_ref, attempt),
                pinned_provider: "claude".to_string(),
                pinned_model: "model-x".to_string(),
                pinned_effort: None,
            },
            completion: WorkCompletion::HumanApproval,
            kind: Some("ad".to_string()),
            title: Some(format!("{slice_ref} task")),
            depends_on: Vec::new(),
        }
    }

    fn create_pm(db: &DeskDb, project_id: &str) -> String {
        db.create_session(
            &json!({ "projectId": project_id, "role": "pm", "provider": "claude" }),
            UsageInitiatorKind::Owner,
        )
        .expect("create pm session")
        .0
        .id
    }

    #[test]
    fn prior_attempts_are_oldest_first_exclude_latest_and_respect_visibility_and_scope() {
        let db = open_memory();
        seed_project(&db, "proj-a", "Alpha", "2026-12-09T00:00:00Z");
        seed_project(&db, "proj-b", "Beta", "2026-12-09T00:00:00Z");
        let pm_a = create_pm(&db, "proj-a");
        let pm_b = create_pm(&db, "proj-b");

        let tasks_a = vec![
            make_work_task("proj-a", "plan-a", "sha-a", "w-a-0", "copy", 0),
            make_work_task("proj-a", "plan-a", "sha-a", "w-other-0", "other", 0),
        ];
        db.create_pm_work_plan(&PmWorkPlanInput {
            parent_session_id: &pm_a,
            project_id: "proj-a",
            plan_id: "plan-a",
            plan_sha: "sha-a",
            body_json: "{}",
            tasks: &tasks_a,
        })
        .expect("create plan a");
        db.decide_pm_batch("proj-a", "plan-a", "sha-a", true, |_, _| Ok(()))
            .expect("approve plan a");

        let tasks_b = vec![
            make_work_task("proj-b", "plan-b", "sha-b", "w-b-0", "copy", 0),
            make_work_task("proj-b", "plan-b", "sha-b", "w-b-other", "other", 0),
        ];
        db.create_pm_work_plan(&PmWorkPlanInput {
            parent_session_id: &pm_b,
            project_id: "proj-b",
            plan_id: "plan-b",
            plan_sha: "sha-b",
            body_json: "{}",
            tasks: &tasks_b,
        })
        .expect("create plan b");
        db.decide_pm_batch("proj-b", "plan-b", "sha-b", true, |_, _| Ok(()))
            .expect("approve plan b");

        let s0 = db
            .start_pm_work_session("w-a-0", &[], "start 0")
            .expect("start 0")
            .session_id
            .expect("session 0");
        assert!(
            db.list_prior_pm_work_attempts("w-a-0")
                .expect("empty prior")
                .is_empty()
        );
        assert!(
            !db.is_prior_pm_work_attempt_session(&s0)
                .expect("latest not prior")
        );

        let sb0 = db
            .start_pm_work_session("w-b-0", &[], "start b0")
            .expect("start b0")
            .session_id
            .expect("session b0");

        let retry = |attempt: u32, prev: &str, next: &str| {
            let slice = make_work_task("proj-a", "plan-a", "sha-a", next, "copy", attempt).slice;
            db.prepare_pm_batch_retry(
                "proj-a",
                "plan-a",
                "sha-a",
                &[("copy".to_string(), prev.to_string())],
                vec![slice],
                |_, _| Ok(()),
            )
            .expect("prepare retry");
            db.start_pm_work_session(next, &[], "start retry")
                .expect("start retry")
                .session_id
                .expect("retry session")
        };
        let s1 = retry(1, "w-a-0", "w-a-1");
        let s2 = retry(2, "w-a-1", "w-a-2");

        let prior = db
            .list_prior_pm_work_attempts("w-a-2")
            .expect("list prior attempts");
        let ids: Vec<(&str, u32, bool)> = prior
            .iter()
            .map(|(task, visible)| (task.slice.slice_id.as_str(), task.attempt, *visible))
            .collect();
        assert_eq!(ids, vec![("w-a-0", 0, true), ("w-a-1", 1, true)]);
        assert!(
            db.list_prior_pm_work_attempts("w-a-0")
                .expect("prior id returns empty")
                .is_empty()
        );
        assert!(
            db.list_prior_pm_work_attempts("w-other-0")
                .expect("sibling has no prior")
                .is_empty()
        );
        assert!(
            db.list_prior_pm_work_attempts("w-b-0")
                .expect("other project isolated")
                .is_empty()
        );
        assert!(db.is_prior_pm_work_attempt_session(&s0).expect("s0 prior"));
        assert!(db.is_prior_pm_work_attempt_session(&s1).expect("s1 prior"));
        assert!(!db.is_prior_pm_work_attempt_session(&s2).expect("s2 latest"));
        assert!(
            !db.is_prior_pm_work_attempt_session(&sb0)
                .expect("sb0 latest")
        );
        assert!(
            !db.is_prior_pm_work_attempt_session(&pm_a)
                .expect("pm not prior")
        );
        assert!(
            !db.is_prior_pm_work_attempt_session("missing")
                .expect("missing not prior")
        );

        db.set_session_archived(&s1, true).expect("archive s1");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET deleted_at = 1766620800 WHERE id = ?1",
                [&s0],
            )?;
            Ok(())
        })
        .expect("mark s0 deleted");
        let after_hide = db
            .list_prior_pm_work_attempts("w-a-2")
            .expect("list after hide");
        let visibility: Vec<(&str, bool)> = after_hide
            .iter()
            .map(|(task, visible)| (task.slice.slice_id.as_str(), *visible))
            .collect();
        assert_eq!(visibility, vec![("w-a-0", false), ("w-a-1", false)]);
        assert!(
            db.is_prior_pm_work_attempt_session(&s0)
                .expect("deleted s0 still prior")
        );
        assert!(
            db.is_prior_pm_work_attempt_session(&s1)
                .expect("archived s1 still prior")
        );

        let rejected = vec![
            make_work_task("proj-a", "plan-rej", "sha-rej", "w-r-0", "copy", 0),
            make_work_task("proj-a", "plan-rej", "sha-rej", "w-r-1", "other", 0),
        ];
        db.create_pm_work_plan(&PmWorkPlanInput {
            parent_session_id: &pm_a,
            project_id: "proj-a",
            plan_id: "plan-rej",
            plan_sha: "sha-rej",
            body_json: "{}",
            tasks: &rejected,
        })
        .expect("create rejected plan");
        db.decide_pm_batch("proj-a", "plan-rej", "sha-rej", false, |_, _| Ok(()))
            .expect("reject plan");
        assert!(
            db.list_prior_pm_work_attempts("w-r-0")
                .expect("rejected plan has no prior")
                .is_empty()
        );
    }
}
