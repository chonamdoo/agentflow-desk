use af_factory_core::checks::GateEvalInput;
use af_factory_core::{
    AutonomyMode, BoardRunCheck, CiCheckConclusion, CiCheckRun, CiSnapshot, CiStatus, EventRecord,
    FactoryLimits, GateReport, HeldReason, IssueRef, ItemCostRecord, ItemEvent, ItemStage,
    LimitValidationError, LocalDay, LoopPhase, LoopState, MAX_PROTECTED_GLOB_LEN,
    MAX_PROTECTED_GLOB_SEGMENTS, MAX_PROTECTED_GLOB_WILDCARDS, MAX_VISION_MARKDOWN_BYTES,
    MAX_VISION_PROTECTED_PATHS, MergedCommit, MetricsExtras, Observations, PauseReason, PrRef,
    REVERT_WINDOW_SECONDS, Rejected, RevertCommit, RunEndOutcome, VisionProtectedPathError,
    WorkType, admit_issue, check_protected_paths, classify_by_labels, compute_metrics,
    compute_metrics_with_extras, counts_as_consecutive_failure, evaluate_ci, evaluate_gates,
    evaluate_gates_with_vision, is_issue_eligible_for_intake, is_protected_path,
    is_protected_path_with_vision, is_transient_start_code, is_trusted_author,
    merge_vision_protected_paths, next, parse_reverted_sha_from_commit_message,
    parse_reverted_shas_from_commit_message, parse_vision_protected_paths, plan, shas_match,
    sort_queued_items, validate_limits_for_mode,
};
use af_review_gate::manifest::DiffIntegrity;
use af_review_gate::policy::GatePolicy;

fn make_single_file_diff(path: &str, added_lines: usize) -> String {
    let mut out = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{added_lines} @@\n"
    );
    for idx in 1..=added_lines {
        out.push_str(&format!("+line {idx}\n"));
    }
    out
}

fn make_multi_file_diff(count: usize) -> String {
    let mut out = String::new();
    for idx in 1..=count {
        let path = format!("src/mod_{idx}.rs");
        out.push_str(&make_single_file_diff(&path, 1));
    }
    out
}

#[test]
fn gate_detects_protected_paths_size_limits_and_truncated_diff() {
    let limits = FactoryLimits {
        daily_budget_usd: Some(25.0),
        protected_paths: vec!["infra/prod/**".to_string()],
        ..FactoryLimits::default()
    };
    let policy = GatePolicy::default();

    assert!(is_protected_path(
        ".agent-flow/arch-rules.toml",
        None,
        &limits
    ));
    assert!(is_protected_path(".github/workflows/ci.yml", None, &limits));
    assert!(is_protected_path("LICENSE", None, &limits));
    assert!(is_protected_path("LICENSE-APACHE", None, &limits));
    assert!(is_protected_path(
        "docs/VISION.md",
        Some("docs/VISION.md"),
        &limits
    ));
    assert!(is_protected_path("infra/prod/deploy.yaml", None, &limits));
    assert!(!is_protected_path(
        "src/lib.rs",
        Some("docs/VISION.md"),
        &limits
    ));

    let prot_diff = make_single_file_diff(".github/workflows/ci.yml", 2);
    let prot_report = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head1",
        diff_text: &prot_diff,
        expected_paths: None,
        diff_truncated: false,
        vision_path: Some("VISION.md"),
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 0,
        comment_policy_summary: &[],
    });
    assert!(!prot_report.passed);
    assert_eq!(prot_report.failure_reason, Some(HeldReason::ProtectedPath));
    assert_eq!(
        prot_report.protected_paths,
        vec![".github/workflows/ci.yml"]
    );

    let large_diff = make_single_file_diff("src/big.rs", 1_001);
    let large_report = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head2",
        diff_text: &large_diff,
        expected_paths: None,
        diff_truncated: false,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 0,
        comment_policy_summary: &[],
    });
    assert!(!large_report.passed);
    assert_eq!(large_report.failure_reason, Some(HeldReason::TooLarge));
    assert_eq!(large_report.reviewable_lines, 1_001);

    let many_files_diff = make_multi_file_diff(51);
    let many_files_report = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head3",
        diff_text: &many_files_diff,
        expected_paths: None,
        diff_truncated: false,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 0,
        comment_policy_summary: &[],
    });
    assert!(!many_files_report.passed);
    assert_eq!(many_files_report.failure_reason, Some(HeldReason::TooLarge));
    assert_eq!(many_files_report.reviewable_files, 51);

    let lockfile_plus_small = format!(
        "{}{}",
        make_single_file_diff("Cargo.lock", 1_500),
        make_single_file_diff("src/ok.rs", 10)
    );
    let lockfile_report = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head4",
        diff_text: &lockfile_plus_small,
        expected_paths: None,
        diff_truncated: false,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 0,
        comment_policy_summary: &[],
    });
    assert!(lockfile_report.passed);
    assert_eq!(lockfile_report.reviewable_files, 1);
    assert_eq!(lockfile_report.reviewable_lines, 10);

    let truncated_diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,4 @@\n+only one\n";
    let trunc_report = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head5",
        diff_text: truncated_diff,
        expected_paths: None,
        diff_truncated: false,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 0,
        comment_policy_summary: &[],
    });
    assert!(!trunc_report.passed);
    assert_eq!(trunc_report.diff_integrity, DiffIntegrity::Truncated);
    assert_eq!(
        trunc_report.failure_reason,
        Some(HeldReason::DiffIncomplete)
    );
}

#[test]
fn limits_validation_and_transient_codes_and_consecutive_failures() {
    let default_limits = FactoryLimits::default();
    assert_eq!(
        validate_limits_for_mode(AutonomyMode::SoftwareFactory, &default_limits),
        Err(LimitValidationError::DailyBudgetRequired)
    );
    assert_eq!(
        validate_limits_for_mode(AutonomyMode::DarkFactory, &default_limits),
        Err(LimitValidationError::DailyBudgetRequired)
    );
    assert!(validate_limits_for_mode(AutonomyMode::Assisted, &default_limits).is_ok());

    let auto_merge_limits = FactoryLimits {
        daily_budget_usd: Some(15.0),
        auto_merge: true,
        ..FactoryLimits::default()
    };
    assert_eq!(
        validate_limits_for_mode(AutonomyMode::SoftwareFactory, &auto_merge_limits),
        Err(LimitValidationError::AutoMergeUnavailable)
    );

    assert!(is_transient_start_code("busy"));
    assert!(is_transient_start_code("on_hold"));
    assert!(is_transient_start_code("at_capacity"));
    assert!(!is_transient_start_code("dirty_leader"));

    let queued = admit_issue(
        "t-1",
        IssueRef {
            repo: "org/repo".to_string(),
            number: 1,
            title: "t".to_string(),
            author: "a".to_string(),
            labels: Vec::new(),
            created_at: 10,
        },
        true,
        WorkType::Bug,
        Some("req-1".to_string()),
    )
    .expect("queued");
    assert_eq!(
        next(
            &queued,
            ItemEvent::StartRefused {
                code: "at_capacity".to_string()
            }
        ),
        Err(Rejected::TransientStartCode {
            code: "at_capacity".to_string()
        })
    );
    let permanent_fail = next(
        &queued,
        ItemEvent::StartRefused {
            code: "dirty_leader".to_string(),
        },
    )
    .expect("permanent refusal");
    assert!(counts_as_consecutive_failure(&permanent_fail));

    let limits = FactoryLimits {
        daily_budget_usd: Some(20.0),
        ..FactoryLimits::default()
    };
    let mut loop_state = LoopState {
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
    };
    loop_state = loop_state.record_failure_outcome(true, &limits);
    loop_state = loop_state.record_failure_outcome(true, &limits);
    assert_eq!(loop_state.effective_pause_reason(&limits), None);
    loop_state = loop_state.record_failure_outcome(true, &limits);
    assert_eq!(
        loop_state.effective_pause_reason(&limits),
        Some(PauseReason::Failures)
    );
    assert!(plan(&queued, &loop_state, &limits, &Observations::default()).is_empty());

    let resumed = loop_state.apply_resume();
    assert_eq!(resumed.consecutive_failures, 0);
    assert_eq!(resumed.effective_pause_reason(&limits), None);
}

#[test]
fn trust_intake_classification_ci_grace_and_queue_ordering() {
    let limits = FactoryLimits {
        daily_budget_usd: Some(10.0),
        trusted_authors: vec!["Maintainer".to_string()],
        ..FactoryLimits::default()
    };
    assert!(is_trusted_author("viewer", Some("Viewer"), &limits));
    assert!(is_trusted_author("maintainer", Some("viewer"), &limits));
    assert!(!is_trusted_author("stranger", Some("viewer"), &limits));
    assert!(!is_trusted_author("   ", Some("viewer"), &limits));

    let old_without_label = IssueRef {
        repo: "org/repo".to_string(),
        number: 1,
        title: "Old".to_string(),
        author: "viewer".to_string(),
        labels: Vec::new(),
        created_at: 500,
    };
    assert!(!is_issue_eligible_for_intake(&old_without_label, 1000));

    let old_with_label = IssueRef {
        labels: vec!["af-factory".to_string()],
        ..old_without_label.clone()
    };
    assert!(is_issue_eligible_for_intake(&old_with_label, 1000));
    assert_eq!(
        classify_by_labels(&["enhancement".to_string()]),
        Some(WorkType::Feature)
    );
    assert_eq!(classify_by_labels(&["unknown".to_string()]), None);

    let empty_ci = CiSnapshot::default();
    assert_eq!(
        evaluate_ci(&empty_ci, 1000, 1599, &limits),
        CiStatus::Pending
    );
    assert_eq!(
        evaluate_ci(&empty_ci, 1000, 1600, &limits),
        CiStatus::NoneAfterGrace
    );
    let red_ci = CiSnapshot {
        checks: vec![
            CiCheckRun {
                name: "lint".to_string(),
                conclusion: CiCheckConclusion::Success,
            },
            CiCheckRun {
                name: "test".to_string(),
                conclusion: CiCheckConclusion::Failure,
            },
        ],
    };
    assert_eq!(evaluate_ci(&red_ci, 1000, 1010, &limits), CiStatus::Red);

    let trusted_older = admit_issue(
        "i1",
        IssueRef {
            repo: "org/repo".to_string(),
            number: 1,
            title: "t1".to_string(),
            author: "viewer".to_string(),
            labels: Vec::new(),
            created_at: 100,
        },
        true,
        WorkType::Bug,
        Some("req-1".to_string()),
    )
    .expect("t1");
    let trusted_newer = admit_issue(
        "i2",
        IssueRef {
            repo: "org/repo".to_string(),
            number: 2,
            title: "t2".to_string(),
            author: "viewer".to_string(),
            labels: Vec::new(),
            created_at: 200,
        },
        true,
        WorkType::Bug,
        Some("req-2".to_string()),
    )
    .expect("t2");
    let ignored = admit_issue(
        "i3",
        IssueRef {
            repo: "org/repo".to_string(),
            number: 3,
            title: "t3".to_string(),
            author: "stranger".to_string(),
            labels: Vec::new(),
            created_at: 300,
        },
        false,
        WorkType::Bug,
        None,
    )
    .expect("ignored");
    assert_eq!(ignored.stage(), ItemStage::Ignored);
    let admitted = next(
        &ignored,
        ItemEvent::Admitted {
            by: "owner".to_string(),
            work_type: WorkType::Bug,
            request_id: "req-3".to_string(),
        },
    )
    .expect("admitted");

    let items = vec![trusted_newer, trusted_older, admitted];
    let sorted: Vec<&str> = sort_queued_items(&items)
        .into_iter()
        .map(|i| i.id.as_str())
        .collect();
    assert_eq!(sorted, vec!["i3", "i1", "i2"]);
}

#[test]
fn gatekeepers_boot_hold_and_estop_stop_plan_and_loop_phase() {
    let limits = FactoryLimits {
        daily_budget_usd: Some(10.0),
        ..FactoryLimits::default()
    };
    let queued = admit_issue(
        "g-1",
        IssueRef {
            repo: "org/repo".to_string(),
            number: 1,
            title: "t".to_string(),
            author: "viewer".to_string(),
            labels: Vec::new(),
            created_at: 100,
        },
        true,
        WorkType::Bug,
        Some("req-1".to_string()),
    )
    .expect("queued");

    for (boot_hold, estop) in [(true, false), (false, true)] {
        let state = LoopState {
            mode: AutonomyMode::SoftwareFactory,
            enabled: true,
            global_kill_switch: false,
            project_kill_switch: false,
            boot_hold,
            estop,
            paused_reason: None,
            current_day: LocalDay::new("2026-12-05"),
            spend_today_usd: 0.0,
            consecutive_failures: 0,
            active_builds: 0,
            open_prs: 0,
        };
        assert_eq!(state.compute_phase(&[], &limits), LoopPhase::Stopped);
        assert!(plan(&queued, &state, &limits, &Observations::default()).is_empty());
    }
}

#[test]
fn metrics_computes_revert_rate_first_try_rate_latency_and_costs() {
    assert_eq!(
        parse_reverted_sha_from_commit_message(
            "Revert \"feat\"\n\nThis reverts commit AABBCCDD1122.\n"
        ),
        Some("aabbccdd1122".to_string())
    );
    assert_eq!(
        parse_reverted_sha_from_commit_message("Regular commit message"),
        None
    );

    let events = vec![
        EventRecord {
            item_id: "i1".to_string(),
            seq: 1,
            event: ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("r1".to_string()),
            },
            at: 1000,
        },
        EventRecord {
            item_id: "i1".to_string(),
            seq: 2,
            event: ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: "s1".to_string(),
                    reviewable_lines: 120,
                    reviewable_files: 3,
                    protected_paths: Vec::new(),
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: Vec::new(),
                },
                at: 1100,
            },
            at: 1100,
        },
        EventRecord {
            item_id: "i1".to_string(),
            seq: 3,
            event: ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            at: 1300,
        },
        EventRecord {
            item_id: "i2".to_string(),
            seq: 1,
            event: ItemEvent::Admitted {
                by: "owner".to_string(),
                work_type: WorkType::Feature,
                request_id: "r2".to_string(),
            },
            at: 2000,
        },
        EventRecord {
            item_id: "i2".to_string(),
            seq: 2,
            event: ItemEvent::RunEnded {
                outcome: RunEndOutcome::Failed,
                code: None,
            },
            at: 2100,
        },
        EventRecord {
            item_id: "i2".to_string(),
            seq: 3,
            event: ItemEvent::Retry {
                new_request_id: "r2b".to_string(),
                board_check: BoardRunCheck::Unchecked,
            },
            at: 2200,
        },
        EventRecord {
            item_id: "i2".to_string(),
            seq: 4,
            event: ItemEvent::Published {
                pr: PrRef {
                    number: 2,
                    url: "https://example.invalid/pr/2".to_string(),
                    head_sha: "s2".to_string(),
                },
            },
            at: 2400,
        },
        EventRecord {
            item_id: "i2".to_string(),
            seq: 5,
            event: ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: "s2".to_string(),
                    reviewable_lines: 80,
                    reviewable_files: 2,
                    protected_paths: Vec::new(),
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: Vec::new(),
                },
                at: 2450,
            },
            at: 2450,
        },
        EventRecord {
            item_id: "i2".to_string(),
            seq: 6,
            event: ItemEvent::CiObserved {
                status: CiStatus::NoneAfterGrace,
            },
            at: 2600,
        },
    ];

    let merged = vec![
        MergedCommit {
            item_id: "i1".to_string(),
            merge_sha: "aabbccdd11223344".to_string(),
            merged_at: 5000,
        },
        MergedCommit {
            item_id: "i2".to_string(),
            merge_sha: "eeff001122334455".to_string(),
            merged_at: 5000,
        },
    ];

    let reverts = vec![
        RevertCommit {
            reverted_sha: "aabbccdd1122".to_string(),
            reverted_at: 5000 + REVERT_WINDOW_SECONDS,
        },
        RevertCommit {
            reverted_sha: "eeff00112233".to_string(),
            reverted_at: 5000 + REVERT_WINDOW_SECONDS + 1,
        },
    ];

    let costs = vec![
        ItemCostRecord {
            item_id: "i1".to_string(),
            cost_usd: 1.25,
        },
        ItemCostRecord {
            item_id: "i2".to_string(),
            cost_usd: 2.75,
        },
    ];

    let summary = compute_metrics(&events, &merged, &reverts, &costs);
    assert_eq!(summary.total_items, 2);
    assert_eq!(summary.attempted_count, 2);
    assert_eq!(summary.merged_count, 2);
    assert_eq!(summary.reverted_within_14d_count, 1);
    assert_eq!(summary.revert_rate_14d, Some(0.5));
    assert_eq!(summary.ready_count, 2);
    assert_eq!(summary.first_try_ready_count, 1);
    assert_eq!(summary.first_try_pass_rate, Some(0.5));
    assert_eq!(summary.human_interventions, 2);
    assert_eq!(summary.intake_to_ready_seconds, vec![300, 600]);
    assert_eq!(summary.median_intake_to_ready_seconds, Some(450));
    assert_eq!(summary.total_reviewable_lines, 200);
    assert_eq!(summary.total_reviewable_files, 5);
    assert!((summary.total_cost_usd - 4.0).abs() < 1e-9);

    let encoded = serde_json::to_string(&summary).expect("serialize metrics");
    let decoded: af_factory_core::FactoryMetrics =
        serde_json::from_str(&encoded).expect("deserialize metrics");
    assert_eq!(decoded, summary);
}

#[test]
fn first_try_pass_rate_counts_from_start_initiated_not_admitted() {
    let mut admitted_events = Vec::new();
    for idx in 1..=20u64 {
        let item_id = format!("admitted-{idx}");
        admitted_events.push(EventRecord {
            item_id: item_id.clone(),
            seq: 1,
            event: ItemEvent::Admitted {
                by: "owner".to_string(),
                work_type: WorkType::Bug,
                request_id: format!("req-a-{idx}"),
            },
            at: 1000,
        });
        if idx == 1 {
            admitted_events.push(EventRecord {
                item_id: item_id.clone(),
                seq: 2,
                event: ItemEvent::StartInitiated,
                at: 1100,
            });
            admitted_events.push(EventRecord {
                item_id,
                seq: 3,
                event: ItemEvent::CiObserved {
                    status: CiStatus::Green,
                },
                at: 1500,
            });
        }
    }

    let admitted_summary = compute_metrics(&admitted_events, &[], &[], &[]);
    assert_eq!(admitted_summary.total_items, 20);
    assert_eq!(admitted_summary.attempted_count, 1);
    assert_eq!(admitted_summary.ready_count, 1);
    assert_eq!(admitted_summary.first_try_ready_count, 1);
    let admitted_rate = admitted_summary.first_try_pass_rate.expect("rate present");
    assert!(
        (admitted_rate - 1.0).abs() < 1e-12,
        "expected 1.0, got {admitted_rate}"
    );

    let mut started_events = Vec::new();
    for idx in 1..=10u64 {
        let item_id = format!("item-{idx}");
        started_events.push(EventRecord {
            item_id: item_id.clone(),
            seq: 1,
            event: ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some(format!("req-{idx}")),
            },
            at: 1000,
        });
        started_events.push(EventRecord {
            item_id: item_id.clone(),
            seq: 2,
            event: ItemEvent::StartInitiated,
            at: 1100,
        });
        if idx == 1 {
            started_events.push(EventRecord {
                item_id,
                seq: 3,
                event: ItemEvent::CiObserved {
                    status: CiStatus::Green,
                },
                at: 1500,
            });
        } else {
            started_events.push(EventRecord {
                item_id,
                seq: 3,
                event: ItemEvent::RunEnded {
                    outcome: RunEndOutcome::Failed,
                    code: Some("review_limit".to_string()),
                },
                at: 1500,
            });
        }
    }
    for idx in 11..=15u64 {
        started_events.push(EventRecord {
            item_id: format!("queued-only-{idx}"),
            seq: 1,
            event: ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some(format!("req-{idx}")),
            },
            at: 1000,
        });
    }
    for idx in 16..=17u64 {
        started_events.push(EventRecord {
            item_id: format!("ignored-{idx}"),
            seq: 1,
            event: ItemEvent::IssueSeen {
                trusted: false,
                work_type: WorkType::Bug,
                request_id: None,
            },
            at: 1000,
        });
    }

    let started_summary = compute_metrics(&started_events, &[], &[], &[]);
    assert_eq!(started_summary.total_items, 17);
    assert_eq!(started_summary.attempted_count, 10);
    assert_eq!(started_summary.ready_count, 1);
    assert_eq!(started_summary.first_try_ready_count, 1);
    let started_rate = started_summary.first_try_pass_rate.expect("rate present");
    assert!(
        (started_rate - 0.1).abs() < 1e-12,
        "expected 0.1, got {started_rate}"
    );
}

#[test]
fn revert_sha_matching_handles_abbreviated_vs_full_and_rejects_short_prefixes() {
    let full = "aabbccdd11223344556677889900aabbccdd1122";
    let abbr12 = "aabbccdd1122";
    let short11 = "aabbccdd112";

    assert!(shas_match(full, full));
    assert!(shas_match(full, abbr12));
    assert!(shas_match(abbr12, full));
    assert!(shas_match("AABBCCDD1122", full));
    assert!(!shas_match(full, "a"));
    assert!(!shas_match(full, short11));
    assert!(!shas_match(short11, full));
    assert!(!shas_match("zzzzzzzzzzzz", "zzzzzzzzzzzz"));

    let merged = vec![
        MergedCommit {
            item_id: "i-abbr".to_string(),
            merge_sha: abbr12.to_string(),
            merged_at: 5000,
        },
        MergedCommit {
            item_id: "i-full".to_string(),
            merge_sha: "11223344556677889900aabbccdd112233445566".to_string(),
            merged_at: 5000,
        },
        MergedCommit {
            item_id: "i-short-no-match".to_string(),
            merge_sha: "deadbeef00112233445566778899aabbccddeeff".to_string(),
            merged_at: 5000,
        },
    ];
    let reverts = vec![
        RevertCommit {
            reverted_sha: full.to_string(),
            reverted_at: 6000,
        },
        RevertCommit {
            reverted_sha: "112233445566".to_string(),
            reverted_at: 6000,
        },
        RevertCommit {
            reverted_sha: "d".to_string(),
            reverted_at: 6000,
        },
        RevertCommit {
            reverted_sha: "deadbeef001".to_string(),
            reverted_at: 6000,
        },
    ];

    let summary = compute_metrics(&[], &merged, &reverts, &[]);
    assert_eq!(summary.merged_count, 3);
    assert_eq!(summary.reverted_within_14d_count, 2);
}

#[test]
fn vision_protected_paths_parser_handles_korean_english_fences_annotations_and_stops_at_next_heading()
 {
    let markdown = "\
# 목표
- 일반 기능 개발

```markdown
# Protected Paths
- decoy-in-example-fence/**
```

<!--
# 수정 금지 경로
- decoy-in-html-comment/**
-->

# 수정 금지 경로
아래 경로는 공장 자동 수정에서 보호됩니다.
- auth/** # 인증 모듈
- `billing/**` — 결제 핵심 경로
* `payments/*.rs` (결제 스크립트)
+ ./secrets/ <!-- inline comment -->
-
- ``
- # comment bullet
- <!-- only comment -->
```gitignore
# inside fence comment
crypto/** # hash utilities
- tokens/**
```
---

# 품질 기준
- not-protected/**

## Protected Paths ##
#42 incident freeze: keep infra keys locked
- `infra/keys/**`: production keys
~~~
ops/deploy/**
~~~

# Unprotected Paths
- should-not-match/**

# Non-Protected
- also-not-match/**

# Not-Protected Paths
- still-not-match/**

## 보호 영역
- legal/** - 법무 검토 필수
- `auth/**`
";

    let parsed = parse_vision_protected_paths(markdown).expect("parse valid vision markdown");
    assert_eq!(
        parsed,
        vec![
            "auth/**",
            "billing/**",
            "payments/*.rs",
            "secrets/**",
            "crypto/**",
            "tokens/**",
            "infra/keys/**",
            "ops/deploy/**",
            "legal/**",
        ]
    );

    let subheading_ko = "## 수정 금지 경로\n- `core/auth/**`\n## 다음 절\n- `src/**`\n";
    assert_eq!(
        parse_vision_protected_paths(subheading_ko).expect("ko subheading"),
        vec!["core/auth/**"]
    );

    let subheading_en = "## Protected areas\n- `server-rs/**`\n- auth/*\n";
    assert_eq!(
        parse_vision_protected_paths(subheading_en).expect("en subheading"),
        vec!["server-rs/**", "auth/*"]
    );
}

#[test]
fn vision_protected_paths_parser_fails_closed_on_malformed_and_dos_patterns() {
    for pat in [
        "../outside/**",
        "auth/../secret.rs",
        "/etc/passwd",
        "C:\\auth\\**",
        "!auth/public.rs",
        "{auth,billing}/**",
        "auth/[a-z]*.rs",
        "auth/[unclosed",
        "auth\0login.rs",
    ] {
        let doc = format!("# Protected Paths\n- {pat}\n");
        let err = parse_vision_protected_paths(&doc).expect_err(pat);
        assert!(
            matches!(err, VisionProtectedPathError::MalformedPattern { .. }),
            "{pat}: {err:?}"
        );
    }
    let long = format!(
        "# Protected Paths\n- {}\n",
        "a".repeat(MAX_PROTECTED_GLOB_LEN + 1)
    );
    let segs = format!(
        "# Protected Paths\n- {}\n",
        vec!["a"; MAX_PROTECTED_GLOB_SEGMENTS + 1].join("/")
    );
    let wild = format!(
        "# Protected Paths\n- {}\n",
        "?".repeat(MAX_PROTECTED_GLOB_WILDCARDS + 1)
    );
    let many = std::iter::once("# Protected Paths\n".to_string())
        .chain((0..=MAX_VISION_PROTECTED_PATHS).map(|i| format!("- dir_{i}/**\n")))
        .collect::<String>();
    let huge = "a".repeat(MAX_VISION_MARKDOWN_BYTES + 1);
    assert!(matches!(
        parse_vision_protected_paths("# 수정 금지 경로\n- `auth/**\n"),
        Err(VisionProtectedPathError::UnclosedBacktick { line: 2 })
    ));
    assert!(matches!(
        parse_vision_protected_paths(&long),
        Err(VisionProtectedPathError::PatternTooLong { line: 2, .. })
    ));
    assert!(matches!(
        parse_vision_protected_paths(&segs),
        Err(VisionProtectedPathError::TooManySegments { line: 2, .. })
    ));
    assert!(matches!(
        parse_vision_protected_paths(&wild),
        Err(VisionProtectedPathError::TooManyWildcards { line: 2, .. })
    ));
    assert!(matches!(
        parse_vision_protected_paths(&many),
        Err(VisionProtectedPathError::TooManyPatterns { .. })
    ));
    assert!(matches!(
        parse_vision_protected_paths(&huge),
        Err(VisionProtectedPathError::InputTooLarge { .. })
    ));
}

#[test]
fn vision_protected_paths_merge_with_defaults_and_limits_in_gate_evaluation() {
    let base_limits = FactoryLimits {
        daily_budget_usd: Some(25.0),
        protected_paths: vec!["infra/prod/**".to_string()],
        ..FactoryLimits::default()
    };
    let vision_ko = "# 목표\n- 안전\n\n# 수정 금지 경로\n- auth/**\n- `billing/`\n";
    let merged = merge_vision_protected_paths(&base_limits, vision_ko).expect("merge");
    assert_eq!(
        merged.protected_paths,
        vec!["infra/prod/**", "auth/**", "billing/**"]
    );

    let vp = Some(".agent-flow/VISION.md");
    for (path, expected) in [
        ("auth/login.rs", true),
        ("billing/sub/charge.rs", true),
        (".github/workflows/ci.yml", true),
        ("infra/prod/deploy.yaml", true),
        ("src/ok.rs", false),
    ] {
        assert_eq!(
            is_protected_path_with_vision(path, vp, Some(vision_ko), &base_limits)
                .expect("check path"),
            expected,
            "path={path}"
        );
    }

    let auth_diff = make_single_file_diff("auth/login.rs", 3);
    assert_eq!(
        check_protected_paths(&auth_diff, vp, Some(vision_ko), &base_limits).expect("check diff"),
        vec!["auth/login.rs"]
    );

    let policy = GatePolicy::default();
    let eval = |head: &str, diff: &str| {
        let input = GateEvalInput {
            base_sha: "base",
            head_sha: head,
            diff_text: diff,
            expected_paths: None,
            diff_truncated: false,
            vision_path: vp,
            limits: &base_limits,
            gate_policy: &policy,
            comment_policy_violations: 0,
            comment_policy_summary: &[],
        };
        evaluate_gates_with_vision(&input, Some(vision_ko)).expect("eval")
    };

    let blocked = eval("head-auth", &auth_diff);
    assert!(!blocked.passed);
    assert_eq!(blocked.failure_reason, Some(HeldReason::ProtectedPath));
    assert_eq!(blocked.protected_paths, vec!["auth/login.rs"]);

    let allowed = eval("head-ok", &make_single_file_diff("src/ok.rs", 3));
    assert!(allowed.passed && allowed.protected_paths.is_empty());
}

#[test]
fn comment_policy_gate_priority_and_legacy_gate_report_deserialization() {
    let limits = FactoryLimits {
        daily_budget_usd: Some(25.0),
        max_reviewable_lines: 10,
        ..FactoryLimits::default()
    };
    let policy = GatePolicy::default();
    let ok_diff = make_single_file_diff("src/ok.rs", 2);
    let summary = vec!["src/ok.rs:2 (explanatory_comment)".to_string()];

    let comment_only = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head-cp",
        diff_text: &ok_diff,
        expected_paths: None,
        diff_truncated: false,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 1,
        comment_policy_summary: &summary,
    });
    assert!(!comment_only.passed);
    assert_eq!(comment_only.failure_reason, Some(HeldReason::CommentPolicy));
    assert_eq!(comment_only.comment_policy_violations, 1);
    assert_eq!(comment_only.comment_policy_summary, summary);

    let too_large_and_comment = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head-large-cp",
        diff_text: &make_single_file_diff("src/big.rs", 11),
        expected_paths: None,
        diff_truncated: false,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 2,
        comment_policy_summary: &summary,
    });
    assert_eq!(
        too_large_and_comment.failure_reason,
        Some(HeldReason::TooLarge)
    );

    let incomplete_and_comment = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head-inc-cp",
        diff_text: &make_single_file_diff("src/big.rs", 11),
        expected_paths: None,
        diff_truncated: true,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 2,
        comment_policy_summary: &summary,
    });
    assert_eq!(
        incomplete_and_comment.failure_reason,
        Some(HeldReason::DiffIncomplete)
    );

    let prot_and_comment = evaluate_gates(&GateEvalInput {
        base_sha: "base",
        head_sha: "head-prot-cp",
        diff_text: &make_single_file_diff(".github/workflows/ci.yml", 11),
        expected_paths: None,
        diff_truncated: true,
        vision_path: None,
        limits: &limits,
        gate_policy: &policy,
        comment_policy_violations: 2,
        comment_policy_summary: &summary,
    });
    assert_eq!(
        prot_and_comment.failure_reason,
        Some(HeldReason::ProtectedPath)
    );

    let legacy_json = r#"{
        "passed": true,
        "head_sha": "abc123",
        "reviewable_lines": 5,
        "reviewable_files": 1,
        "protected_paths": [],
        "diff_integrity": "complete",
        "failure_reason": null
    }"#;
    let parsed: GateReport = serde_json::from_str(legacy_json).expect("legacy GateReport json");
    assert_eq!(parsed.comment_policy_violations, 0);
    assert!(parsed.comment_policy_summary.is_empty());
    assert_eq!(
        serde_json::to_string(&HeldReason::CommentPolicy).expect("serialize"),
        "\"comment_policy\""
    );
}

#[test]
fn metrics_counts_all_human_interventions_including_resume_and_resolved_inbox_without_guessing_revise_rounds()
 {
    let events = vec![
        EventRecord {
            item_id: "h1".to_string(),
            seq: 1,
            event: ItemEvent::Admitted {
                by: "owner".to_string(),
                work_type: WorkType::Bug,
                request_id: "req-1".to_string(),
            },
            at: 100,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 2,
            event: ItemEvent::StartInitiated,
            at: 120,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 3,
            event: ItemEvent::KillSwitchAborted {
                next_request_id: "req-1b".to_string(),
            },
            at: 140,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 4,
            event: ItemEvent::Resume,
            at: 160,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 5,
            event: ItemEvent::Retry {
                new_request_id: "req-1c".to_string(),
                board_check: BoardRunCheck::Unchecked,
            },
            at: 180,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 6,
            event: ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: false,
                    head_sha: "sha1".to_string(),
                    reviewable_lines: 50,
                    reviewable_files: 2,
                    protected_paths: Vec::new(),
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: Some(HeldReason::TooLarge),
                    comment_policy_violations: 0,
                    comment_policy_summary: Vec::new(),
                },
                at: 200,
            },
            at: 200,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 7,
            event: ItemEvent::HeadMoved {
                sha: "sha2".to_string(),
            },
            at: 210,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 8,
            event: ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: "sha2".to_string(),
                    reviewable_lines: 35,
                    reviewable_files: 1,
                    protected_paths: Vec::new(),
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: Vec::new(),
                },
                at: 220,
            },
            at: 220,
        },
        EventRecord {
            item_id: "h1".to_string(),
            seq: 9,
            event: ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            at: 400,
        },
    ];
    let costs = vec![
        ItemCostRecord {
            item_id: "h1".to_string(),
            cost_usd: 1.5,
        },
        ItemCostRecord {
            item_id: "h1".to_string(),
            cost_usd: f64::NAN,
        },
        ItemCostRecord {
            item_id: "h1".to_string(),
            cost_usd: -2.0,
        },
    ];
    let default_metrics = compute_metrics(&events, &[], &[], &costs);
    assert_eq!(default_metrics.human_interventions, 3);
    assert_eq!(default_metrics.resolved_inbox_items, 0);
    assert_eq!(default_metrics.revise_rounds, None);
    assert_eq!(default_metrics.total_reviewable_lines, 35);
    assert_eq!(default_metrics.total_reviewable_files, 1);
    assert!((default_metrics.total_cost_usd - 1.5).abs() < 1e-12);
    assert_eq!(default_metrics.intake_to_ready_seconds, vec![300]);
    assert_eq!(default_metrics.median_intake_to_ready_seconds, Some(300));
    assert_eq!(default_metrics.revert_rate_14d, None);

    let with_inbox = compute_metrics_with_extras(
        &events,
        &[],
        &[],
        &costs,
        MetricsExtras {
            resolved_inbox_items: 2,
            revise_rounds: None,
        },
    );
    assert_eq!(with_inbox.human_interventions, 5);
    assert_eq!(with_inbox.resolved_inbox_items, 2);
    assert_eq!(with_inbox.revise_rounds, None);

    let legacy_json = r#"{
        "total_items": 1,
        "attempted_count": 1,
        "merged_count": 0,
        "reverted_within_14d_count": 0,
        "revert_rate_14d": null,
        "ready_count": 1,
        "first_try_ready_count": 1,
        "first_try_pass_rate": 1.0,
        "human_interventions": 0,
        "intake_to_ready_seconds": [10],
        "median_intake_to_ready_seconds": 10,
        "total_reviewable_lines": 5,
        "total_reviewable_files": 1,
        "total_cost_usd": 0.25
    }"#;
    let decoded: af_factory_core::FactoryMetrics =
        serde_json::from_str(legacy_json).expect("deserialize legacy metrics");
    assert_eq!(decoded.resolved_inbox_items, 0);
    assert_eq!(decoded.revise_rounds, None);
}

#[test]
fn metrics_parses_multiple_reverts_and_checks_14d_window_boundaries() {
    let msg = "Revert batch\n\nThis reverts commit AAAA111122223333.\nThis reverts commit BBBB444455556666.\nThis reverts commit aaaa111122223333\nThis reverts commit badsha\n";
    let shas = parse_reverted_shas_from_commit_message(msg);
    assert_eq!(
        shas,
        vec![
            "aaaa111122223333".to_string(),
            "bbbb444455556666".to_string()
        ]
    );
    assert_eq!(
        parse_reverted_sha_from_commit_message(msg),
        Some("aaaa111122223333".to_string())
    );

    let merge_revert_msg = "Revert \"Merge pull request #1 from test/feat\"\n\nThis reverts commit 45c9c3af1452ca428388f46450f8b16adf2d05d0, reversing\nchanges made to 2ca5ad724bbfb0818f16b4a1580182a2d84a1b42.\n";
    assert_eq!(
        parse_reverted_shas_from_commit_message(merge_revert_msg),
        vec!["45c9c3af1452ca428388f46450f8b16adf2d05d0".to_string()]
    );
    assert_eq!(
        parse_reverted_sha_from_commit_message(merge_revert_msg),
        Some("45c9c3af1452ca428388f46450f8b16adf2d05d0".to_string())
    );

    let merged = vec![
        MergedCommit {
            item_id: "m1".to_string(),
            merge_sha: "aaaa1111222233334444".to_string(),
            merged_at: 10_000,
        },
        MergedCommit {
            item_id: "m2".to_string(),
            merge_sha: "bbbb4444555566667777".to_string(),
            merged_at: 10_000,
        },
        MergedCommit {
            item_id: "m3".to_string(),
            merge_sha: "cccc8888999900001111".to_string(),
            merged_at: 10_000,
        },
        MergedCommit {
            item_id: "m4".to_string(),
            merge_sha: "dddd1111222233334444".to_string(),
            merged_at: 10_000,
        },
    ];
    let reverts = vec![
        RevertCommit {
            reverted_sha: "aaaa11112222".to_string(),
            reverted_at: 10_000,
        },
        RevertCommit {
            reverted_sha: "bbbb44445555".to_string(),
            reverted_at: 9_999,
        },
        RevertCommit {
            reverted_sha: "cccc88889999".to_string(),
            reverted_at: 10_000 + REVERT_WINDOW_SECONDS + 1,
        },
        RevertCommit {
            reverted_sha: "dddd11112222".to_string(),
            reverted_at: 10_000 + REVERT_WINDOW_SECONDS,
        },
    ];
    let summary = compute_metrics(&[], &merged, &reverts, &[]);
    assert_eq!(summary.merged_count, 4);
    assert_eq!(summary.reverted_within_14d_count, 2);
    let rate = summary.revert_rate_14d.expect("revert rate");
    assert!((rate - 0.5).abs() < 1e-12);
}

#[test]
fn metrics_median_handles_odd_even_and_empty_latencies() {
    let empty = compute_metrics(&[], &[], &[], &[]);
    assert_eq!(empty.median_intake_to_ready_seconds, None);
    assert_eq!(empty.first_try_pass_rate, None);
    assert_eq!(empty.revert_rate_14d, None);

    let make_item = |id: &str, start: i64, ready: i64| -> Vec<EventRecord> {
        vec![
            EventRecord {
                item_id: id.to_string(),
                seq: 1,
                event: ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some(format!("req-{id}")),
                },
                at: start,
            },
            EventRecord {
                item_id: id.to_string(),
                seq: 2,
                event: ItemEvent::StartInitiated,
                at: start + 1,
            },
            EventRecord {
                item_id: id.to_string(),
                seq: 3,
                event: ItemEvent::CiObserved {
                    status: CiStatus::Green,
                },
                at: ready,
            },
        ]
    };

    let mut odd_events = Vec::new();
    odd_events.extend(make_item("o1", 100, 150));
    odd_events.extend(make_item("o2", 100, 400));
    odd_events.extend(make_item("o3", 100, 200));
    let odd = compute_metrics(&odd_events, &[], &[], &[]);
    assert_eq!(odd.intake_to_ready_seconds, vec![50, 100, 300]);
    assert_eq!(odd.median_intake_to_ready_seconds, Some(100));

    let mut even_events = odd_events;
    even_events.extend(make_item("o4", 100, 220));
    let even = compute_metrics(&even_events, &[], &[], &[]);
    assert_eq!(even.intake_to_ready_seconds, vec![50, 100, 120, 300]);
    assert_eq!(even.median_intake_to_ready_seconds, Some(110));
}
