#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::{
    ClaimPmCoordinationInput, DbError, DeskDb, DispatchPmCoordinationInput,
    PmCoordinationClaimOutcome, PmCoordinationSettleOutcome, PmCoordinationStatus, PmCoordinator,
    SettlePmCoordinationInput,
};
use af_protocol::pm_delegation::{
    PmCancelScope, PmDelegationReason, PmExecutionMode, PmObservability,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DIGEST_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn temp_db_path(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-pmcoord-{label}-{}-{seq}-{nanos}",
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

fn code_of(err: &DbError) -> &'static str {
    match err {
        DbError::Conflict { code, .. }
        | DbError::NotFound { code, .. }
        | DbError::InvalidInput { code, .. }
        | DbError::Forbidden { code, .. } => code,
        other => panic!("unexpected error: {other:?}"),
    }
}

fn assert_check_constraint(result: Result<(), DbError>, constraint: &str) {
    let err = result.expect_err("SQLite CHECK constraint must reject row");
    let msg = err.to_string();
    assert!(
        msg.contains("CHECK constraint failed") && msg.contains(constraint),
        "expected CHECK constraint {constraint}, got: {msg}"
    );
}

fn native_claim(
    project_id: &str,
    user_turn_id: &str,
    pm_session_id: &str,
    epoch: i64,
) -> ClaimPmCoordinationInput {
    ClaimPmCoordinationInput {
        project_id: project_id.to_string(),
        user_turn_id: user_turn_id.to_string(),
        pm_session_id: pm_session_id.to_string(),
        execution_generation: 1,
        execution_mode: PmExecutionMode::NativeExclusive,
        reason: PmDelegationReason::NativeVerified,
        observability: PmObservability::Observable,
        cancel_scope: PmCancelScope::TurnOnly,
        binding_digest: DIGEST_A.to_string(),
        authorized_estop_epoch: epoch,
        max_children: 2,
        host_harness_disabled: false,
    }
}

fn desk_claim(
    project_id: &str,
    user_turn_id: &str,
    pm_session_id: &str,
    epoch: i64,
    host_harness_disabled: bool,
) -> ClaimPmCoordinationInput {
    ClaimPmCoordinationInput {
        project_id: project_id.to_string(),
        user_turn_id: user_turn_id.to_string(),
        pm_session_id: pm_session_id.to_string(),
        execution_generation: 1,
        execution_mode: PmExecutionMode::HostExclusive,
        reason: PmDelegationReason::HostHarnessVerified,
        observability: PmObservability::Observable,
        cancel_scope: PmCancelScope::TurnOnly,
        binding_digest: DIGEST_A.to_string(),
        authorized_estop_epoch: epoch,
        max_children: 2,
        host_harness_disabled,
    }
}

fn dispatch_input(
    project_id: &str,
    user_turn_id: &str,
    pm_session_id: &str,
    epoch: i64,
    request_id: &str,
    requested_children: u8,
) -> DispatchPmCoordinationInput {
    DispatchPmCoordinationInput {
        project_id: project_id.to_string(),
        user_turn_id: user_turn_id.to_string(),
        pm_session_id: pm_session_id.to_string(),
        execution_generation: 1,
        binding_digest: DIGEST_A.to_string(),
        expected_estop_epoch: epoch,
        request_id: request_id.to_string(),
        requested_children,
        host_harness_disabled: false,
    }
}

fn settle_input(
    project_id: &str,
    user_turn_id: &str,
    pm_session_id: &str,
    outcome: PmCoordinationSettleOutcome,
    remaining_children: u8,
    detail: Option<&str>,
) -> SettlePmCoordinationInput {
    SettlePmCoordinationInput {
        project_id: project_id.to_string(),
        user_turn_id: user_turn_id.to_string(),
        pm_session_id: pm_session_id.to_string(),
        execution_generation: 1,
        binding_digest: DIGEST_A.to_string(),
        outcome,
        remaining_children,
        detail: detail.map(str::to_string),
    }
}

#[test]
fn concurrent_claim_across_two_connections_elects_exactly_one_coordinator() {
    let path = temp_db_path("concurrent-claim");
    let first = open_at(&path);
    let second = open_at(&path);
    let barrier = Arc::new(Barrier::new(2));

    let b1 = Arc::clone(&barrier);
    let h1 = thread::spawn(move || {
        b1.wait();
        first.claim_pm_coordination(native_claim("proj-a", "turn-1", "pm-1", 0))
    });
    let b2 = Arc::clone(&barrier);
    let h2 = thread::spawn(move || {
        b2.wait();
        second.claim_pm_coordination(desk_claim("proj-a", "turn-1", "pm-1", 0, false))
    });

    let r1 = h1.join().expect("thread 1");
    let r2 = h2.join().expect("thread 2");
    let mut winners = 0usize;
    let mut losers = 0usize;
    let mut winning_coord = None;
    for res in [r1, r2] {
        match res {
            Ok(PmCoordinationClaimOutcome::Claimed(claim)) => {
                winners += 1;
                winning_coord = Some(claim.coordinator);
            }
            Ok(PmCoordinationClaimOutcome::AlreadyClaimed(_)) => {
                panic!("different coordinators must not match as AlreadyClaimed")
            }
            Err(err) => {
                assert_eq!(code_of(&err), "coordinator_already_claimed");
                losers += 1;
            }
        }
    }
    assert_eq!((winners, losers), (1, 1));

    let reader = open_at(&path);
    let stored = reader
        .get_pm_coordination_claim("proj-a", "turn-1")
        .expect("get claim")
        .expect("claim exists");
    assert_eq!(Some(stored.coordinator), winning_coord);
    assert_eq!(stored.status, PmCoordinationStatus::Claimed);
    assert_eq!(stored.dispatched_count, 0);

    let other_project = reader
        .claim_pm_coordination(native_claim("proj-b", "turn-1", "pm-2", 0))
        .expect("same turn id in another project uses separate key");
    assert!(matches!(
        other_project,
        PmCoordinationClaimOutcome::Claimed(_)
    ));

    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}

#[test]
fn idempotent_claim_replay_matches_exact_binding_and_blocks_rotation() {
    let db = open_memory();
    let first = db
        .claim_pm_coordination(desk_claim("proj-a", "turn-2", "pm-1", 0, false))
        .expect("first claim");
    assert!(matches!(first, PmCoordinationClaimOutcome::Claimed(_)));

    let replay = db
        .claim_pm_coordination(desk_claim("proj-a", "turn-2", "pm-1", 0, false))
        .expect("exact replay");
    assert!(matches!(
        replay,
        PmCoordinationClaimOutcome::AlreadyClaimed(_)
    ));

    let mut rotated_session = desk_claim("proj-a", "turn-2", "pm-resumed", 0, false);
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(rotated_session.clone())
                .expect_err("new session must not get fresh slot")
        ),
        "coordinator_already_claimed"
    );
    rotated_session.pm_session_id = "pm-1".to_string();
    rotated_session.execution_generation = 2;
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(rotated_session.clone())
                .expect_err("new generation must not overwrite claim")
        ),
        "coordinator_already_claimed"
    );
    rotated_session.execution_generation = 1;
    rotated_session.binding_digest = DIGEST_B.to_string();
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(rotated_session.clone())
                .expect_err("changed binding must not overwrite claim")
        ),
        "coordinator_already_claimed"
    );
    rotated_session.binding_digest = DIGEST_A.to_string();
    rotated_session.max_children = 1;
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(rotated_session.clone())
                .expect_err("changed max_children must not overwrite claim")
        ),
        "coordinator_already_claimed"
    );
    rotated_session.max_children = 2;
    rotated_session.cancel_scope = PmCancelScope::IndividualAndTurn;
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(rotated_session.clone())
                .expect_err("changed cancel_scope must not match replay")
        ),
        "coordinator_already_claimed"
    );
    rotated_session.cancel_scope = PmCancelScope::TurnOnly;
    rotated_session.observability = PmObservability::Unknown;
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(rotated_session)
                .expect_err("changed observability must not match replay")
        ),
        "coordinator_already_claimed"
    );

    assert_eq!(
        code_of(
            &db.claim_pm_coordination(native_claim("proj-a", "turn-2", "pm-1", 0))
                .expect_err("coordinator switch must be denied")
        ),
        "coordinator_already_claimed"
    );

    assert_eq!(
        db.list_pm_coordination_claims_for_session("pm-1")
            .expect("list")
            .len(),
        1
    );
}

#[test]
fn first_dispatch_is_single_use_and_enforces_unique_request_id() {
    let path = temp_db_path("single-dispatch");
    let first = open_at(&path);
    let second = open_at(&path);
    first
        .claim_pm_coordination(desk_claim("proj-a", "turn-3", "pm-1", 0, false))
        .expect("claim turn-3");
    first
        .claim_pm_coordination(desk_claim("proj-a", "turn-4", "pm-1", 0, false))
        .expect("claim turn-4");

    assert_eq!(
        code_of(
            &first
                .mark_pm_coordination_dispatched(dispatch_input(
                    "proj-a", "turn-3", "pm-1", 0, "req-0", 0
                ))
                .expect_err("zero children")
        ),
        "invalid_child_count"
    );
    assert_eq!(
        code_of(
            &first
                .mark_pm_coordination_dispatched(dispatch_input(
                    "proj-a", "turn-3", "pm-1", 0, "req-3", 3
                ))
                .expect_err("exceed max children")
        ),
        "invalid_child_count"
    );

    let barrier = Arc::new(Barrier::new(2));
    let b1 = Arc::clone(&barrier);
    let h1 = thread::spawn(move || {
        b1.wait();
        first.mark_pm_coordination_dispatched(dispatch_input(
            "proj-a", "turn-3", "pm-1", 0, "req-a", 2,
        ))
    });
    let b2 = Arc::clone(&barrier);
    let h2 = thread::spawn(move || {
        b2.wait();
        second.mark_pm_coordination_dispatched(dispatch_input(
            "proj-a", "turn-3", "pm-1", 0, "req-b", 2,
        ))
    });

    let results = [h1.join().expect("t1"), h2.join().expect("t2")];
    let ok_count = results.iter().filter(|r| r.is_ok()).count();
    let err_codes: Vec<&str> = results
        .iter()
        .filter_map(|r| r.as_ref().err().map(code_of))
        .collect();
    assert_eq!(ok_count, 1);
    assert_eq!(err_codes, vec!["coordination_already_dispatched"]);

    let winner_req = results
        .into_iter()
        .find_map(Result::ok)
        .expect("winner")
        .last_request_id
        .expect("request id");

    let reader = open_at(&path);
    assert_eq!(
        code_of(
            &reader
                .mark_pm_coordination_dispatched(dispatch_input(
                    "proj-a",
                    "turn-4",
                    "pm-1",
                    0,
                    &winner_req,
                    1,
                ))
                .expect_err("reused request id must be rejected")
        ),
        "request_id_reused"
    );

    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}

#[test]
fn restart_recovery_marks_in_flight_unknown_and_blocks_redispatch() {
    let path = temp_db_path("restart");
    let db = open_at(&path);

    db.claim_pm_coordination(desk_claim("proj-a", "t-claimed", "pm-1", 0, false))
        .expect("claim t-claimed");
    db.claim_pm_coordination(desk_claim("proj-a", "t-dispatched", "pm-1", 0, false))
        .expect("claim t-dispatched");
    db.mark_pm_coordination_dispatched(dispatch_input(
        "proj-a",
        "t-dispatched",
        "pm-1",
        0,
        "req-d",
        2,
    ))
    .expect("dispatch t-dispatched");
    db.claim_pm_coordination(native_claim("proj-a", "t-cancel", "pm-2", 0))
        .expect("claim t-cancel");
    db.mark_pm_coordination_dispatched(dispatch_input("proj-a", "t-cancel", "pm-2", 0, "req-c", 1))
        .expect("dispatch t-cancel");
    db.request_pm_coordination_cancel("proj-a", "t-cancel", "pm-2", 1)
        .expect("cancel req");
    db.claim_pm_coordination(ClaimPmCoordinationInput {
        execution_mode: PmExecutionMode::DirectOnly,
        reason: PmDelegationReason::UnknownCapability,
        observability: PmObservability::Unknown,
        cancel_scope: PmCancelScope::None,
        max_children: 0,
        ..desk_claim("proj-a", "t-denied", "pm-3", 0, false)
    })
    .expect("claim t-denied");
    drop(db);

    let restarted = open_at(&path);
    let recovered = restarted
        .recover_pm_coordination_on_restart()
        .expect("recover");
    assert_eq!(recovered.len(), 3);

    let c_claimed = restarted
        .get_pm_coordination_claim("proj-a", "t-claimed")
        .expect("get")
        .expect("exists");
    assert_eq!(c_claimed.status, PmCoordinationStatus::Aborted);
    assert_eq!(c_claimed.active_children, 0);
    assert_eq!(
        c_claimed.last_outcome.as_deref(),
        Some("restart_before_dispatch")
    );

    let c_dispatched = restarted
        .get_pm_coordination_claim("proj-a", "t-dispatched")
        .expect("get")
        .expect("exists");
    assert_eq!(c_dispatched.status, PmCoordinationStatus::Unknown);
    assert_eq!(c_dispatched.active_children, 2);
    assert_eq!(
        c_dispatched.last_outcome.as_deref(),
        Some("restart_in_flight")
    );

    let c_cancel = restarted
        .get_pm_coordination_claim("proj-a", "t-cancel")
        .expect("get")
        .expect("exists");
    assert_eq!(c_cancel.status, PmCoordinationStatus::Unknown);
    assert_eq!(c_cancel.active_children, 1);

    let c_denied = restarted
        .get_pm_coordination_claim("proj-a", "t-denied")
        .expect("get")
        .expect("exists");
    assert_eq!(c_denied.status, PmCoordinationStatus::Denied);
    assert_eq!(c_denied.coordinator, PmCoordinator::Denied);

    for turn in ["t-claimed", "t-dispatched", "t-cancel", "t-denied"] {
        let session = if turn == "t-cancel" {
            "pm-2"
        } else if turn == "t-denied" {
            "pm-3"
        } else {
            "pm-1"
        };
        assert_eq!(
            code_of(
                &restarted
                    .mark_pm_coordination_dispatched(dispatch_input(
                        "proj-a",
                        turn,
                        session,
                        0,
                        &format!("req-retry-{turn}"),
                        1,
                    ))
                    .expect_err("no redispatch after restart")
            ),
            "coordination_not_dispatchable",
            "{turn}"
        );
    }

    assert!(
        restarted
            .recover_pm_coordination_on_restart()
            .expect("second recover is no-op")
            .is_empty()
    );

    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}

#[test]
fn completed_and_unknown_settle_paths_and_terminal_replay_validation() {
    let db = open_memory();

    db.claim_pm_coordination(desk_claim("proj-a", "t-complete", "pm-1", 0, false))
        .expect("claim complete");
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-complete",
                "pm-1",
                PmCoordinationSettleOutcome::Unknown,
                0,
                None,
            ))
            .expect_err("undispatched claim cannot settle unknown")
        ),
        "coordination_not_dispatched"
    );
    db.mark_pm_coordination_dispatched(dispatch_input(
        "proj-a",
        "t-complete",
        "pm-1",
        0,
        "req-complete",
        2,
    ))
    .expect("dispatch complete");
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-complete",
                "pm-1",
                PmCoordinationSettleOutcome::Completed,
                1,
                None,
            ))
            .expect_err("completed with active children must fail")
        ),
        "children_still_active"
    );
    let completed = db
        .settle_pm_coordination(settle_input(
            "proj-a",
            "t-complete",
            "pm-1",
            PmCoordinationSettleOutcome::Completed,
            0,
            Some("ok"),
        ))
        .expect("settle completed");
    assert_eq!(completed.status, PmCoordinationStatus::Completed);
    assert_eq!(completed.active_children, 0);
    assert_eq!(completed.last_outcome.as_deref(), Some("ok"));
    assert!(completed.settled_at.is_some());

    let replay_completed = db
        .settle_pm_coordination(settle_input(
            "proj-a",
            "t-complete",
            "pm-1",
            PmCoordinationSettleOutcome::Completed,
            0,
            Some("ok"),
        ))
        .expect("matching terminal replay");
    assert_eq!(replay_completed.status, PmCoordinationStatus::Completed);
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-complete",
                "pm-1",
                PmCoordinationSettleOutcome::Completed,
                1,
                None,
            ))
            .expect_err("terminal replay with mismatched remaining_children must fail")
        ),
        "children_count_mismatch"
    );

    db.claim_pm_coordination(native_claim("proj-a", "t-unknown", "pm-2", 0))
        .expect("claim unknown");
    db.mark_pm_coordination_dispatched(dispatch_input(
        "proj-a",
        "t-unknown",
        "pm-2",
        0,
        "req-unknown",
        2,
    ))
    .expect("dispatch unknown");
    let unknown = db
        .settle_pm_coordination(settle_input(
            "proj-a",
            "t-unknown",
            "pm-2",
            PmCoordinationSettleOutcome::Unknown,
            1,
            Some("reply_lost"),
        ))
        .expect("settle unknown");
    assert_eq!(unknown.status, PmCoordinationStatus::Unknown);
    assert_eq!(unknown.active_children, 1);
    assert_eq!(unknown.last_outcome.as_deref(), Some("reply_lost"));
    assert!(unknown.settled_at.is_some());

    let replay_unknown = db
        .settle_pm_coordination(settle_input(
            "proj-a",
            "t-unknown",
            "pm-2",
            PmCoordinationSettleOutcome::Unknown,
            1,
            None,
        ))
        .expect("matching unknown replay");
    assert_eq!(replay_unknown.active_children, 1);
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-unknown",
                "pm-2",
                PmCoordinationSettleOutcome::Unknown,
                0,
                None,
            ))
            .expect_err("unknown replay with mismatched remaining_children must fail")
        ),
        "children_count_mismatch"
    );
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-unknown",
                "pm-2",
                PmCoordinationSettleOutcome::Completed,
                0,
                None,
            ))
            .expect_err("different terminal outcome must fail")
        ),
        "coordination_already_settled"
    );
}

#[test]
fn estop_cancel_binding_mismatch_and_late_settlement_invariants_hold() {
    let db = open_memory();
    db.claim_pm_coordination(desk_claim("proj-a", "t-estop", "pm-1", 0, false))
        .expect("claim");
    db.set_estop(true).expect("estop on");
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(native_claim("proj-a", "t-new", "pm-1", 1))
                .expect_err("claim blocked while estop active")
        ),
        "estop_active"
    );
    assert_eq!(
        code_of(
            &db.mark_pm_coordination_dispatched(dispatch_input(
                "proj-a", "t-estop", "pm-1", 0, "req-es", 1
            ))
            .expect_err("dispatch aborted on estop")
        ),
        "estop_active"
    );
    let aborted = db
        .get_pm_coordination_claim("proj-a", "t-estop")
        .expect("get")
        .expect("exists");
    assert_eq!(aborted.status, PmCoordinationStatus::Aborted);
    db.set_estop(false).expect("estop off");
    assert_eq!(
        code_of(
            &db.mark_pm_coordination_dispatched(dispatch_input(
                "proj-a", "t-estop", "pm-1", 0, "req-es-2", 1
            ))
            .expect_err("estop release must not revive aborted claim")
        ),
        "coordination_not_dispatchable"
    );

    let epoch = db.get_estop_epoch().expect("epoch");
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(native_claim("proj-a", "t-stale-claim", "pm-1", epoch - 1))
                .expect_err("stale estop epoch on claim must fail")
        ),
        "estop_epoch_changed"
    );

    db.claim_pm_coordination(desk_claim(
        "proj-a",
        "t-epoch-dispatch",
        "pm-1",
        epoch,
        false,
    ))
    .expect("claim before epoch bump");
    db.set_estop(true).expect("estop bump 2");
    db.set_estop(false).expect("estop clear 2");
    assert_eq!(
        code_of(
            &db.mark_pm_coordination_dispatched(dispatch_input(
                "proj-a",
                "t-epoch-dispatch",
                "pm-1",
                epoch,
                "req-ed",
                1,
            ))
            .expect_err("epoch change before dispatch must fail")
        ),
        "estop_epoch_changed"
    );
    assert_eq!(
        db.get_pm_coordination_claim("proj-a", "t-epoch-dispatch")
            .expect("get")
            .expect("exists")
            .status,
        PmCoordinationStatus::Aborted
    );

    let epoch = db.get_estop_epoch().expect("epoch after bump");
    db.claim_pm_coordination(desk_claim("proj-a", "t-cancel-flow", "pm-2", epoch, false))
        .expect("claim cancel flow");
    let mut wrong_dispatch = dispatch_input("proj-a", "t-cancel-flow", "pm-2", epoch, "req-bad", 1);
    wrong_dispatch.binding_digest = DIGEST_B.to_string();
    assert_eq!(
        code_of(
            &db.mark_pm_coordination_dispatched(wrong_dispatch)
                .expect_err("dispatch binding mismatch must fail")
        ),
        "coordination_binding_mismatch"
    );
    db.mark_pm_coordination_dispatched(dispatch_input(
        "proj-a",
        "t-cancel-flow",
        "pm-2",
        epoch,
        "req-cf",
        2,
    ))
    .expect("dispatch cancel flow");
    assert_eq!(
        code_of(
            &db.request_pm_coordination_cancel("proj-a", "t-cancel-flow", "pm-other", 1)
                .expect_err("cancel binding mismatch must fail")
        ),
        "coordination_binding_mismatch"
    );
    let cancel_req = db
        .request_pm_coordination_cancel("proj-a", "t-cancel-flow", "pm-2", 1)
        .expect("request cancel");
    assert_eq!(cancel_req.status, PmCoordinationStatus::CancelRequested);
    let mut wrong_settle = settle_input(
        "proj-a",
        "t-cancel-flow",
        "pm-2",
        PmCoordinationSettleOutcome::Aborted,
        0,
        None,
    );
    wrong_settle.binding_digest = DIGEST_B.to_string();
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(wrong_settle)
                .expect_err("settle binding mismatch must fail")
        ),
        "coordination_binding_mismatch"
    );
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-cancel-flow",
                "pm-2",
                PmCoordinationSettleOutcome::Completed,
                0,
                None,
            ))
            .expect_err("late completion after cancel request must fail")
        ),
        "coordination_cannot_complete"
    );
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-cancel-flow",
                "pm-2",
                PmCoordinationSettleOutcome::Aborted,
                1,
                None,
            ))
            .expect_err("abort before child reap must fail")
        ),
        "children_still_active"
    );
    let settled = db
        .settle_pm_coordination(settle_input(
            "proj-a",
            "t-cancel-flow",
            "pm-2",
            PmCoordinationSettleOutcome::Aborted,
            0,
            Some("reaped"),
        ))
        .expect("abort after reap");
    assert_eq!(settled.status, PmCoordinationStatus::Aborted);
    assert_eq!(settled.active_children, 0);
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-cancel-flow",
                "pm-2",
                PmCoordinationSettleOutcome::Aborted,
                1,
                None,
            ))
            .expect_err("aborted replay with mismatched remaining_children must fail")
        ),
        "children_count_mismatch"
    );

    db.claim_pm_coordination(native_claim("proj-a", "t-stale-complete", "pm-3", epoch))
        .expect("claim stale complete");
    db.mark_pm_coordination_dispatched(dispatch_input(
        "proj-a",
        "t-stale-complete",
        "pm-3",
        epoch,
        "req-sc",
        1,
    ))
    .expect("dispatch stale complete");
    db.set_estop(true).expect("estop bump 3");
    db.set_estop(false).expect("estop clear 3");
    assert_eq!(
        code_of(
            &db.settle_pm_coordination(settle_input(
                "proj-a",
                "t-stale-complete",
                "pm-3",
                PmCoordinationSettleOutcome::Completed,
                0,
                None,
            ))
            .expect_err("completion after epoch change must fail")
        ),
        "estop_epoch_changed"
    );
}

#[test]
fn host_harness_disabled_isolates_desk_without_blocking_native() {
    let db = open_memory();
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(desk_claim("proj-a", "t-off", "pm-1", 0, true))
                .expect_err("desk claim must fail when host harness disabled")
        ),
        "host_harness_disabled"
    );
    assert!(
        db.get_pm_coordination_claim("proj-a", "t-off")
            .expect("get")
            .is_none()
    );

    db.claim_pm_coordination(desk_claim("proj-a", "t-pre", "pm-1", 0, false))
        .expect("claim before disable");
    let mut off_dispatch = dispatch_input("proj-a", "t-pre", "pm-1", 0, "req-off", 1);
    off_dispatch.host_harness_disabled = true;
    assert_eq!(
        code_of(
            &db.mark_pm_coordination_dispatched(off_dispatch)
                .expect_err("desk dispatch must abort when host harness disabled")
        ),
        "host_harness_disabled"
    );
    assert_eq!(
        db.get_pm_coordination_claim("proj-a", "t-pre")
            .expect("get")
            .expect("exists")
            .status,
        PmCoordinationStatus::Aborted
    );

    let mut native_off = native_claim("proj-a", "t-native", "pm-2", 0);
    native_off.host_harness_disabled = true;
    db.claim_pm_coordination(native_off)
        .expect("verified native remains unaffected");
    let mut native_dispatch = dispatch_input("proj-a", "t-native", "pm-2", 0, "req-nat", 1);
    native_dispatch.host_harness_disabled = true;
    let dispatched = db
        .mark_pm_coordination_dispatched(native_dispatch)
        .expect("native dispatch allowed");
    assert_eq!(dispatched.coordinator, PmCoordinator::Native);
    assert_eq!(dispatched.status, PmCoordinationStatus::Dispatched);
}

#[test]
fn validation_and_sqlite_checks_reject_invalid_bindings_and_state() {
    let db = open_memory();

    let mut bad_digest = desk_claim("proj-a", "t-v", "pm-1", 0, false);
    bad_digest.binding_digest = "not-a-sha256".to_string();
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(bad_digest)
                .expect_err("bad digest")
        ),
        "invalid_binding_digest"
    );

    let mut bad_obs = native_claim("proj-a", "t-v", "pm-1", 0);
    bad_obs.observability = PmObservability::Unobservable;
    assert_eq!(
        code_of(&db.claim_pm_coordination(bad_obs).expect_err("unobservable")),
        "unobservable_when_spawn_enabled"
    );

    let mut bad_cancel = native_claim("proj-a", "t-v", "pm-1", 0);
    bad_cancel.cancel_scope = PmCancelScope::None;
    assert_eq!(
        code_of(&db.claim_pm_coordination(bad_cancel).expect_err("no cancel")),
        "cancel_scope_none_when_spawn_enabled"
    );

    let mut too_many = desk_claim("proj-a", "t-v", "pm-1", 0, false);
    too_many.max_children = 3;
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(too_many)
                .expect_err("max_children")
        ),
        "invalid_child_count"
    );

    let mut bad_denied = native_claim("proj-a", "t-v", "pm-1", 0);
    bad_denied.execution_mode = PmExecutionMode::DirectOnly;
    bad_denied.max_children = 1;
    assert_eq!(
        code_of(
            &db.claim_pm_coordination(bad_denied)
                .expect_err("direct_only nonzero children")
        ),
        "invalid_child_count"
    );

    let mut bad_gen = native_claim("proj-a", "t-v", "pm-1", 0);
    bad_gen.execution_generation = 0;
    assert_eq!(
        code_of(&db.claim_pm_coordination(bad_gen).expect_err("gen 0")),
        "invalid_execution_generation"
    );

    assert_check_constraint(
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_coordination_claims ( \
                    project_id, user_turn_id, pm_session_id, execution_generation, \
                    coordinator, status, execution_mode, decision_reason, observability, \
                    cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                    active_children, dispatched_count, created_at, updated_at \
                 ) VALUES ( \
                    'proj-a', 't-raw-1', 'pm-1', 1, 'native', 'claimed', 'host_exclusive', \
                    'native_verified', 'observable', 'turn_only', ?1, 0, 2, 0, 0, 't', 't' \
                 )",
                [DIGEST_A],
            )?;
            Ok(())
        }),
        "pm_coord_claims_coord_mode_chk",
    );

    assert_check_constraint(
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_coordination_claims ( \
                    project_id, user_turn_id, pm_session_id, execution_generation, \
                    coordinator, status, execution_mode, decision_reason, observability, \
                    cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                    active_children, dispatched_count, created_at, updated_at \
                 ) VALUES ( \
                    'proj-a', 't-raw-2', 'pm-1', 1, 'desk', 'dispatched', 'host_exclusive', \
                    'host_harness_verified', 'observable', 'turn_only', ?1, 0, 2, 1, 1, 't', 't' \
                 )",
                [DIGEST_A],
            )?;
            Ok(())
        }),
        "pm_coord_claims_dispatch_ts_chk",
    );

    assert_check_constraint(
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_coordination_claims ( \
                    project_id, user_turn_id, pm_session_id, execution_generation, \
                    coordinator, status, execution_mode, decision_reason, observability, \
                    cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                    active_children, dispatched_count, created_at, updated_at, dispatched_at \
                 ) VALUES ( \
                    'proj-a', 't-raw-3', 'pm-1', 1, 'desk', 'dispatched', 'host_exclusive', \
                    'host_harness_verified', 'observable', 'turn_only', ?1, 0, 1, 2, 1, 't', 't', 't' \
                 )",
                [DIGEST_A],
            )?;
            Ok(())
        }),
        "pm_coord_claims_active_children_chk",
    );

    let nul_padded_digest = format!("{DIGEST_A}\0extra");
    assert_check_constraint(
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_coordination_claims ( \
                    project_id, user_turn_id, pm_session_id, execution_generation, \
                    coordinator, status, execution_mode, decision_reason, observability, \
                    cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                    active_children, dispatched_count, created_at, updated_at \
                 ) VALUES ( \
                    'proj-a', 't-raw-4', 'pm-1', 1, 'native', 'claimed', 'native_exclusive', \
                    'native_verified', 'observable', 'turn_only', ?1, 0, 2, 0, 0, 't', 't' \
                 )",
                [nul_padded_digest],
            )?;
            Ok(())
        }),
        "pm_coord_claims_binding_chk",
    );

    assert_check_constraint(
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_coordination_claims ( \
                    project_id, user_turn_id, pm_session_id, execution_generation, \
                    coordinator, status, execution_mode, decision_reason, observability, \
                    cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                    active_children, dispatched_count, created_at, updated_at \
                 ) VALUES ( \
                    'proj-a', 't-raw-5', 'pm-1', 1, 'denied', 'claimed', 'direct_only', \
                    'unknown_capability', 'unknown', 'none', ?1, 0, 0, 0, 0, 't', 't' \
                 )",
                [DIGEST_A],
            )?;
            Ok(())
        }),
        "pm_coord_claims_status_state_chk",
    );

    assert_check_constraint(
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_coordination_claims ( \
                    project_id, user_turn_id, pm_session_id, execution_generation, \
                    coordinator, status, execution_mode, decision_reason, observability, \
                    cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                    active_children, dispatched_count, created_at, updated_at \
                 ) VALUES ( \
                    'proj-a', 't-raw-6', 'pm-1', 1, 'desk', 'dispatched', 'host_exclusive', \
                    'host_harness_verified', 'observable', 'turn_only', ?1, 0, 2, 1, 0, 't', 't' \
                 )",
                [DIGEST_A],
            )?;
            Ok(())
        }),
        "pm_coord_claims_status_state_chk",
    );

    assert_check_constraint(
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_coordination_claims ( \
                    project_id, user_turn_id, pm_session_id, execution_generation, \
                    coordinator, status, execution_mode, decision_reason, observability, \
                    cancel_scope, binding_digest, authorized_estop_epoch, max_children, \
                    active_children, dispatched_count, created_at, updated_at, dispatched_at \
                 ) VALUES ( \
                    'proj-a', 't-raw-7', 'pm-1', 1, 'desk', 'completed', 'host_exclusive', \
                    'host_harness_verified', 'observable', 'turn_only', ?1, 0, 2, 0, 1, 't', 't', 't' \
                 )",
                [DIGEST_A],
            )?;
            Ok(())
        }),
        "pm_coord_claims_status_state_chk",
    );
}
