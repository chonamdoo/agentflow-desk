use af_factory_core::{
    AbortCause, AutonomyMode, BoardRunCheck, BoardRunObs, CiStatus, Effect, FactoryLimits,
    GateReport, HeldPreviousStage, HeldReason, InboxKind, InboxPriority, IssueRef, ItemEvent,
    ItemStage, ItemState, LocalDay, LoopPhase, LoopState, Observations, PauseReason, PrRef,
    Rejected, RejectedReason, RunDesired, RunEndOutcome, StageData, StopReason, TrustKind,
    VerifySubstage, WORKER_REFUSED_CODE, WaitingKind, WorkType, admit_issue, next, plan,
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
        comment_policy_violations: 0,
        comment_policy_summary: Vec::new(),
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
            open_inbox: Some(InboxKind::ReadyToMerge),
            ..Observations::default()
        },
    );
    assert_eq!(
        resolve_effects,
        vec![Effect::ResolveInbox {
            item_id: "item-1".to_string(),
        }]
    );

    let mut item_verifying_gates = admit_issue(
        "item-v",
        sample_issue(11, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-v".to_string()),
    )
    .expect("intake verifying");
    item_verifying_gates = next(&item_verifying_gates, ItemEvent::StartInitiated).expect("init");
    item_verifying_gates = next(
        &item_verifying_gates,
        ItemEvent::StartAccepted {
            run: "run-v".to_string(),
        },
    )
    .expect("accepted");
    item_verifying_gates = next(
        &item_verifying_gates,
        ItemEvent::RunDone {
            sha: "sha-v".to_string(),
        },
    )
    .expect("done");
    item_verifying_gates = next(
        &item_verifying_gates,
        ItemEvent::Published {
            pr: PrRef {
                number: 77,
                url: "https://github.com/acme/demo/pull/77".to_string(),
                head_sha: "sha-v".to_string(),
            },
        },
    )
    .expect("published");
    let merged_from_gates = next(
        &item_verifying_gates,
        ItemEvent::MergedObserved {
            sha: "merge-v".to_string(),
            watch_main_ci: false,
            at: 3100,
        },
    )
    .expect("merged from verifying gates");
    assert_eq!(merged_from_gates.stage(), ItemStage::Merged);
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
                board_check: BoardRunCheck::Unchecked,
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
            board_check: BoardRunCheck::Unchecked,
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
                comment_policy_violations: 0,
                comment_policy_summary: Vec::new(),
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
            board_check: BoardRunCheck::Unchecked,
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
                open_inbox: Some(InboxKind::ReadyToMerge),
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

#[test]
fn retry_rejected_when_held_wraps_live_build_run() {
    let queued = admit_issue(
        "item-r1",
        sample_issue(50, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-50".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-50".to_string(),
        },
    )
    .expect("building");

    let held_needs_human = next(
        &building,
        ItemEvent::RunObserved {
            desired: RunDesired::Live,
            waiting: WaitingKind::Human,
        },
    )
    .expect("held needs_human");
    let held_item_budget = next(&building, ItemEvent::ItemBudgetExceeded { spent_usd: 15.0 })
        .expect("held item_budget");
    let held_issue_closed = next(&building, ItemEvent::IssueClosedObserved).expect("held closed");

    for held_live in [&held_needs_human, &held_item_budget, &held_issue_closed] {
        let err = next(
            held_live,
            ItemEvent::Retry {
                new_request_id: "req-50-retry".to_string(),
                board_check: BoardRunCheck::Unchecked,
            },
        )
        .expect_err("retry must reject while build run is live");
        assert_eq!(
            err,
            Rejected::LiveRunActive {
                run: "run-50".to_string(),
            }
        );
    }

    let ended = next(
        &held_item_budget,
        ItemEvent::RunEnded {
            outcome: RunEndOutcome::Failed,
            code: Some("budget_stop".to_string()),
        },
    )
    .expect("run ended");
    let retried_after_end = next(
        &ended,
        ItemEvent::Retry {
            new_request_id: "req-50-retry".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("retry after run ended");
    assert_eq!(retried_after_end.stage(), ItemStage::Queued);

    let verifying = next(
        &building,
        ItemEvent::RunDone {
            sha: "sha-50".to_string(),
        },
    )
    .expect("run done");
    let held_verifying_budget = next(
        &verifying,
        ItemEvent::ItemBudgetExceeded { spent_usd: 15.0 },
    )
    .expect("held verifying budget");
    let retried_verifying = next(
        &held_verifying_budget,
        ItemEvent::Retry {
            new_request_id: "req-50-v".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("retry allowed when verifying run already done");
    assert_eq!(retried_verifying.stage(), ItemStage::Queued);

    let ready = drive_to_ready(true);
    let held_ready_closed = next(&ready, ItemEvent::IssueClosedObserved).expect("held ready");
    let retried_ready = next(
        &held_ready_closed,
        ItemEvent::Retry {
            new_request_id: "req-ready-retry".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("retry allowed from held wrapping ready");
    assert_eq!(retried_ready.stage(), ItemStage::Queued);
}

#[test]
fn retry_from_held_unattached_build_requires_board_absence_confirmation() {
    let queued = admit_issue(
        "item-unattached",
        sample_issue(501, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-501".to_string()),
    )
    .expect("queued");
    let initiated = next(&queued, ItemEvent::StartInitiated).expect("initiated");
    let held_closed = next(&initiated, ItemEvent::IssueClosedObserved).expect("held closed");
    let held_budget = next(
        &initiated,
        ItemEvent::ItemBudgetExceeded { spent_usd: 10.0 },
    )
    .expect("held budget");

    let live_board_obs = Observations {
        board_run: Some(BoardRunObs {
            run: "run-501-orphan".to_string(),
            desired: RunDesired::Live,
            waiting: WaitingKind::None,
            done_sha: None,
            pr_url: None,
            pr_merged: false,
        }),
        ..Observations::default()
    };
    let no_run_obs = Observations::default();
    let aborted_board_obs = Observations {
        board_run: Some(BoardRunObs {
            run: "run-501-orphan".to_string(),
            desired: RunDesired::Aborted,
            waiting: WaitingKind::None,
            done_sha: None,
            pr_url: None,
            pr_merged: false,
        }),
        ..Observations::default()
    };

    for held in [&held_closed, &held_budget] {
        assert_eq!(
            next(
                held,
                ItemEvent::Retry {
                    new_request_id: "req-501-r1".to_string(),
                    board_check: BoardRunCheck::Unchecked,
                }
            ),
            Err(Rejected::UnconfirmedBuildRun)
        );
        assert_eq!(
            next(
                held,
                ItemEvent::Retry {
                    new_request_id: "req-501-r2".to_string(),
                    board_check: live_board_obs.board_run_check(),
                }
            ),
            Err(Rejected::LiveRunActive {
                run: "run-501-orphan".to_string(),
            })
        );
        let retried_absent = next(
            held,
            ItemEvent::Retry {
                new_request_id: "req-501-r3".to_string(),
                board_check: no_run_obs.board_run_check(),
            },
        )
        .expect("retry succeeds once board confirms no run");
        assert_eq!(retried_absent.stage(), ItemStage::Queued);

        let retried_aborted = next(
            held,
            ItemEvent::Retry {
                new_request_id: "req-501-r4".to_string(),
                board_check: aborted_board_obs.board_run_check(),
            },
        )
        .expect("retry succeeds once board confirms run is aborted");
        assert_eq!(retried_aborted.stage(), ItemStage::Queued);
    }
}

#[test]
fn kill_switch_aborts_every_held_live_build_regardless_of_reason() {
    let limits = limits_with_budget(50.0);
    let mut killed = active_loop();
    killed.project_kill_switch = true;

    let queued = admit_issue(
        "item-k1",
        sample_issue(51, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-51".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-51".to_string(),
        },
    )
    .expect("building");

    let held_needs_human = next(
        &building,
        ItemEvent::RunObserved {
            desired: RunDesired::Live,
            waiting: WaitingKind::Human,
        },
    )
    .expect("held needs_human");
    let held_item_budget = next(&building, ItemEvent::ItemBudgetExceeded { spent_usd: 20.0 })
        .expect("held item_budget");
    let held_issue_closed =
        next(&building, ItemEvent::IssueClosedObserved).expect("held issue_closed");

    for (idx, (held_live, expected_held_reason)) in [
        (held_needs_human, None),
        (held_item_budget, Some(HeldReason::ItemBudget)),
        (held_issue_closed, Some(HeldReason::IssueClosed)),
    ]
    .into_iter()
    .enumerate()
    {
        let effects = plan(&held_live, &killed, &limits, &Observations::default());
        assert_eq!(
            effects,
            vec![Effect::AfAbort {
                item_id: "item-k1".to_string(),
                run: "run-51".to_string(),
                cause: AbortCause::User,
            }]
        );
        let aborted = next(
            &held_live,
            ItemEvent::KillSwitchAborted {
                next_request_id: format!("req-51-after-{idx}"),
            },
        )
        .expect("kill_switch_aborted must accept every held live build");
        match expected_held_reason {
            None => {
                assert!(matches!(
                    aborted.data,
                    StageData::Queued {
                        resume_required: true,
                        ..
                    }
                ));
            }
            Some(reason) => {
                assert!(matches!(
                    &aborted.data,
                    StageData::Held {
                        reason: actual_reason,
                        previous,
                    } if *actual_reason == reason
                        && matches!(
                            previous.as_ref(),
                            HeldPreviousStage::Building {
                                run: None,
                                run_confirmed_absent: true,
                                ..
                            }
                        )
                ));
                assert!(matches!(
                    next(&aborted, ItemEvent::Resume),
                    Err(Rejected::InvalidTransition { .. })
                ));
                assert!(plan(&aborted, &killed, &limits, &Observations::default()).is_empty());
                assert!(
                    plan(
                        &aborted,
                        &active_loop(),
                        &limits,
                        &Observations {
                            open_inbox: Some(InboxKind::Held { reason }),
                            ..Observations::default()
                        },
                    )
                    .is_empty()
                );
                let expected_priority = if reason == HeldReason::ItemBudget {
                    InboxPriority::High
                } else {
                    InboxPriority::Normal
                };
                assert_eq!(
                    plan(&aborted, &active_loop(), &limits, &Observations::default()),
                    vec![Effect::RaiseInbox {
                        item_id: "item-k1".to_string(),
                        kind: InboxKind::Held { reason },
                        priority: expected_priority,
                    }]
                );
                let retried = next(
                    &aborted,
                    ItemEvent::Retry {
                        new_request_id: format!("req-51-retry-{idx}"),
                        board_check: BoardRunCheck::Unchecked,
                    },
                )
                .expect("human retry allowed after kill switch aborted the run");
                assert_eq!(retried.stage(), ItemStage::Queued);
            }
        }
    }

    let verifying = next(
        &building,
        ItemEvent::RunDone {
            sha: "sha-51".to_string(),
        },
    )
    .expect("done");
    let held_verifying_budget = next(
        &verifying,
        ItemEvent::ItemBudgetExceeded { spent_usd: 20.0 },
    )
    .expect("held verifying");
    assert!(
        plan(
            &held_verifying_budget,
            &killed,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );
    assert!(matches!(
        next(
            &held_verifying_budget,
            ItemEvent::KillSwitchAborted {
                next_request_id: "req-51-nope".to_string(),
            }
        ),
        Err(Rejected::InvalidTransition { .. })
    ));
}

#[test]
fn crash_recovery_after_start_initiated_not_blocked_by_own_build_slot() {
    let limits = limits_with_budget(20.0);
    assert_eq!(limits.max_concurrent_builds, 1);

    let queued = admit_issue(
        "item-crash",
        sample_issue(52, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-crash-52".to_string()),
    )
    .expect("queued");
    let building_no_run = next(&queued, ItemEvent::StartInitiated).expect("initiated");

    let mut restarted_loop = active_loop();
    restarted_loop.active_builds = 1;
    let effects = plan(
        &building_no_run,
        &restarted_loop,
        &limits,
        &Observations::default(),
    );
    assert_eq!(
        effects,
        vec![Effect::AfStart {
            item_id: "item-crash".to_string(),
            origin: "issue:52".to_string(),
            request_id: "req-crash-52".to_string(),
            title: "Fix issue #52".to_string(),
        }]
    );

    let mut crowded_loop = active_loop();
    crowded_loop.active_builds = 2;
    assert!(
        plan(
            &building_no_run,
            &crowded_loop,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );

    let mut zero_slot_limits = limits.clone();
    zero_slot_limits.max_concurrent_builds = 0;
    assert!(
        plan(
            &building_no_run,
            &restarted_loop,
            &zero_slot_limits,
            &Observations::default()
        )
        .is_empty()
    );

    let mut paused_loop = restarted_loop.clone();
    paused_loop.paused_reason = Some(PauseReason::DailyBudget);
    assert!(
        plan(
            &building_no_run,
            &paused_loop,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );
}

#[test]
fn boot_hold_and_estop_take_precedence_over_kill_switch() {
    let limits = limits_with_budget(50.0);
    let queued = admit_issue(
        "item-m07",
        sample_issue(53, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-53".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-53".to_string(),
        },
    )
    .expect("building");
    let held_budget =
        next(&building, ItemEvent::ItemBudgetExceeded { spent_usd: 25.0 }).expect("held budget");

    let mut boot_hold_and_kill = active_loop();
    boot_hold_and_kill.boot_hold = true;
    boot_hold_and_kill.global_kill_switch = true;
    boot_hold_and_kill.project_kill_switch = true;
    assert_eq!(
        boot_hold_and_kill.gate_stop_reason(),
        Some(StopReason::BootHold)
    );
    assert!(
        plan(
            &building,
            &boot_hold_and_kill,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );
    assert!(
        plan(
            &held_budget,
            &boot_hold_and_kill,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );

    let mut estop_and_kill = active_loop();
    estop_and_kill.estop = true;
    estop_and_kill.global_kill_switch = true;
    estop_and_kill.project_kill_switch = true;
    assert_eq!(estop_and_kill.gate_stop_reason(), Some(StopReason::Estop));
    assert!(
        plan(
            &building,
            &estop_and_kill,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );
    assert!(
        plan(
            &held_budget,
            &estop_and_kill,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );

    let mut disabled_and_kill = active_loop();
    disabled_and_kill.enabled = false;
    disabled_and_kill.project_kill_switch = true;
    assert_eq!(
        disabled_and_kill.gate_stop_reason(),
        Some(StopReason::Disabled)
    );
    assert!(
        plan(
            &building,
            &disabled_and_kill,
            &limits,
            &Observations::default()
        )
        .is_empty()
    );

    let mut only_kill = active_loop();
    only_kill.project_kill_switch = true;
    assert_eq!(
        only_kill.gate_stop_reason(),
        Some(StopReason::ProjectKillSwitch)
    );
    assert_eq!(
        plan(&building, &only_kill, &limits, &Observations::default()),
        vec![Effect::AfAbort {
            item_id: "item-m07".to_string(),
            run: "run-53".to_string(),
            cause: AbortCause::User,
        }]
    );
}

#[test]
fn inbox_entry_resolved_or_replaced_when_leaving_raising_stage() {
    let limits = limits_with_budget(50.0);
    let lp = active_loop();

    let ready = drive_to_ready(true);
    assert_eq!(
        plan(&ready, &lp, &limits, &Observations::default()),
        vec![Effect::RaiseInbox {
            item_id: "item-1".to_string(),
            kind: InboxKind::ReadyToMerge,
            priority: InboxPriority::Normal,
        }]
    );
    assert!(
        plan(
            &ready,
            &lp,
            &limits,
            &Observations {
                open_inbox: Some(InboxKind::ReadyToMerge),
                ..Observations::default()
            }
        )
        .is_empty()
    );

    let verifying_gates = next(
        &ready,
        ItemEvent::HeadMoved {
            sha: "sha-2".to_string(),
        },
    )
    .expect("head moved");
    assert_eq!(
        plan(
            &verifying_gates,
            &lp,
            &limits,
            &Observations {
                open_inbox: Some(InboxKind::ReadyToMerge),
                ..Observations::default()
            }
        ),
        vec![Effect::ResolveInbox {
            item_id: "item-1".to_string(),
        }]
    );

    let held_protected = next(
        &verifying_gates,
        ItemEvent::GatesEvaluated {
            report: GateReport {
                passed: false,
                head_sha: "sha-2".to_string(),
                reviewable_lines: 3,
                reviewable_files: 1,
                protected_paths: vec![".github/workflows/ci.yml".to_string()],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: Some(HeldReason::ProtectedPath),
                comment_policy_violations: 0,
                comment_policy_summary: Vec::new(),
            },
            at: 2500,
        },
    )
    .expect("held protected");
    assert_eq!(
        plan(
            &held_protected,
            &lp,
            &limits,
            &Observations {
                open_inbox: Some(InboxKind::ReadyToMerge),
                ..Observations::default()
            }
        ),
        vec![
            Effect::ResolveInbox {
                item_id: "item-1".to_string(),
            },
            Effect::RaiseInbox {
                item_id: "item-1".to_string(),
                kind: InboxKind::Held {
                    reason: HeldReason::ProtectedPath,
                },
                priority: InboxPriority::Normal,
            },
        ]
    );

    let held_issue_closed = next(&ready, ItemEvent::IssueClosedObserved).expect("direct held");
    assert_eq!(
        plan(
            &held_issue_closed,
            &lp,
            &limits,
            &Observations {
                open_inbox: Some(InboxKind::ReadyToMerge),
                ..Observations::default()
            }
        ),
        vec![
            Effect::ResolveInbox {
                item_id: "item-1".to_string(),
            },
            Effect::RaiseInbox {
                item_id: "item-1".to_string(),
                kind: InboxKind::Held {
                    reason: HeldReason::IssueClosed,
                },
                priority: InboxPriority::Normal,
            },
        ]
    );

    let retried_queued = next(
        &held_protected,
        ItemEvent::Retry {
            new_request_id: "req-retry-inbox".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("retry");
    assert_eq!(
        plan(
            &retried_queued,
            &lp,
            &limits,
            &Observations {
                open_inbox: Some(InboxKind::Held {
                    reason: HeldReason::ProtectedPath,
                }),
                ..Observations::default()
            }
        ),
        vec![
            Effect::ResolveInbox {
                item_id: "item-1".to_string(),
            },
            Effect::AfStart {
                item_id: "item-1".to_string(),
                origin: "issue:10".to_string(),
                request_id: "req-retry-inbox".to_string(),
                title: "Fix issue #10".to_string(),
            },
        ]
    );

    assert_eq!(
        plan(
            &ready,
            &lp,
            &limits,
            &Observations {
                open_inbox: Some(InboxKind::Held {
                    reason: HeldReason::CiRed,
                }),
                ..Observations::default()
            }
        ),
        vec![
            Effect::ResolveInbox {
                item_id: "item-1".to_string(),
            },
            Effect::RaiseInbox {
                item_id: "item-1".to_string(),
                kind: InboxKind::ReadyToMerge,
                priority: InboxPriority::Normal,
            },
        ]
    );
}

#[test]
fn head_moved_from_ready_preserves_original_run_done_sha() {
    let queued = admit_issue(
        "item-sha",
        sample_issue(54, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-54".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-54".to_string(),
        },
    )
    .expect("building");
    let verifying_pub = next(
        &building,
        ItemEvent::RunDone {
            sha: "done-sha-original".to_string(),
        },
    )
    .expect("run done");
    let verifying_gates = next(
        &verifying_pub,
        ItemEvent::Published {
            pr: PrRef {
                number: 54,
                url: "https://example.invalid/pr/54".to_string(),
                head_sha: "pr-head-1".to_string(),
            },
        },
    )
    .expect("published");
    let verifying_ci = next(
        &verifying_gates,
        ItemEvent::GatesEvaluated {
            report: passing_gate_report("pr-head-1"),
            at: 2000,
        },
    )
    .expect("gates");
    let ready = next(
        &verifying_ci,
        ItemEvent::CiObserved {
            status: CiStatus::Green,
        },
    )
    .expect("ready");
    assert!(matches!(
        &ready.data,
        StageData::Ready {
            done_sha,
            head_sha,
            ..
        } if done_sha == "done-sha-original" && head_sha == "pr-head-1"
    ));

    let moved_1 = next(
        &ready,
        ItemEvent::HeadMoved {
            sha: "pr-head-2".to_string(),
        },
    )
    .expect("head moved 1");
    assert!(matches!(
        &moved_1.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            done_sha,
            pr: Some(pr),
            ..
        } if done_sha == "done-sha-original" && pr.head_sha == "pr-head-2"
    ));

    let rechecked = next(
        &moved_1,
        ItemEvent::GatesEvaluated {
            report: passing_gate_report("pr-head-2"),
            at: 2500,
        },
    )
    .expect("rechecked");
    let ready_2 = next(
        &rechecked,
        ItemEvent::CiObserved {
            status: CiStatus::Green,
        },
    )
    .expect("ready 2");
    let moved_2 = next(
        &ready_2,
        ItemEvent::HeadMoved {
            sha: "pr-head-3".to_string(),
        },
    )
    .expect("head moved 2");
    assert!(matches!(
        &moved_2.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            done_sha,
            pr: Some(pr),
            ..
        } if done_sha == "done-sha-original" && pr.head_sha == "pr-head-3"
    ));
}

#[test]
fn model_conformance_retry_and_kill_switch_guard_table() {
    fn model_allows_retry(stage: ItemStage, has_live_run: bool) -> bool {
        match stage {
            ItemStage::Failed | ItemStage::Held | ItemStage::Verifying | ItemStage::Ready => {
                !has_live_run
            }
            _ => false,
        }
    }

    fn model_allows_rereview(stage: ItemStage, has_pr: bool, has_live_run: bool) -> bool {
        match stage {
            ItemStage::Verifying | ItemStage::Ready | ItemStage::Held => has_pr && !has_live_run,
            _ => false,
        }
    }

    fn model_kill_switch_emits_abort(
        is_unpublished_build: bool,
        has_live_run: bool,
        kill: bool,
        gate_hold: bool,
    ) -> bool {
        kill && !gate_hold && is_unpublished_build && has_live_run
    }

    fn model_kill_switch_aborted_target(
        stage: ItemStage,
        held_reason: Option<HeldReason>,
        is_unpublished_build: bool,
    ) -> Option<ItemStage> {
        if !is_unpublished_build {
            return None;
        }
        match (stage, held_reason) {
            (ItemStage::Building, _) | (ItemStage::Held, Some(HeldReason::NeedsHuman)) => {
                Some(ItemStage::Queued)
            }
            (ItemStage::Held, Some(HeldReason::ItemBudget | HeldReason::IssueClosed)) => {
                Some(ItemStage::Held)
            }
            _ => None,
        }
    }

    fn live_obs(run: &str) -> Observations {
        Observations {
            board_run: Some(BoardRunObs {
                run: run.to_string(),
                desired: RunDesired::Live,
                waiting: WaitingKind::None,
                done_sha: None,
                pr_url: None,
                pr_merged: false,
            }),
            ..Observations::default()
        }
    }

    fn finished_obs(run: &str, desired: RunDesired, pr_url: Option<&str>) -> Observations {
        Observations {
            board_run: Some(BoardRunObs {
                run: run.to_string(),
                desired,
                waiting: WaitingKind::None,
                done_sha: (desired == RunDesired::Done).then(|| "sha-60".to_string()),
                pr_url: pr_url.map(str::to_string),
                pr_merged: false,
            }),
            ..Observations::default()
        }
    }

    let limits = limits_with_budget(50.0);
    let queued = admit_issue(
        "item-conf",
        sample_issue(60, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-60".to_string()),
    )
    .expect("queued");
    let building_initiated = next(&queued, ItemEvent::StartInitiated).expect("initiated");
    let held_closed_unattached =
        next(&building_initiated, ItemEvent::IssueClosedObserved).expect("held closed unattached");
    let building_live = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-60".to_string(),
        },
    )
    .expect("building");
    let held_needs_human = next(
        &building_live,
        ItemEvent::RunObserved {
            desired: RunDesired::Live,
            waiting: WaitingKind::Human,
        },
    )
    .expect("held needs_human");
    let held_budget_live = next(
        &building_live,
        ItemEvent::ItemBudgetExceeded { spent_usd: 10.0 },
    )
    .expect("held budget live");
    let held_closed_live =
        next(&building_live, ItemEvent::IssueClosedObserved).expect("held closed live");
    let held_budget_after_kill = next(
        &held_budget_live,
        ItemEvent::KillSwitchAborted {
            next_request_id: "req-60-unused".to_string(),
        },
    )
    .expect("held budget after kill");
    let failed = next(
        &building_live,
        ItemEvent::RunEnded {
            outcome: RunEndOutcome::Failed,
            code: Some("review_limit".to_string()),
        },
    )
    .expect("failed");

    let verifying_done = next(
        &building_live,
        ItemEvent::RunDone {
            sha: "sha-60".to_string(),
        },
    )
    .expect("done");
    let held_budget_verifying = next(
        &verifying_done,
        ItemEvent::ItemBudgetExceeded { spent_usd: 10.0 },
    )
    .expect("held verifying");
    let ready = drive_to_ready(true);
    let held_closed_ready = next(&ready, ItemEvent::IssueClosedObserved).expect("held ready");

    struct Row<'a> {
        label: &'a str,
        item: &'a ItemState,
        obs: Observations,
        trace_unpublished_build: bool,
        held_reason: Option<HeldReason>,
    }

    let rows = [
        Row {
            label: "queued",
            item: &queued,
            obs: Observations::default(),
            trace_unpublished_build: false,
            held_reason: None,
        },
        Row {
            label: "building_initiated_orphan_live",
            item: &building_initiated,
            obs: live_obs("run-60-orphan"),
            trace_unpublished_build: true,
            held_reason: None,
        },
        Row {
            label: "building_initiated_no_board_run",
            item: &building_initiated,
            obs: Observations::default(),
            trace_unpublished_build: true,
            held_reason: None,
        },
        Row {
            label: "building_live",
            item: &building_live,
            obs: live_obs("run-60"),
            trace_unpublished_build: true,
            held_reason: None,
        },
        Row {
            label: "held_needs_human_live",
            item: &held_needs_human,
            obs: live_obs("run-60"),
            trace_unpublished_build: true,
            held_reason: Some(HeldReason::NeedsHuman),
        },
        Row {
            label: "held_budget_live",
            item: &held_budget_live,
            obs: live_obs("run-60"),
            trace_unpublished_build: true,
            held_reason: Some(HeldReason::ItemBudget),
        },
        Row {
            label: "held_closed_live",
            item: &held_closed_live,
            obs: live_obs("run-60"),
            trace_unpublished_build: true,
            held_reason: Some(HeldReason::IssueClosed),
        },
        Row {
            label: "held_closed_unattached_orphan_live",
            item: &held_closed_unattached,
            obs: live_obs("run-60-orphan"),
            trace_unpublished_build: true,
            held_reason: Some(HeldReason::IssueClosed),
        },
        Row {
            label: "held_closed_unattached_board_absent",
            item: &held_closed_unattached,
            obs: Observations::default(),
            trace_unpublished_build: true,
            held_reason: Some(HeldReason::IssueClosed),
        },
        Row {
            label: "held_budget_after_kill_abort",
            item: &held_budget_after_kill,
            obs: finished_obs("run-60", RunDesired::Aborted, None),
            trace_unpublished_build: false,
            held_reason: Some(HeldReason::ItemBudget),
        },
        Row {
            label: "failed",
            item: &failed,
            obs: Observations::default(),
            trace_unpublished_build: false,
            held_reason: None,
        },
        Row {
            label: "verifying_done",
            item: &verifying_done,
            obs: finished_obs("run-60", RunDesired::Done, None),
            trace_unpublished_build: false,
            held_reason: None,
        },
        Row {
            label: "held_budget_verifying",
            item: &held_budget_verifying,
            obs: finished_obs("run-60", RunDesired::Done, None),
            trace_unpublished_build: false,
            held_reason: Some(HeldReason::ItemBudget),
        },
        Row {
            label: "ready",
            item: &ready,
            obs: finished_obs(
                "run-1",
                RunDesired::Done,
                Some("https://example.invalid/pr/7"),
            ),
            trace_unpublished_build: false,
            held_reason: None,
        },
        Row {
            label: "held_closed_ready",
            item: &held_closed_ready,
            obs: finished_obs(
                "run-1",
                RunDesired::Done,
                Some("https://example.invalid/pr/7"),
            ),
            trace_unpublished_build: false,
            held_reason: Some(HeldReason::IssueClosed),
        },
    ];

    for row in rows {
        let has_live_run = row.obs.board_run.as_ref().is_some_and(BoardRunObs::is_live);

        let core_retry_ok = next(
            row.item,
            ItemEvent::Retry {
                new_request_id: "req-60-retry".to_string(),
                board_check: row.obs.board_run_check(),
            },
        )
        .is_ok();
        assert_eq!(
            core_retry_ok,
            model_allows_retry(row.item.stage(), has_live_run),
            "retry conformance mismatch on {}",
            row.label
        );

        let core_rereview_ok = next(
            row.item,
            ItemEvent::Rereview {
                board_check: row.obs.board_run_check(),
            },
        )
        .is_ok();
        assert_eq!(
            core_rereview_ok,
            model_allows_rereview(
                row.item.stage(),
                row.item.attached_pr().is_some(),
                has_live_run
            ),
            "rereview conformance mismatch on {}",
            row.label
        );

        let core_kill_aborted_stage = next(
            row.item,
            ItemEvent::KillSwitchAborted {
                next_request_id: "req-60-kill".to_string(),
            },
        )
        .ok()
        .map(|st| st.stage());
        assert_eq!(
            core_kill_aborted_stage,
            model_kill_switch_aborted_target(
                row.item.stage(),
                row.held_reason,
                row.trace_unpublished_build
            ),
            "kill_switch_aborted conformance mismatch on {}",
            row.label
        );

        for (kill, boot_hold, estop) in [
            (false, false, false),
            (true, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let mut lp = active_loop();
            lp.project_kill_switch = kill;
            lp.boot_hold = boot_hold;
            lp.estop = estop;
            let effects = plan(row.item, &lp, &limits, &row.obs);
            let core_emitted_abort = effects
                .iter()
                .any(|eff| matches!(eff, Effect::AfAbort { .. }));
            let expected_abort = model_kill_switch_emits_abort(
                row.trace_unpublished_build,
                has_live_run,
                kill,
                boot_hold || estop,
            );
            assert_eq!(
                core_emitted_abort, expected_abort,
                "kill switch plan conformance mismatch on {} (kill={kill}, boot_hold={boot_hold}, estop={estop})",
                row.label
            );
            if kill {
                assert!(
                    effects
                        .iter()
                        .all(|eff| matches!(eff, Effect::AfAbort { .. })),
                    "I6 violated on {}",
                    row.label
                );
            }
        }
    }

    assert_eq!(
        next(
            &held_closed_unattached,
            ItemEvent::Retry {
                new_request_id: "req-60-unchecked".to_string(),
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::UnconfirmedBuildRun)
    );

    let mut killed = active_loop();
    killed.project_kill_switch = true;
    assert_eq!(
        plan(
            &held_budget_live,
            &killed,
            &limits,
            &Observations::default()
        ),
        vec![Effect::AfAbort {
            item_id: "item-conf".to_string(),
            run: "run-60".to_string(),
            cause: AbortCause::User,
        }]
    );
    let still_held_budget = next(
        &held_budget_live,
        ItemEvent::KillSwitchAborted {
            next_request_id: "req-60-next".to_string(),
        },
    )
    .expect("kill aborted keeps held");
    assert!(matches!(
        still_held_budget.data,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            ..
        }
    ));
    assert!(matches!(
        next(&still_held_budget, ItemEvent::Resume),
        Err(Rejected::InvalidTransition { .. })
    ));
    assert_eq!(
        plan(
            &still_held_budget,
            &active_loop(),
            &limits,
            &Observations::default()
        ),
        vec![Effect::RaiseInbox {
            item_id: "item-conf".to_string(),
            kind: InboxKind::Held {
                reason: HeldReason::ItemBudget,
            },
            priority: InboxPriority::High,
        }]
    );

    let requeued_human = next(
        &held_needs_human,
        ItemEvent::KillSwitchAborted {
            next_request_id: "req-60-human-next".to_string(),
        },
    )
    .expect("kill aborted needs_human requeues");
    assert!(
        plan(
            &requeued_human,
            &active_loop(),
            &limits,
            &Observations::default()
        )
        .is_empty()
    );
    let resumed_human = next(&requeued_human, ItemEvent::Resume).expect("resume");
    assert_eq!(
        plan(
            &resumed_human,
            &active_loop(),
            &limits,
            &Observations::default()
        ),
        vec![Effect::AfStart {
            item_id: "item-conf".to_string(),
            origin: "issue:60".to_string(),
            request_id: "req-60-human-next".to_string(),
            title: "Fix issue #60".to_string(),
        }]
    );
}

#[test]
fn selected_provider_is_set_once_and_survives_retry() {
    let select = |provider: &str| ItemEvent::ProviderSelected {
        provider: provider.to_string(),
    };
    let queued = admit_issue(
        "item-60",
        sample_issue(60, "alice", 100),
        true,
        WorkType::Bug,
        Some("req-60".to_string()),
    )
    .expect("queued");
    assert_eq!(queued.provider, None);
    assert_eq!(
        next(&queued, select(" ")),
        Err(Rejected::EmptyField { field: "provider" })
    );
    let selected = next(&queued, select("first")).expect("selected");
    assert_eq!(selected.provider.as_deref(), Some("first"));
    assert_eq!(selected.data, queued.data);
    assert_eq!(
        next(&selected, select("second")),
        Err(Rejected::ProviderAlreadySelected {
            provider: "first".to_string()
        })
    );

    let building = next(&selected, ItemEvent::StartInitiated).expect("building");
    let failed = next(
        &building,
        ItemEvent::StartRefused {
            code: "dirty_leader".to_string(),
        },
    )
    .expect("failed");
    let retried = next(
        &failed,
        ItemEvent::Retry {
            new_request_id: "req-60b".to_string(),
            board_check: BoardRunCheck::default(),
        },
    )
    .expect("retried");
    assert_eq!(retried.provider.as_deref(), Some("first"));

    let old: ItemState = serde_json::from_value({
        let mut raw = serde_json::to_value(&queued).expect("json");
        assert!(
            raw.as_object_mut()
                .expect("object")
                .remove("provider")
                .is_none()
        );
        raw
    })
    .expect("item without a provider");
    assert_eq!(old, queued);
}

#[test]
fn start_deferred_returns_unattached_building_to_queued_preserving_request_id() {
    let queued = admit_issue(
        "item-61",
        sample_issue(61, "alice", 100),
        true,
        WorkType::Bug,
        Some("req-61".to_string()),
    )
    .expect("queued");
    let initiated = next(&queued, ItemEvent::StartInitiated).expect("initiated");
    for code in ["at_capacity", "busy", "on_hold", WORKER_REFUSED_CODE] {
        let deferred = next(
            &initiated,
            ItemEvent::StartDeferred {
                code: code.to_string(),
            },
        )
        .expect("transient start deferred");
        assert_eq!(
            deferred.data,
            StageData::Queued {
                request_id: "req-61".to_string(),
                resume_required: false,
            }
        );
        assert_eq!(deferred.last_request_id.as_deref(), Some("req-61"));
        assert_eq!(deferred.retry_count, 0);
    }

    assert_eq!(
        next(
            &initiated,
            ItemEvent::StartDeferred {
                code: "dirty_leader".to_string(),
            },
        ),
        Err(Rejected::NonTransientStartCode {
            code: "dirty_leader".to_string(),
        })
    );
    assert_eq!(
        next(
            &initiated,
            ItemEvent::StartDeferred {
                code: "   ".to_string(),
            },
        ),
        Err(Rejected::EmptyField { field: "code" })
    );
    assert!(matches!(
        next(
            &queued,
            ItemEvent::StartDeferred {
                code: "busy".to_string(),
            },
        ),
        Err(Rejected::InvalidTransition { .. })
    ));

    let attached = next(
        &initiated,
        ItemEvent::StartAccepted {
            run: "run-61".to_string(),
        },
    )
    .expect("attached");
    assert!(matches!(
        next(
            &attached,
            ItemEvent::StartDeferred {
                code: "busy".to_string(),
            },
        ),
        Err(Rejected::InvalidTransition { .. })
    ));

    let dismissed = next(&queued, ItemEvent::Dismiss).expect("dismissed");
    assert!(matches!(
        next(
            &dismissed,
            ItemEvent::StartDeferred {
                code: "busy".to_string(),
            },
        ),
        Err(Rejected::TerminalState { .. })
    ));
}

#[test]
fn held_comment_policy_and_gate_holds_recover_on_head_moved_without_failure_count_or_i5() {
    use af_factory_core::counts_as_consecutive_failure;

    let queued = admit_issue(
        "item-cp",
        sample_issue(88, "alice", 1000),
        true,
        WorkType::Feature,
        Some("req-88".to_string()),
    )
    .expect("queued");
    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-88".to_string(),
        },
    )
    .expect("building");
    let verifying_pub = next(
        &building,
        ItemEvent::RunDone {
            sha: "done-88".to_string(),
        },
    )
    .expect("run done");
    let verifying_gates = next(
        &verifying_pub,
        ItemEvent::Published {
            pr: PrRef {
                number: 88,
                url: "https://example.invalid/pr/88".to_string(),
                head_sha: "sha-bad".to_string(),
            },
        },
    )
    .expect("published");

    let held_cp = next(
        &verifying_gates,
        ItemEvent::GatesEvaluated {
            report: GateReport {
                passed: false,
                head_sha: "sha-bad".to_string(),
                reviewable_lines: 4,
                reviewable_files: 1,
                protected_paths: Vec::new(),
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: Some(HeldReason::CommentPolicy),
                comment_policy_violations: 1,
                comment_policy_summary: vec!["src/lib.rs:2 (explanatory_comment)".to_string()],
            },
            at: 2000,
        },
    )
    .expect("held comment policy");
    assert!(matches!(
        held_cp.data,
        StageData::Held {
            reason: HeldReason::CommentPolicy,
            ..
        }
    ));
    assert!(!counts_as_consecutive_failure(&held_cp));
    assert!(!held_cp.violates_auto_merge_exclusion());

    let lp = active_loop();
    let limits = limits_with_budget(20.0);
    assert_eq!(
        plan(&held_cp, &lp, &limits, &Observations::default()),
        vec![Effect::RaiseInbox {
            item_id: "item-cp".to_string(),
            kind: InboxKind::Held {
                reason: HeldReason::CommentPolicy,
            },
            priority: InboxPriority::Normal,
        }]
    );

    assert!(matches!(
        next(
            &held_cp,
            ItemEvent::HeadMoved {
                sha: "sha-bad".to_string(),
            },
        ),
        Err(Rejected::UnchangedHead { .. })
    ));

    let reverify = next(
        &held_cp,
        ItemEvent::HeadMoved {
            sha: "sha-clean".to_string(),
        },
    )
    .expect("head moved from held comment policy");
    assert!(matches!(
        &reverify.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            pr: Some(pr),
            gates: None,
            ..
        } if pr.head_sha == "sha-clean"
    ));

    let passed = next(
        &reverify,
        ItemEvent::GatesEvaluated {
            report: passing_gate_report("sha-clean"),
            at: 2500,
        },
    )
    .expect("passed after fix");
    let ready = next(
        &passed,
        ItemEvent::CiObserved {
            status: CiStatus::Green,
        },
    )
    .expect("ready");
    assert_eq!(ready.stage(), ItemStage::Ready);

    for reason in [HeldReason::TooLarge, HeldReason::DiffIncomplete] {
        let held_gate = next(
            &verifying_gates,
            ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: false,
                    head_sha: "sha-bad".to_string(),
                    reviewable_lines: 2000,
                    reviewable_files: 1,
                    protected_paths: Vec::new(),
                    diff_integrity: if reason == HeldReason::DiffIncomplete {
                        DiffIntegrity::Truncated
                    } else {
                        DiffIntegrity::Complete
                    },
                    failure_reason: Some(reason),
                    comment_policy_violations: 1,
                    comment_policy_summary: vec!["src/lib.rs:2 (explanatory_comment)".to_string()],
                },
                at: 2000,
            },
        )
        .expect("held gate");
        assert!(matches!(
            held_gate.data,
            StageData::Held { reason: actual, .. } if actual == reason
        ));
        let recovered = next(
            &held_gate,
            ItemEvent::HeadMoved {
                sha: "sha-clean".to_string(),
            },
        )
        .expect("recoverable gate hold");
        assert_eq!(recovered.stage(), ItemStage::Verifying);
    }

    let held_protected = next(
        &verifying_gates,
        ItemEvent::GatesEvaluated {
            report: GateReport {
                passed: false,
                head_sha: "sha-bad".to_string(),
                reviewable_lines: 2,
                reviewable_files: 1,
                protected_paths: vec![".github/workflows/ci.yml".to_string()],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: Some(HeldReason::ProtectedPath),
                comment_policy_violations: 1,
                comment_policy_summary: vec!["src/lib.rs:2 (explanatory_comment)".to_string()],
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
    assert!(matches!(
        next(
            &held_protected,
            ItemEvent::HeadMoved {
                sha: "sha-clean".to_string(),
            },
        ),
        Err(Rejected::InvalidTransition { .. })
    ));
}

#[test]
fn retry_rebuild_and_rereview_semantics_across_stages() {
    let queued = admit_issue(
        "item-retry-modes",
        sample_issue(91, "alice", 1000),
        true,
        WorkType::Bug,
        Some("req-91".to_string()),
    )
    .expect("queued");
    assert_eq!(
        next(
            &queued,
            ItemEvent::Rereview {
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::NoPrAttached)
    );
    assert!(matches!(
        next(
            &queued,
            ItemEvent::Retry {
                new_request_id: "req-91-q".to_string(),
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::InvalidTransition { .. })
    ));

    let building = next(
        &queued,
        ItemEvent::StartAccepted {
            run: "run-91".to_string(),
        },
    )
    .expect("building");
    assert_eq!(
        next(
            &building,
            ItemEvent::Retry {
                new_request_id: "req-91-b".to_string(),
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::LiveRunActive {
            run: "run-91".to_string(),
        })
    );
    assert_eq!(
        next(
            &building,
            ItemEvent::Rereview {
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::LiveRunActive {
            run: "run-91".to_string(),
        })
    );

    let verifying_pub = next(
        &building,
        ItemEvent::RunDone {
            sha: "sha-91".to_string(),
        },
    )
    .expect("verifying publish");
    assert_eq!(
        next(
            &verifying_pub,
            ItemEvent::Rereview {
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::NoPrAttached)
    );
    let rebuilt_from_pub = next(
        &verifying_pub,
        ItemEvent::Retry {
            new_request_id: "req-91-pub-rebuild".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("rebuild from verifying publish");
    assert_eq!(rebuilt_from_pub.stage(), ItemStage::Queued);
    assert_eq!(rebuilt_from_pub.retry_count, 1);

    let verifying_gates = next(
        &verifying_pub,
        ItemEvent::Published {
            pr: PrRef {
                number: 91,
                url: "https://example.invalid/pr/91".to_string(),
                head_sha: "sha-91".to_string(),
            },
        },
    )
    .expect("verifying gates");
    let verifying_ci = next(
        &verifying_gates,
        ItemEvent::GatesEvaluated {
            report: passing_gate_report("sha-91"),
            at: 2000,
        },
    )
    .expect("verifying ci");
    let rereview_from_ci = next(
        &verifying_ci,
        ItemEvent::Rereview {
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("rereview from verifying ci");
    assert!(matches!(
        &rereview_from_ci.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            gates: None,
            ci_wait_since: None,
            pr: Some(pr),
            ..
        } if pr.number == 91 && pr.head_sha == "sha-91"
    ));
    assert_eq!(rereview_from_ci.retry_count, 1);

    let ready = next(
        &verifying_ci,
        ItemEvent::CiObserved {
            status: CiStatus::Green,
        },
    )
    .expect("ready");
    let rereview_from_ready = next(
        &ready,
        ItemEvent::Rereview {
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("rereview from ready");
    assert!(matches!(
        &rereview_from_ready.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            gates: None,
            ci_wait_since: None,
            pr: Some(pr),
            ..
        } if pr.number == 91
    ));
    let rebuilt_from_ready = next(
        &ready,
        ItemEvent::Retry {
            new_request_id: "req-91-ready-rebuild".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("rebuild from ready");
    assert_eq!(rebuilt_from_ready.stage(), ItemStage::Queued);
    assert_eq!(rebuilt_from_ready.retry_count, 1);

    let held_ci_red = next(
        &verifying_ci,
        ItemEvent::CiObserved {
            status: CiStatus::Red,
        },
    )
    .expect("held ci_red");
    let rereview_from_held = next(
        &held_ci_red,
        ItemEvent::Rereview {
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("rereview from held with pr");
    assert!(matches!(
        &rereview_from_held.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            gates: None,
            pr: Some(pr),
            ..
        } if pr.number == 91
    ));

    let failed = next(
        &building,
        ItemEvent::RunEnded {
            outcome: RunEndOutcome::Failed,
            code: Some("review_limit".to_string()),
        },
    )
    .expect("failed");
    assert_eq!(
        next(
            &failed,
            ItemEvent::Rereview {
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::NoPrAttached)
    );

    let merged = next(
        &ready,
        ItemEvent::MergedObserved {
            sha: "merge-91".to_string(),
            watch_main_ci: false,
            at: 3000,
        },
    )
    .expect("merged");
    assert!(matches!(
        next(
            &merged,
            ItemEvent::Rereview {
                board_check: BoardRunCheck::Unchecked,
            }
        ),
        Err(Rejected::TerminalState { .. })
    ));
}

#[test]
fn spec_approval_lifecycle_blocks_build_until_approved_and_supports_changes_requested_retry() {
    let queued = admit_issue(
        "item-spec-1",
        sample_issue(101, "alice", 1000),
        true,
        WorkType::Feature,
        Some("req-spec-1".to_string()),
    )
    .expect("queued");

    let mut limits = limits_with_budget(25.0);
    limits.spec_approval = true;
    let lp = active_loop();

    assert_eq!(
        plan(&queued, &lp, &limits, &Observations::default()),
        vec![Effect::RequestSpec {
            item_id: "item-spec-1".to_string(),
        }]
    );

    let pending = next(
        &queued,
        ItemEvent::SpecRequested {
            requested_at: "2026-12-07T10:00:00Z".to_string(),
        },
    )
    .expect("spec requested");
    assert_eq!(pending.stage(), ItemStage::Building);
    assert!(pending.is_spec_pending());
    assert!(pending.is_spec_blocking_build());
    assert!(!pending.has_unconfirmed_build_run());

    let pending_effects = plan(&pending, &lp, &limits, &Observations::default());
    assert_eq!(
        pending_effects,
        vec![Effect::RaiseInbox {
            item_id: "item-spec-1".to_string(),
            kind: InboxKind::SpecApproval,
            priority: InboxPriority::Normal,
        }]
    );

    let changes = next(
        &pending,
        ItemEvent::SpecDecided {
            decision: af_factory_core::SpecDecision::ChangesRequested,
            by: "alice".to_string(),
            feedback: Some("split PR into smaller commits".to_string()),
            decided_at: "2026-12-07T10:05:00Z".to_string(),
        },
    )
    .expect("changes requested");
    assert_eq!(changes.stage(), ItemStage::Building);
    assert!(changes.is_spec_changes_requested());
    assert!(changes.is_spec_blocking_build());
    assert_eq!(changes.spec_approval.as_ref().map(|s| s.rounds), Some(1));
    assert_eq!(
        changes
            .spec_approval
            .as_ref()
            .and_then(|s| s.feedback.as_deref()),
        Some("split PR into smaller commits")
    );

    let changes_effects = plan(
        &changes,
        &lp,
        &limits,
        &Observations {
            open_inbox: Some(InboxKind::SpecApproval),
            ..Observations::default()
        },
    );
    assert_eq!(
        changes_effects,
        vec![
            Effect::ResolveInbox {
                item_id: "item-spec-1".to_string(),
            },
            Effect::RequestSpec {
                item_id: "item-spec-1".to_string(),
            },
        ]
    );

    let mut disabled_spec_limits = limits.clone();
    disabled_spec_limits.spec_approval = false;
    assert_eq!(
        plan(
            &changes,
            &lp,
            &disabled_spec_limits,
            &Observations {
                open_inbox: Some(InboxKind::SpecApproval),
                ..Observations::default()
            },
        ),
        vec![Effect::ResolveInbox {
            item_id: "item-spec-1".to_string(),
        }]
    );

    let mut paused_loop = lp.clone();
    paused_loop.paused_reason = Some(PauseReason::Failures);
    assert_eq!(
        plan(
            &changes,
            &paused_loop,
            &limits,
            &Observations {
                open_inbox: Some(InboxKind::SpecApproval),
                ..Observations::default()
            },
        ),
        vec![Effect::ResolveInbox {
            item_id: "item-spec-1".to_string(),
        }]
    );

    let pending_direct = next(
        &changes,
        ItemEvent::SpecRequested {
            requested_at: "2026-12-07T10:08:00Z".to_string(),
        },
    )
    .expect("direct spec revision re-request");
    assert!(pending_direct.is_spec_pending());
    assert_eq!(
        pending_direct.spec_approval.as_ref().map(|s| s.rounds),
        Some(1)
    );
    assert_eq!(
        pending_direct
            .spec_approval
            .as_ref()
            .and_then(|s| s.feedback.as_deref()),
        Some("split PR into smaller commits")
    );
    assert_eq!(
        pending_direct
            .spec_approval
            .as_ref()
            .and_then(|s| s.sent_at.as_deref()),
        Some("2026-12-07T10:08:00Z")
    );

    assert_eq!(
        next(
            &changes,
            ItemEvent::SpecDecided {
                decision: af_factory_core::SpecDecision::Approve,
                by: "alice".to_string(),
                feedback: None,
                decided_at: "2026-12-07T10:06:00Z".to_string(),
            }
        ),
        Err(Rejected::SpecNotPending)
    );

    assert_eq!(
        next(
            &pending,
            ItemEvent::StartAccepted {
                run: "run-premature".to_string(),
            }
        ),
        Err(Rejected::SpecApprovalRequired)
    );
    assert_eq!(
        next(
            &changes,
            ItemEvent::StartAccepted {
                run: "run-premature-rev".to_string(),
            }
        ),
        Err(Rejected::SpecApprovalRequired)
    );

    let auto_approved = next(
        &changes,
        ItemEvent::SpecDecided {
            decision: af_factory_core::SpecDecision::Approve,
            by: "auto".to_string(),
            feedback: None,
            decided_at: "2026-12-07T10:07:00Z".to_string(),
        },
    )
    .expect("auto-approve changes_requested when specApproval turned off");
    assert!(auto_approved.is_spec_approved());
    assert_eq!(
        auto_approved
            .spec_approval
            .as_ref()
            .and_then(|s| s.by.as_deref()),
        Some("auto")
    );
    assert_eq!(
        auto_approved
            .spec_approval
            .as_ref()
            .and_then(|s| s.feedback.as_deref()),
        Some("split PR into smaller commits")
    );

    let retried = next(
        &changes,
        ItemEvent::Retry {
            new_request_id: "req-spec-2".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("retry from changes_requested");
    assert_eq!(retried.stage(), ItemStage::Queued);
    assert_eq!(
        next(&retried, ItemEvent::StartInitiated),
        Err(Rejected::SpecApprovalRequired)
    );
    assert_eq!(
        next(
            &retried,
            ItemEvent::StartAccepted {
                run: "run-queued-rev".to_string(),
            }
        ),
        Err(Rejected::SpecApprovalRequired)
    );
    let queued_auto = next(
        &retried,
        ItemEvent::SpecDecided {
            decision: af_factory_core::SpecDecision::Approve,
            by: "auto".to_string(),
            feedback: None,
            decided_at: "2026-12-07T10:09:00Z".to_string(),
        },
    )
    .expect("auto-approve queued changes_requested");
    assert!(queued_auto.is_spec_approved());
    assert_eq!(
        queued_auto
            .spec_approval
            .as_ref()
            .and_then(|s| s.feedback.as_deref()),
        Some("split PR into smaller commits")
    );
    assert_eq!(
        plan(&retried, &lp, &limits, &Observations::default()),
        vec![Effect::RequestSpec {
            item_id: "item-spec-1".to_string(),
        }]
    );

    let pending_r2 = next(
        &retried,
        ItemEvent::SpecRequested {
            requested_at: "2026-12-07T10:10:00Z".to_string(),
        },
    )
    .expect("second spec request");
    assert_eq!(pending_r2.spec_approval.as_ref().map(|s| s.rounds), Some(1));
    assert_eq!(
        pending_r2
            .spec_approval
            .as_ref()
            .and_then(|s| s.sent_at.as_deref()),
        Some("2026-12-07T10:10:00Z")
    );

    let approved = next(
        &pending_r2,
        ItemEvent::SpecDecided {
            decision: af_factory_core::SpecDecision::Approve,
            by: "alice".to_string(),
            feedback: None,
            decided_at: "2026-12-07T10:12:00Z".to_string(),
        },
    )
    .expect("approved");
    assert!(approved.is_spec_approved());
    assert!(!approved.is_spec_blocking_build());

    let approved_effects = plan(
        &approved,
        &lp,
        &limits,
        &Observations {
            open_inbox: Some(InboxKind::SpecApproval),
            ..Observations::default()
        },
    );
    assert_eq!(
        approved_effects,
        vec![
            Effect::ResolveInbox {
                item_id: "item-spec-1".to_string(),
            },
            Effect::AfStart {
                item_id: "item-spec-1".to_string(),
                origin: "issue:101".to_string(),
                request_id: "req-spec-2".to_string(),
                title: "Fix issue #101".to_string(),
            },
        ]
    );
}

#[test]
fn auto_revise_tracks_fix_attempts_separately_and_enforces_hard_cap() {
    let legacy_json = serde_json::json!({
        "id": "legacy-revise-1",
        "issue": {
            "repo": "acme/demo",
            "number": 201,
            "title": "Legacy item",
            "author": "alice",
            "labels": [],
            "created_at": 100
        },
        "work_type": "bug",
        "trust": "trusted",
        "last_request_id": "req-legacy",
        "data": {
            "stage": "verifying",
            "substage": "ci",
            "run": "run-1",
            "done_sha": "sha1",
            "pr": {
                "number": 201,
                "url": "https://github.com/acme/demo/pull/201",
                "head_sha": "sha1"
            },
            "gates": {
                "passed": true,
                "head_sha": "sha1",
                "reviewable_lines": 5,
                "reviewable_files": 1,
                "protected_paths": [],
                "diff_integrity": "complete",
                "failure_reason": null
            },
            "ci_wait_since": 110
        }
    });
    let replayed: ItemState =
        serde_json::from_value(legacy_json).expect("legacy item deserializes without fixAttempts");
    assert_eq!(replayed.fix_attempts, 0);
    assert_eq!(replayed.retry_count, 0);
    assert_eq!(replayed.step(), "ci");

    let rev1 = next(
        &replayed,
        ItemEvent::ReviseRequested {
            new_request_id: "req-fix-1".to_string(),
            max_fix_attempts: 99,
            reason: Some("changes_requested".to_string()),
            feedback: None,
        },
    )
    .expect("first auto-revise allowed");
    assert_eq!(rev1.stage(), ItemStage::Queued);
    assert_eq!(rev1.step(), "queued");
    assert_eq!(rev1.fix_attempts, 1);
    assert_eq!(rev1.retry_count, 0);
    assert_eq!(rev1.last_request_id.as_deref(), Some("req-fix-1"));

    let mut round2_ci = rev1;
    round2_ci = next(&round2_ci, ItemEvent::StartInitiated).expect("start init r2");
    round2_ci = next(
        &round2_ci,
        ItemEvent::StartAccepted {
            run: "run-2".to_string(),
        },
    )
    .expect("start accepted r2");
    round2_ci = next(
        &round2_ci,
        ItemEvent::RunDone {
            sha: "sha2".to_string(),
        },
    )
    .expect("run done r2");
    assert_eq!(round2_ci.step(), "publishing");
    round2_ci = next(
        &round2_ci,
        ItemEvent::Published {
            pr: PrRef {
                number: 201,
                url: "https://github.com/acme/demo/pull/201".to_string(),
                head_sha: "sha2".to_string(),
            },
        },
    )
    .expect("published r2");
    assert_eq!(round2_ci.step(), "gates");
    round2_ci = next(
        &round2_ci,
        ItemEvent::GatesEvaluated {
            report: GateReport {
                passed: true,
                head_sha: "sha2".to_string(),
                reviewable_lines: 6,
                reviewable_files: 1,
                protected_paths: vec![],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: None,
                comment_policy_violations: 0,
                comment_policy_summary: vec![],
            },
            at: 200,
        },
    )
    .expect("gates r2");
    assert_eq!(round2_ci.step(), "ci");

    let rev2 = next(
        &round2_ci,
        ItemEvent::ReviseRequested {
            new_request_id: "req-fix-2".to_string(),
            max_fix_attempts: 99,
            reason: Some("changes_requested".to_string()),
            feedback: None,
        },
    )
    .expect("second auto-revise allowed");
    assert_eq!(rev2.fix_attempts, 2);
    assert_eq!(rev2.retry_count, 0);

    let mut round3_ci = rev2;
    round3_ci = next(&round3_ci, ItemEvent::StartInitiated).expect("start init r3");
    round3_ci = next(
        &round3_ci,
        ItemEvent::StartAccepted {
            run: "run-3".to_string(),
        },
    )
    .expect("start accepted r3");
    round3_ci = next(
        &round3_ci,
        ItemEvent::RunDone {
            sha: "sha3".to_string(),
        },
    )
    .expect("run done r3");
    round3_ci = next(
        &round3_ci,
        ItemEvent::Published {
            pr: PrRef {
                number: 201,
                url: "https://github.com/acme/demo/pull/201".to_string(),
                head_sha: "sha3".to_string(),
            },
        },
    )
    .expect("published r3");
    round3_ci = next(
        &round3_ci,
        ItemEvent::GatesEvaluated {
            report: GateReport {
                passed: true,
                head_sha: "sha3".to_string(),
                reviewable_lines: 7,
                reviewable_files: 1,
                protected_paths: vec![],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: None,
                comment_policy_violations: 0,
                comment_policy_summary: vec![],
            },
            at: 300,
        },
    )
    .expect("gates r3");

    let third_err = next(
        &round3_ci,
        ItemEvent::ReviseRequested {
            new_request_id: "req-fix-3".to_string(),
            max_fix_attempts: 99,
            reason: Some("changes_requested".to_string()),
            feedback: None,
        },
    );
    assert_eq!(
        third_err,
        Err(Rejected::FixAttemptsExhausted {
            fix_attempts: 2,
            max_fix_attempts: af_factory_core::MAX_FACTORY_FIX_ATTEMPTS,
        })
    );

    let escalated = next(
        &round3_ci,
        ItemEvent::ReviewEscalated {
            reason: HeldReason::NeedsHuman,
        },
    )
    .expect("escalates to needs_human");
    assert_eq!(escalated.stage(), ItemStage::Held);
    assert_eq!(escalated.step(), "held");
    assert_eq!(escalated.fix_attempts, 2);
    assert_eq!(escalated.retry_count, 0);
    assert_eq!(
        af_factory_core::desired_inbox(&escalated),
        Some((
            InboxKind::Held {
                reason: HeldReason::NeedsHuman
            },
            InboxPriority::Normal
        ))
    );

    let mut zero_cap_item = replayed;
    zero_cap_item.fix_attempts = 0;
    assert_eq!(
        next(
            &zero_cap_item,
            ItemEvent::ReviseRequested {
                new_request_id: "req-zero".to_string(),
                max_fix_attempts: 0,
                reason: None,
                feedback: None,
            }
        ),
        Err(Rejected::FixAttemptsExhausted {
            fix_attempts: 0,
            max_fix_attempts: 0,
        })
    );

    let mut bad_limits = FactoryLimits::default();
    assert_eq!(bad_limits.max_fix_attempts, 2);
    bad_limits.max_fix_attempts = 3;
    bad_limits.daily_budget_usd = Some(10.0);
    assert_eq!(
        af_factory_core::validate_limits_for_mode(AutonomyMode::SoftwareFactory, &bad_limits),
        Err(af_factory_core::LimitValidationError::InvalidMaxFixAttempts)
    );
    assert_eq!(bad_limits.effective_max_fix_attempts(), 2);

    let rev_with_fb = next(
        &round2_ci,
        ItemEvent::ReviseRequested {
            new_request_id: "req-fb-1".to_string(),
            max_fix_attempts: 2,
            reason: Some("changes_requested".to_string()),
            feedback: Some(af_factory_core::ReviseFeedback {
                round: 2,
                pr_number: 201,
                head_sha: "sha2".to_string(),
                findings: vec!["[major] src/lib.rs:5 - fix".to_string()],
            }),
        },
    )
    .expect("revise with feedback");
    assert!(rev_with_fb.is_revise_queued());
    let lp = LoopState {
        mode: AutonomyMode::SoftwareFactory,
        enabled: true,
        global_kill_switch: false,
        project_kill_switch: false,
        boot_hold: false,
        estop: false,
        paused_reason: None,
        current_day: LocalDay::new("2026-12-27"),
        spend_today_usd: 0.0,
        consecutive_failures: 0,
        active_builds: 0,
        open_prs: 1,
    };
    let max_one_pr = FactoryLimits {
        daily_budget_usd: Some(10.0),
        max_open_prs: 1,
        ..FactoryLimits::default()
    };
    assert!(
        plan(
            &rev_with_fb,
            &lp,
            &max_one_pr,
            &Observations {
                own_open_previous_pr: false,
                ..Observations::default()
            }
        )
        .is_empty(),
        "closed previous PR must obey maxOpenPrs"
    );
    assert!(
        plan(
            &rev_with_fb,
            &lp,
            &max_one_pr,
            &Observations {
                own_open_previous_pr: true,
                ..Observations::default()
            }
        )
        .iter()
        .any(|e| matches!(e, Effect::AfStart { .. })),
        "open own previous PR allows revise slot"
    );
    let manual_retry = next(
        &round2_ci,
        ItemEvent::Retry {
            new_request_id: "req-manual-after-pr".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("manual retry records previous run/pr and clears feedback");
    assert!(!manual_retry.is_revise_queued());
    assert!(manual_retry.revise_feedback.is_none());
    assert!(!manual_retry.previous_runs.is_empty());
    assert!(!manual_retry.previous_prs.is_empty());
}

#[test]
fn run_ended_preserves_failed_run_id_for_retry_cumulative_budget() {
    let base = ItemState::candidate("failed-run-cost", sample_issue(91, "maintainer", 100));
    let queued = next(
        &base,
        ItemEvent::IssueSeen {
            trusted: true,
            work_type: WorkType::Bug,
            request_id: Some("req-fail-1".to_string()),
        },
    )
    .expect("issue seen");
    let building = next(&queued, ItemEvent::StartInitiated).expect("start initiated");
    let attached = next(
        &building,
        ItemEvent::StartAccepted {
            run: "run-failed-1".to_string(),
        },
    )
    .expect("start accepted");
    let failed = next(
        &attached,
        ItemEvent::RunEnded {
            outcome: RunEndOutcome::Failed,
            code: Some("boom".to_string()),
        },
    )
    .expect("run ended");
    assert_eq!(failed.previous_runs, vec!["run-failed-1".to_string()]);
    assert_eq!(failed.all_run_ids(), vec!["run-failed-1".to_string()]);
    let retried = next(
        &failed,
        ItemEvent::Retry {
            new_request_id: "req-fail-2".to_string(),
            board_check: BoardRunCheck::Unchecked,
        },
    )
    .expect("retry after failed run");
    assert_eq!(retried.previous_runs, vec!["run-failed-1".to_string()]);
    assert_eq!(retried.all_run_ids(), vec!["run-failed-1".to_string()]);

    let mut held_building = attached.clone();
    held_building.data = StageData::Held {
        reason: HeldReason::NeedsHuman,
        previous: Box::new(HeldPreviousStage::Building {
            request_id: "req-fail-1".to_string(),
            run: Some("run-failed-1".to_string()),
            run_confirmed_absent: false,
        }),
    };
    let held_failed = next(
        &held_building,
        ItemEvent::RunEnded {
            outcome: RunEndOutcome::Failed,
            code: None,
        },
    )
    .expect("held run ended");
    assert_eq!(held_failed.previous_runs, vec!["run-failed-1".to_string()]);

    let ks_aborted = next(
        &attached,
        ItemEvent::KillSwitchAborted {
            next_request_id: "req-ks-2".to_string(),
        },
    )
    .expect("kill switch aborted");
    assert_eq!(ks_aborted.stage(), ItemStage::Queued);
    assert_eq!(ks_aborted.previous_runs, vec!["run-failed-1".to_string()]);
    assert_eq!(ks_aborted.all_run_ids(), vec!["run-failed-1".to_string()]);
}
