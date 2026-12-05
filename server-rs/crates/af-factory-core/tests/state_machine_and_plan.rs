use af_factory_core::{
    AbortCause, AutonomyMode, BoardRunObs, CiStatus, Effect, FactoryLimits, GateReport, HeldReason,
    InboxKind, InboxPriority, IssueRef, ItemEvent, ItemStage, ItemState, LocalDay, LoopPhase,
    LoopState, Observations, PauseReason, PrRef, Rejected, RejectedReason, RunDesired,
    RunEndOutcome, StageData, TrustKind, VerifySubstage, WaitingKind, WorkType, admit_issue, next,
    plan,
};
use af_review_gate::manifest::DiffIntegrity;

fn sample_issue(number: u64, author: &str, created_at: i64) -> IssueRef {
    IssueRef {
        repo: "org/repo".to_string(),
        number,
        title: format!("Fix issue #{number}"),
        author: author.to_string(),
        labels: vec!["bug".to_string()],
        created_at,
    }
}

fn active_loop() -> LoopState {
    LoopState {
        mode: AutonomyMode::SoftwareFactory,
        enabled: true,
        global_kill_switch: false,
        project_kill_switch: false,
        boot_hold: false,
        estop: false,
        paused_reason: None,
        current_day: LocalDay::new("2026-12-05"),
        spend_today_usd: 0.0,
        consecutive_failures: 0,
        active_builds: 0,
        open_prs: 0,
    }
}

fn limits_with_budget(daily: f64) -> FactoryLimits {
    FactoryLimits {
        daily_budget_usd: Some(daily),
        ..FactoryLimits::default()
    }
}

fn passing_gate_report(head_sha: &str) -> GateReport {
    GateReport {
        passed: true,
        head_sha: head_sha.to_string(),
        reviewable_lines: 42,
        reviewable_files: 2,
        protected_paths: Vec::new(),
        diff_integrity: DiffIntegrity::Complete,
        failure_reason: None,
    }
}

fn drive_to_ready(trusted: bool) -> ItemState {
    let mut item = admit_issue(
        "item-1",
        sample_issue(10, "alice", 1000),
        trusted,
        WorkType::Bug,
        trusted.then(|| "req-1".to_string()),
    )
    .expect("intake");
    if !trusted {
        item = next(
            &item,
            ItemEvent::Admitted {
                by: "owner".to_string(),
                work_type: WorkType::Bug,
                request_id: "req-1".to_string(),
            },
        )
        .expect("admit");
    }
    item = next(
        &item,
        ItemEvent::StartAccepted {
            run: "run-1".to_string(),
        },
    )
    .expect("start accepted");
    item = next(
        &item,
        ItemEvent::RunDone {
            sha: "sha-1".to_string(),
        },
    )
    .expect("run done");
    item = next(
        &item,
        ItemEvent::Published {
            pr: PrRef {
                number: 7,
                url: "https://example.invalid/pr/7".to_string(),
                head_sha: "sha-1".to_string(),
            },
        },
    )
    .expect("published");
    item = next(
        &item,
        ItemEvent::GatesEvaluated {
            report: passing_gate_report("sha-1"),
            at: 2000,
        },
    )
    .expect("gates");
    next(
        &item,
        ItemEvent::CiObserved {
            status: CiStatus::Green,
        },
    )
    .expect("ci green")
}

#[test]
fn happy_path_reaches_ready_and_merged() {
    let ready = drive_to_ready(true);
    assert_eq!(ready.stage(), ItemStage::Ready);
    assert_eq!(ready.origin(), "issue:10");
    assert_eq!(ready.trust, Some(TrustKind::Trusted));

    let effects = plan(
        &ready,
        &active_loop(),
        &limits_with_budget(20.0),
        &Observations::default(),
    );
    assert_eq!(
        effects,
        vec![Effect::RaiseInbox {
            item_id: "item-1".to_string(),
            kind: InboxKind::ReadyToMerge,
            priority: InboxPriority::Normal,
        }]
    );

    let merged = next(
        &ready,
        ItemEvent::MergedObserved {
            sha: "merge-1".to_string(),
            watch_main_ci: false,
            at: 3000,
        },
    )
    .expect("merged");
    assert_eq!(merged.stage(), ItemStage::Merged);
    assert!(merged.is_terminal());

    let resolve_effects = plan(
        &merged,
        &active_loop(),
        &limits_with_budget(20.0),
        &Observations {
            inbox_open: true,
            ..Observations::default()
        },
    );
    assert_eq!(
        resolve_effects,
        vec![Effect::ResolveInbox {
            item_id: "item-1".to_string(),
        }]
    );
}

#[test]
fn invariant_i1_terminal_states_reject_all_events() {
    let ready = drive_to_ready(true);
    let merged = next(
        &ready,
        ItemEvent::MergedObserved {
            sha: "m1".to_string(),
            watch_main_ci: false,
            at: 3000,
        },
    )
    .expect("merged");
    let rejected = next(&ready, ItemEvent::Dismiss).expect("dismiss");
    let watching = next(
        &ready,
        ItemEvent::MergedObserved {
            sha: "m1".to_string(),
            watch_main_ci: true,
            at: 3000,
        },
    )
    .expect("watching");
    let reverted = next(&watching, ItemEvent::RevertedObserved { revert_pr: 99 }).expect("revert");

    for terminal in [merged, rejected, reverted] {
        for event in [
            ItemEvent::Dismiss,
            ItemEvent::Retry {
                new_request_id: "req-99".to_string(),
            },
            ItemEvent::StartAccepted {
                run: "run-99".to_string(),
            },
            ItemEvent::RunDone {
                sha: "sha-99".to_string(),
            },
            ItemEvent::PrClosedObserved,
            ItemEvent::IssueClosedObserved,
            ItemEvent::Resume,
        ] {
            let err = next(&terminal, event).expect_err("terminal must reject");
            assert!(matches!(err, Rejected::TerminalState { .. }));
        }
    }
}

#[test]
fn invariant_i2_pre_persisted_request_id_prevents_duplicate_start_after_crash() {
    let queued = admit_issue(
        "item-2",
        sample_issue(11, "alice", 1000),
        true,
        WorkType::Feature,
        Some("req-fixed-1".to_string()),
    )
    .expect("queued");

    let start_effects = plan(
        &queued,
        &active_loop(),
        &limits_with_budget(10.0),
        &Observations::default(),
    );
    assert_eq!(
        start_effects,
        vec![Effect::AfStart {
            item_id: "item-2".to_string(),
            origin: "issue:11".to_string(),
            request_id: "req-fixed-1".to_string(),
            title: "Fix issue #11".to_string(),
        }]
    );

    let building_no_run = next(&queued, ItemEvent::StartInitiated).expect("initiated");

    let crash_before_start = plan(
        &building_no_run,
        &active_loop(),
        &limits_with_budget(10.0),
        &Observations::default(),
    );
    assert_eq!(crash_before_start, start_effects);

    let crash_after_start = plan(
        &building_no_run,
        &active_loop(),
        &limits_with_budget(10.0),
        &Observations {
            board_run: Some(BoardRunObs {
                run: "run-11".to_string(),
                desired: RunDesired::Live,
                waiting: WaitingKind::None,
                done_sha: None,
                pr_url: None,
                pr_merged: false,
            }),
            ..Observations::default()
        },
    );
    assert!(crash_after_start.is_empty());

    let adopted = next(
        &building_no_run,
        ItemEvent::StartAccepted {
            run: "run-11".to_string(),
        },
    )
    .expect("adopted");
    assert_eq!(adopted.active_run(), Some("run-11"));

    let failed = next(
        &adopted,
        ItemEvent::RunEnded {
            outcome: RunEndOutcome::Failed,
            code: Some("review_limit".to_string()),
        },
    )
    .expect("failed");
    let dup_err = next(
        &failed,
        ItemEvent::Retry {
            new_request_id: "req-fixed-1".to_string(),
        },
    )
    .expect_err("duplicate request_id must fail");
    assert_eq!(dup_err, Rejected::DuplicateRequestId);
}

#[test]
fn invariant_i3_requires_run_done_and_merged_observed() {
    let queued = admit_issue(
        "item-3",
        sample_issue(12, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-1".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-12".to_string(),
        },
    )
    .expect("building");

    let pub_err = next(
        &building,
        ItemEvent::Published {
            pr: PrRef {
                number: 1,
                url: "https://example.invalid/pr/1".to_string(),
                head_sha: "sha-1".to_string(),
            },
        },
    )
    .expect_err("cannot publish before RunDone");
    assert!(matches!(pub_err, Rejected::InvalidTransition { .. }));

    let merge_err = next(
        &building,
        ItemEvent::MergedObserved {
            sha: "sha-1".to_string(),
            watch_main_ci: false,
            at: 2000,
        },
    )
    .expect_err("cannot merge from building");
    assert!(matches!(merge_err, Rejected::InvalidTransition { .. }));

    let held_needs_human = next(
        &building,
        ItemEvent::RunObserved {
            desired: RunDesired::Live,
            waiting: WaitingKind::Human,
        },
    )
    .expect("held needs human");
    let merge_held_no_pr = next(
        &held_needs_human,
        ItemEvent::MergedObserved {
            sha: "sha-1".to_string(),
            watch_main_ci: false,
            at: 2000,
        },
    )
    .expect_err("held without PR cannot merge");
    assert_eq!(merge_held_no_pr, Rejected::NoPrAttached);
}

#[test]
fn invariant_i4_human_aborted_and_kill_switch_aborted_require_human_action() {
    let queued = admit_issue(
        "item-4",
        sample_issue(13, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-1".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-13".to_string(),
        },
    )
    .expect("building");

    let aborted = next(
        &building,
        ItemEvent::RunEnded {
            outcome: RunEndOutcome::Aborted,
            code: None,
        },
    )
    .expect("aborted");
    assert!(matches!(
        aborted.data,
        StageData::Failed {
            aborted_by_human: true,
            ..
        }
    ));
    assert!(
        plan(
            &aborted,
            &active_loop(),
            &limits_with_budget(20.0),
            &Observations::default()
        )
        .is_empty()
    );

    let kill_requeued = next(
        &building,
        ItemEvent::KillSwitchAborted {
            next_request_id: "req-2".to_string(),
        },
    )
    .expect("kill aborted");
    assert!(matches!(
        kill_requeued.data,
        StageData::Queued {
            resume_required: true,
            ..
        }
    ));
    assert!(
        plan(
            &kill_requeued,
            &active_loop(),
            &limits_with_budget(20.0),
            &Observations::default()
        )
        .is_empty()
    );
    assert_eq!(
        next(&kill_requeued, ItemEvent::StartInitiated),
        Err(Rejected::ResumeRequired)
    );
    assert_eq!(
        next(
            &kill_requeued,
            ItemEvent::StartAccepted {
                run: "run-new".to_string()
            }
        ),
        Err(Rejected::ResumeRequired)
    );

    let resumed = next(&kill_requeued, ItemEvent::Resume).expect("resume");
    let effects = plan(
        &resumed,
        &active_loop(),
        &limits_with_budget(20.0),
        &Observations::default(),
    );
    assert_eq!(
        effects,
        vec![Effect::AfStart {
            item_id: "item-4".to_string(),
            origin: "issue:13".to_string(),
            request_id: "req-2".to_string(),
            title: "Fix issue #13".to_string(),
        }]
    );
}

#[test]
fn invariant_i5_protected_and_admitted_never_auto_merge_eligible() {
    let admitted_ready = drive_to_ready(false);
    assert_eq!(admitted_ready.trust, Some(TrustKind::Admitted));
    assert!(!admitted_ready.is_auto_merge_eligible());
    assert!(admitted_ready.violates_auto_merge_exclusion());

    let queued = admit_issue(
        "item-5",
        sample_issue(14, "alice", 1000),
        true,
        WorkType::Chore,
        Some("req-1".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-14".to_string(),
        },
    )
    .expect("building");
    let verifying = next(
        &building,
        ItemEvent::RunDone {
            sha: "sha-1".to_string(),
        },
    )
    .expect("done");
    let gates_stage = next(
        &verifying,
        ItemEvent::Published {
            pr: PrRef {
                number: 14,
                url: "https://example.invalid/pr/14".to_string(),
                head_sha: "sha-1".to_string(),
            },
        },
    )
    .expect("published");
    let held_protected = next(
        &gates_stage,
        ItemEvent::GatesEvaluated {
            report: GateReport {
                passed: false,
                head_sha: "sha-1".to_string(),
                reviewable_lines: 5,
                reviewable_files: 1,
                protected_paths: vec![".github/workflows/ci.yml".to_string()],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: Some(HeldReason::ProtectedPath),
            },
            at: 2000,
        },
    )
    .expect("held protected");
    assert!(matches!(
        held_protected.data,
        StageData::Held {
            reason: HeldReason::ProtectedPath,
            ..
        }
    ));
    assert!(held_protected.protected_touched);
    assert!(!held_protected.is_auto_merge_eligible());
    assert!(held_protected.violates_auto_merge_exclusion());

    let retried = next(
        &held_protected,
        ItemEvent::Retry {
            new_request_id: "req-2".to_string(),
        },
    )
    .expect("retry");
    assert!(retried.violates_auto_merge_exclusion());
    assert!(!retried.is_auto_merge_eligible());
}

#[test]
fn invariant_i6_kill_switch_plan_emits_only_af_abort_for_unpublished_builds() {
    let mut killed = active_loop();
    killed.project_kill_switch = true;
    let limits = limits_with_budget(50.0);

    let queued = admit_issue(
        "q-1",
        sample_issue(20, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-20".to_string()),
    )
    .expect("queued");
    assert!(plan(&queued, &killed, &limits, &Observations::default()).is_empty());

    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-20".to_string(),
        },
    )
    .expect("building");
    let abort_effects = plan(&building, &killed, &limits, &Observations::default());
    assert_eq!(
        abort_effects,
        vec![Effect::AfAbort {
            item_id: "q-1".to_string(),
            run: "run-20".to_string(),
            cause: AbortCause::User,
        }]
    );

    let verifying_publish = next(
        &building,
        ItemEvent::RunDone {
            sha: "sha-20".to_string(),
        },
    )
    .expect("done");
    assert!(
        plan(
            &verifying_publish,
            &killed,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );

    let ready = drive_to_ready(true);
    assert!(plan(&ready, &killed, &limits, &Observations::default()).is_empty());

    let merged = next(
        &ready,
        ItemEvent::MergedObserved {
            sha: "m-20".to_string(),
            watch_main_ci: false,
            at: 3000,
        },
    )
    .expect("merged");
    assert!(
        plan(
            &merged,
            &killed,
            &limits,
            &Observations {
                inbox_open: true,
                ..Observations::default()
            }
        )
        .is_empty()
    );
}

#[test]
fn head_moved_reverts_ready_to_verifying_gates_and_requires_matching_head() {
    let ready = drive_to_ready(true);
    let moved = next(
        &ready,
        ItemEvent::HeadMoved {
            sha: "sha-2".to_string(),
        },
    )
    .expect("head moved");
    assert!(matches!(
        moved.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            gates: None,
            ..
        }
    ));

    let mismatch = next(
        &moved,
        ItemEvent::GatesEvaluated {
            report: passing_gate_report("sha-1"),
            at: 2500,
        },
    )
    .expect_err("stale gate head must fail");
    assert!(matches!(mismatch, Rejected::HeadMismatch { .. }));

    let rechecked = next(
        &moved,
        ItemEvent::GatesEvaluated {
            report: passing_gate_report("sha-2"),
            at: 2600,
        },
    )
    .expect("rechecked");
    let ready_again = next(
        &rechecked,
        ItemEvent::CiObserved {
            status: CiStatus::NoneAfterGrace,
        },
    )
    .expect("ready again");
    assert_eq!(ready_again.stage(), ItemStage::Ready);
}

#[test]
fn issue_closed_and_needs_human_and_item_budget_transitions() {
    let queued = admit_issue(
        "item-6",
        sample_issue(30, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-30".to_string()),
    )
    .expect("queued");
    let rejected_closed = next(&queued, ItemEvent::IssueClosedObserved).expect("issue closed");
    assert!(matches!(
        rejected_closed.data,
        StageData::Rejected {
            reason: RejectedReason::IssueClosed
        }
    ));

    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-30".to_string(),
        },
    )
    .expect("building");
    let held_human = next(
        &building,
        ItemEvent::RunObserved {
            desired: RunDesired::Live,
            waiting: WaitingKind::Human,
        },
    )
    .expect("needs human");
    assert_eq!(held_human.stage(), ItemStage::Held);
    let resumed_build = next(
        &held_human,
        ItemEvent::RunObserved {
            desired: RunDesired::Live,
            waiting: WaitingKind::None,
        },
    )
    .expect("back to building");
    assert_eq!(resumed_build.stage(), ItemStage::Building);

    let held_budget = next(
        &resumed_build,
        ItemEvent::ItemBudgetExceeded { spent_usd: 12.5 },
    )
    .expect("item budget");
    let effects = plan(
        &held_budget,
        &active_loop(),
        &limits_with_budget(20.0),
        &Observations::default(),
    );
    assert_eq!(
        effects,
        vec![Effect::RaiseInbox {
            item_id: "item-6".to_string(),
            kind: InboxKind::Held {
                reason: HeldReason::ItemBudget
            },
            priority: InboxPriority::High,
        }]
    );

    let held_closed = next(&resumed_build, ItemEvent::IssueClosedObserved).expect("held closed");
    assert!(matches!(
        held_closed.data,
        StageData::Held {
            reason: HeldReason::IssueClosed,
            ..
        }
    ));
}

#[test]
fn loop_phase_and_budget_pause_allow_in_flight_publish_but_block_new_starts() {
    let limits = limits_with_budget(10.0);
    let mut paused_loop = active_loop();
    paused_loop.spend_today_usd = 10.5;
    assert_eq!(
        paused_loop.effective_pause_reason(&limits),
        Some(PauseReason::DailyBudget)
    );

    let queued = admit_issue(
        "q-2",
        sample_issue(40, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-40".to_string()),
    )
    .expect("queued");
    assert!(plan(&queued, &paused_loop, &limits, &Observations::default()).is_empty());

    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-40".to_string(),
        },
    )
    .expect("building");
    let verifying = next(
        &building,
        ItemEvent::RunDone {
            sha: "sha-40".to_string(),
        },
    )
    .expect("done");
    assert_eq!(
        plan(&verifying, &paused_loop, &limits, &Observations::default()),
        vec![Effect::AfPublish {
            item_id: "q-2".to_string(),
            run: "run-40".to_string(),
        }]
    );

    assert_eq!(
        paused_loop.compute_phase(std::slice::from_ref(&verifying), &limits),
        LoopPhase::Paused
    );

    let next_day = paused_loop.roll_new_day(LocalDay::new("2026-12-06"));
    assert_eq!(next_day.spend_today_usd, 0.0);
    assert_eq!(next_day.effective_pause_reason(&limits), None);
    assert_eq!(
        next_day.compute_phase(&[verifying], &limits),
        LoopPhase::Verifying
    );
}
