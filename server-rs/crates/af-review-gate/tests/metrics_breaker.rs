use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_review_gate::breaker::{
    AckRejectionReason, BREAKER_SCHEMA, BreakerAck, BreakerCause, BreakerEvent, BreakerGuards,
    BreakerHistory, BreakerMetricsSnapshot, BreakerReport, BreakerState, BreakerThresholds,
    apply_breaker_to_eligibility_input, check_breaker_invariants, evaluate_breaker,
    parse_breaker_events_json, snapshot_from_metrics_input,
};
use af_review_gate::eligibility::{
    EligibilityGuards, EligibilityInput, EligibilityReason, EligibilityReport, MergeEligibility,
    Principal, check_eligibility_invariants, evaluate_eligibility,
};
use af_review_gate::git_io::resolve_commit_sha;
use af_review_gate::judge::{CoverageTerminal, GateGuards, judge};
use af_review_gate::manifest::{ManifestBuildInput, ReviewManifest, build_manifest};
use af_review_gate::metrics::{
    CleanChangeSample, METRICS_SCHEMA, MetricsInput, MetricsReport, Percentiles, UnitMetricsRecord,
    compute_metrics, parse_metrics_input_json,
};
use af_review_gate::policy::{DEFAULT_POLICY_REL_PATH, GatePolicy, parse_policy_json};
use af_review_gate::rounds::RoundState;
use af_review_gate::submission::{
    ClaimState, CoverageClaim, FindingAge, FindingCloser, FindingKind, FindingOutcome,
    FindingRecord, FindingState, Lens, ReviewSubmission, ReviewerRef, Severity, Verdict,
};
use af_review_gate::tier::{RiskTier, classify_tier};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRepo {
    path: PathBuf,
}

impl TempRepo {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("af-rg-step6-{label}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp repo dir");
        run_git(&path, &["init", "-b", "main"]);
        run_git(&path, &["config", "user.name", "Test Author"]);
        run_git(&path, &["config", "user.email", "test@example.com"]);
        Self { path }
    }

    fn write_file(&self, rel: &str, content: &str) {
        let full = self.path.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&full, content).expect("write file");
    }

    fn commit_all(&self, msg: &str) -> String {
        run_git(&self.path, &["add", "-A"]);
        run_git(&self.path, &["commit", "-m", msg]);
        resolve_commit_sha(&self.path, "HEAD").expect("resolve HEAD sha")
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_af-review-gate")
}

fn single_file_diff(path: &str, added_line: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,3 @@\n first\n+{added_line}\n last\n"
    )
}

fn build_auto_eligible_low_input(head_sha: &str) -> EligibilityInput {
    let policy = GatePolicy {
        trusted_requesters: vec!["human:alice".to_string()],
        ..GatePolicy::default()
    };
    let diff = single_file_diff("docs/guide.md", "updated docs");
    let manifest: ReviewManifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha,
        range_base_sha: "base000",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let coverage = manifest
        .reviewable_paths()
        .into_iter()
        .map(|path| CoverageClaim {
            path: path.to_string(),
            state: ClaimState::Reviewed,
        })
        .collect();
    let submission = ReviewSubmission {
        reviewer: ReviewerRef {
            provider: "claude".to_string(),
            model: "test-model".to_string(),
            session: "sess-1".to_string(),
        },
        head_sha: head_sha.to_string(),
        round: 1,
        verdict: Verdict::Approve,
        coverage,
        findings: Vec::new(),
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "sub-raw-sha".to_string(),
    };
    let gate_report = judge(
        &manifest,
        &submission,
        &RoundState::default(),
        &GateGuards::default(),
    );
    let tier_outcome = classify_tier(&manifest, &policy);
    EligibilityInput {
        manifest_sha256: manifest.canonical_sha256(),
        manifest_policy_sha256: manifest.policy_sha256.clone(),
        manifest_head_sha: manifest.head_sha.clone(),
        current_head_sha: head_sha.to_string(),
        tier_outcome,
        requested_by: Principal::Human {
            principal_id: "alice".to_string(),
        },
        human_slot_evidence: None,
        gate_report,
        breaker_open: false,
        breaker_causes: Vec::new(),
        breaker_inputs_sha256: None,
        breaker_trip_id: None,
        allow_standard_human_requested: false,
        trusted_requesters: policy.trusted_requesters,
    }
}

fn clean_auto_unit(id: &str) -> UnitMetricsRecord {
    UnitMetricsRecord {
        unit_id: id.to_string(),
        tier: RiskTier::Low,
        eligibility: Some(MergeEligibility::Auto),
        auto_merged: true,
        main_ci_red: Some(false),
        review_evaluated: true,
        review_completed_at_epoch_sec: None,
        merged_at_epoch_sec: None,
        coverage_terminal: Some(CoverageTerminal::Complete),
        first_pass_approved: true,
        ..UnitMetricsRecord::default()
    }
}

fn sample_finding(
    id: &str,
    kind: FindingKind,
    age: FindingAge,
    first_round: u8,
    corroborated_by: u8,
    state: FindingState,
    outcome: Option<FindingOutcome>,
) -> FindingRecord {
    let closed_by = match (state, outcome) {
        (FindingState::Closed, Some(FindingOutcome::Fixed)) => Some(FindingCloser::Diff {
            head: "head-2".to_string(),
        }),
        (FindingState::Closed, Some(_)) => Some(FindingCloser::ReviewerAccepted { round: 2 }),
        _ => None,
    };
    FindingRecord {
        finding_id: id.to_string(),
        path: Some("src/lib.rs".to_string()),
        severity: Severity::Major,
        kind,
        lens: Lens::Bug,
        first_round,
        age,
        corroborated_by,
        state,
        outcome,
        closed_by,
        reason_sha256: None,
        repeats: 0,
    }
}

#[test]
fn t22_guardrail_breach_trips_breaker_and_blocks_auto_disable_to_fail() {
    let thresholds = BreakerThresholds::default();
    let mut units: Vec<UnitMetricsRecord> = (0..20)
        .map(|idx| clean_auto_unit(&format!("auto-{idx}")))
        .collect();
    units[0].reverted = true;

    let snapshot = snapshot_from_metrics_input(
        &MetricsInput {
            units,
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &thresholds,
    );
    assert_eq!(snapshot.auto_merge_window_total, 20);
    assert_eq!(snapshot.auto_merge_reverts_in_window, 1);

    let events = vec![BreakerEvent::InputObserved {
        generation: 1,
        metrics_snapshot: snapshot,
    }];

    let report_on = evaluate_breaker(&events, &thresholds, None, &BreakerGuards::default());
    assert_eq!(report_on.schema, BREAKER_SCHEMA);
    assert_eq!(report_on.state, BreakerState::Open);
    assert_eq!(report_on.tripped_generation, Some(1));
    assert!(report_on.trip_id.is_some());
    assert_eq!(
        report_on.causes,
        vec![BreakerCause::AutoMergeRevert {
            reverts: 1,
            window_size: 20,
            threshold: 1,
        }]
    );

    let mut elig_input_on = build_auto_eligible_low_input("head-t22");
    apply_breaker_to_eligibility_input(&mut elig_input_on, &report_on);
    let elig_on = evaluate_eligibility(&elig_input_on, &EligibilityGuards::default());
    assert_eq!(elig_on.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(
        elig_on.breaker_inputs_sha256.as_deref(),
        Some(report_on.inputs_sha256.as_str())
    );
    assert_eq!(elig_on.breaker_trip_id, report_on.trip_id);
    assert!(elig_on.reasons.iter().any(|r| {
        matches!(
            r,
            EligibilityReason::BreakerOpen { causes }
                if causes.len() == 1 && causes[0].starts_with("B-1:")
        )
    }));
    assert!(check_eligibility_invariants(&elig_input_on, &elig_on).is_empty());
    assert!(
        check_breaker_invariants(&events, &thresholds, None, &report_on, Some(&elig_on)).is_empty()
    );

    let report_off = evaluate_breaker(
        &events,
        &thresholds,
        None,
        &BreakerGuards {
            enforce_guardrail_trip: false,
            ..BreakerGuards::default()
        },
    );
    assert_eq!(report_off.state, BreakerState::Closed);

    let mut elig_input_off = build_auto_eligible_low_input("head-t22");
    apply_breaker_to_eligibility_input(&mut elig_input_off, &report_off);
    let elig_off = evaluate_eligibility(&elig_input_off, &EligibilityGuards::default());
    assert_eq!(elig_off.eligibility, MergeEligibility::Auto);

    let viols = check_breaker_invariants(&events, &thresholds, None, &report_off, Some(&elig_off));
    assert!(
        viols.iter().any(|v| v.contains("I7")),
        "disabling enforce_guardrail_trip must trigger I7 invariant violations, got {viols:?}"
    );
    assert!(viols.len() >= 2);
}

#[test]
fn t22_exact_b1_through_b5_and_phase2_ci_readiness_non_tripping() {
    let thresholds = BreakerThresholds::default();

    let mut low_ci_samples = BreakerMetricsSnapshot::healthy_default();
    low_ci_samples.main_ci_window_total = 5;
    low_ci_samples.main_ci_red_count = 0;
    let rep_low_ci = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: low_ci_samples,
        }],
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_low_ci.state, BreakerState::Closed);
    assert!(!rep_low_ci.phase2_entry_ci_ready);

    let mut red_ci_samples = BreakerMetricsSnapshot::healthy_default();
    red_ci_samples.main_ci_window_total = 20;
    red_ci_samples.main_ci_red_count = 3;
    let rep_red_ci = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: red_ci_samples,
        }],
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_red_ci.state, BreakerState::Closed);
    assert!(!rep_red_ci.phase2_entry_ci_ready);

    let mut exact_90pct_ci = BreakerMetricsSnapshot::healthy_default();
    exact_90pct_ci.main_ci_window_total = 20;
    exact_90pct_ci.main_ci_red_count = 2;
    let rep_ready_ci = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: exact_90pct_ci,
        }],
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_ready_ci.state, BreakerState::Closed);
    assert!(rep_ready_ci.phase2_entry_ci_ready);

    let mut exact_b4_under = BreakerMetricsSnapshot::healthy_default();
    exact_b4_under.spot_check_window_total = 10;
    exact_b4_under.spot_check_problems = 1;
    let rep_b4_ok = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: exact_b4_under,
        }],
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_b4_ok.state, BreakerState::Closed);

    let mut b3_under_min_samples = BreakerMetricsSnapshot::healthy_default();
    b3_under_min_samples.auto_merge_followup_window = 19;
    b3_under_min_samples.auto_merge_followup_fixes = 19;
    let rep_b3_under = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: b3_under_min_samples,
        }],
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_b3_under.state, BreakerState::Closed);

    let mut incident_only_units: Vec<UnitMetricsRecord> = (0..20)
        .map(|idx| clean_auto_unit(&format!("inc-{idx}")))
        .collect();
    incident_only_units[0].incident = true;
    let inc_snap = snapshot_from_metrics_input(
        &MetricsInput {
            units: incident_only_units,
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &thresholds,
    );
    assert_eq!(inc_snap.auto_merge_reverts_in_window, 0);

    let cases: [(&str, BreakerMetricsSnapshot, BreakerCause); 5] = [
        (
            "B-1",
            {
                let mut s = BreakerMetricsSnapshot::healthy_default();
                s.auto_merge_reverts_in_window = 1;
                s
            },
            BreakerCause::AutoMergeRevert {
                reverts: 1,
                window_size: 20,
                threshold: 1,
            },
        ),
        (
            "B-2",
            {
                let mut s = BreakerMetricsSnapshot::healthy_default();
                s.main_ci_green_to_red_transitions = 1;
                s
            },
            BreakerCause::MainCiGreenToRed {
                transitions: 1,
                threshold: 1,
            },
        ),
        (
            "B-3",
            {
                let mut s = BreakerMetricsSnapshot::healthy_default();
                s.auto_merge_followup_window = 20;
                s.auto_merge_followup_fixes = 13;
                s
            },
            BreakerCause::FollowupFixRateExceeded {
                fixes: 13,
                window_total: 20,
                baseline_bps: 5_400,
                max_delta_bps: 1_000,
            },
        ),
        (
            "B-4",
            {
                let mut s = BreakerMetricsSnapshot::healthy_default();
                s.spot_check_window_total = 10;
                s.spot_check_problems = 2;
                s
            },
            BreakerCause::SpotCheckProblemRateExceeded {
                problems: 2,
                window_total: 10,
                threshold: 2,
            },
        ),
        (
            "B-5",
            {
                let mut s = BreakerMetricsSnapshot::healthy_default();
                s.unjudged_auto_merges = 1;
                s
            },
            BreakerCause::UnjudgedAutoMerge {
                count: 1,
                threshold: 1,
            },
        ),
    ];

    for (code, snap, expected_cause) in cases {
        let events = vec![BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: snap,
        }];
        let on = evaluate_breaker(&events, &thresholds, None, &BreakerGuards::default());
        assert_eq!(on.state, BreakerState::Open, "{code} must trip Open");
        assert_eq!(
            on.causes,
            vec![expected_cause],
            "{code} must produce exact single cause"
        );

        let off = evaluate_breaker(
            &events,
            &thresholds,
            None,
            &BreakerGuards {
                enforce_guardrail_trip: false,
                ..BreakerGuards::default()
            },
        );
        assert_eq!(off.state, BreakerState::Closed);
        assert!(!check_breaker_invariants(&events, &thresholds, None, &off, None).is_empty());
    }
}

#[test]
fn t23_input_recovery_without_human_ack_stays_open_disable_to_fail() {
    let thresholds = BreakerThresholds::default();

    let mut gen1_units: Vec<UnitMetricsRecord> = (0..20)
        .map(|idx| clean_auto_unit(&format!("u-{idx}")))
        .collect();
    gen1_units[0].reverted = true;
    let snap_gen1 = snapshot_from_metrics_input(
        &MetricsInput {
            units: gen1_units.clone(),
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &thresholds,
    );

    let mut gen2_units = gen1_units;
    for idx in 20..40 {
        gen2_units.push(clean_auto_unit(&format!("u-{idx}")));
    }
    let snap_gen2 = snapshot_from_metrics_input(
        &MetricsInput {
            units: gen2_units,
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &thresholds,
    );
    assert_eq!(snap_gen2.auto_merge_window_total, 20);
    assert_eq!(snap_gen2.auto_merge_reverts_in_window, 0);

    let events = vec![
        BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: snap_gen1,
        },
        BreakerEvent::InputObserved {
            generation: 2,
            metrics_snapshot: snap_gen2,
        },
    ];

    let report_on = evaluate_breaker(&events, &thresholds, None, &BreakerGuards::default());
    assert_eq!(report_on.state, BreakerState::Open);
    assert_eq!(report_on.tripped_generation, Some(1));
    assert_eq!(report_on.latest_generation, Some(2));
    assert!(report_on.active_breaches.is_empty());
    assert_eq!(
        report_on.causes,
        vec![BreakerCause::AutoMergeRevert {
            reverts: 1,
            window_size: 20,
            threshold: 1,
        }]
    );

    let mut elig_input_on = build_auto_eligible_low_input("head-t23");
    apply_breaker_to_eligibility_input(&mut elig_input_on, &report_on);
    let elig_on = evaluate_eligibility(&elig_input_on, &EligibilityGuards::default());
    assert_eq!(elig_on.eligibility, MergeEligibility::HumanOnly);
    assert!(
        check_breaker_invariants(&events, &thresholds, None, &report_on, Some(&elig_on)).is_empty()
    );

    let report_mut7 = evaluate_breaker(
        &events,
        &thresholds,
        None,
        &BreakerGuards {
            require_human_ack_to_close: false,
            ..BreakerGuards::default()
        },
    );
    assert_eq!(report_mut7.state, BreakerState::Closed);
    assert!(report_mut7.acked_by.is_none());
    assert!(report_mut7.closed_by_policy_ack.is_none());

    let mut elig_input_mut7 = build_auto_eligible_low_input("head-t23");
    apply_breaker_to_eligibility_input(&mut elig_input_mut7, &report_mut7);
    let elig_mut7 = evaluate_eligibility(&elig_input_mut7, &EligibilityGuards::default());
    assert_eq!(elig_mut7.eligibility, MergeEligibility::Auto);

    let viols =
        check_breaker_invariants(&events, &thresholds, None, &report_mut7, Some(&elig_mut7));
    assert!(
        viols
            .iter()
            .any(|v| v.contains("without valid base-blob breaker_ack")),
        "expected I7 auto-close violation, got {viols:?}"
    );
    assert!(
        viols
            .iter()
            .any(|v| v.contains("Auto eligibility granted while circuit breaker is open")),
        "expected I7 Auto eligibility violation, got {viols:?}"
    );
}

#[test]
fn breaker_policy_ack_and_human_ack_hardening_negative_tests() {
    let thresholds = BreakerThresholds::default();
    let mut breached = BreakerMetricsSnapshot::healthy_default();
    breached.auto_merge_reverts_in_window = 1;
    let healthy = BreakerMetricsSnapshot::healthy_default();

    let trip_only = vec![BreakerEvent::InputObserved {
        generation: 10,
        metrics_snapshot: breached.clone(),
    }];
    let trip_report = evaluate_breaker(&trip_only, &thresholds, None, &BreakerGuards::default());
    let trip_id = trip_report
        .trip_id
        .clone()
        .expect("trip_id must be present");

    let recovered = vec![
        BreakerEvent::InputObserved {
            generation: 10,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
    ];
    let recovered_open = evaluate_breaker(&recovered, &thresholds, None, &BreakerGuards::default());
    assert_eq!(recovered_open.state, BreakerState::Open);
    assert_eq!(
        recovered_open.trip_id.as_deref(),
        Some(trip_id.as_str()),
        "trip_id must stay stable across healthy recovery so base-blob policy.breaker_ack can match it"
    );

    let policy_ack_while_breached = evaluate_breaker(
        &trip_only,
        &thresholds,
        Some(&trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(policy_ack_while_breached.state, BreakerState::Open);

    let policy_ack_wrong = evaluate_breaker(
        &recovered,
        &thresholds,
        Some("trip-0000000000000000"),
        &BreakerGuards::default(),
    );
    assert_eq!(policy_ack_wrong.state, BreakerState::Open);

    let policy_ack_closed = evaluate_breaker(
        &recovered,
        &thresholds,
        Some(&trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(policy_ack_closed.state, BreakerState::Closed);
    assert_eq!(
        policy_ack_closed.closed_by_policy_ack.as_deref(),
        Some(trip_id.as_str())
    );
    assert!(
        check_breaker_invariants(
            &recovered,
            &thresholds,
            Some(&trip_id),
            &policy_ack_closed,
            None
        )
        .is_empty()
    );

    let forged_human_ack_without_policy_ack = vec![
        BreakerEvent::InputObserved {
            generation: 10,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
        BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "af:decision:forged".to_string(),
            ack_generation: 11,
        }),
    ];
    let rep_no_policy_ack = evaluate_breaker(
        &forged_human_ack_without_policy_ack,
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_no_policy_ack.state, BreakerState::Open);
    assert_eq!(rep_no_policy_ack.rejected_acks.len(), 1);
    assert!(matches!(
        rep_no_policy_ack.rejected_acks[0].reason,
        AckRejectionReason::MissingOrMismatchedPolicyAck { .. }
    ));

    let rep_policy_guard_off = evaluate_breaker(
        &forged_human_ack_without_policy_ack,
        &thresholds,
        None,
        &BreakerGuards {
            require_policy_breaker_ack: false,
            ..BreakerGuards::default()
        },
    );
    assert_eq!(rep_policy_guard_off.state, BreakerState::Closed);
    assert!(
        !check_breaker_invariants(
            &forged_human_ack_without_policy_ack,
            &thresholds,
            None,
            &rep_policy_guard_off,
            None
        )
        .is_empty()
    );

    let invalid_acks = vec![
        (
            BreakerAck {
                principal: Principal::Agent {
                    agent_id: "claude".to_string(),
                },
                record_ref: "af:decision:101".to_string(),
                ack_generation: 11,
            },
            AckRejectionReason::NonHumanPrincipal,
        ),
        (
            BreakerAck {
                principal: Principal::Role {
                    role: "pm".to_string(),
                },
                record_ref: "af:decision:102".to_string(),
                ack_generation: 11,
            },
            AckRejectionReason::NonHumanPrincipal,
        ),
        (
            BreakerAck {
                principal: Principal::External {
                    source: "github:alice".to_string(),
                },
                record_ref: "af:decision:103".to_string(),
                ack_generation: 11,
            },
            AckRejectionReason::NonHumanPrincipal,
        ),
        (
            BreakerAck {
                principal: Principal::Human {
                    principal_id: "bot".to_string(),
                },
                record_ref: "af:decision:104".to_string(),
                ack_generation: 11,
            },
            AckRejectionReason::NonHumanPrincipal,
        ),
        (
            BreakerAck {
                principal: Principal::Human {
                    principal_id: "alice".to_string(),
                },
                record_ref: "   ".to_string(),
                ack_generation: 11,
            },
            AckRejectionReason::BlankRecordRef,
        ),
        (
            BreakerAck {
                principal: Principal::Human {
                    principal_id: "alice".to_string(),
                },
                record_ref: "af:decision:105".to_string(),
                ack_generation: 9,
            },
            AckRejectionReason::StaleAckGeneration {
                ack_generation: 9,
                required_generation: 10,
            },
        ),
        (
            BreakerAck {
                principal: Principal::Human {
                    principal_id: "alice".to_string(),
                },
                record_ref: "af:decision:106".to_string(),
                ack_generation: u64::MAX,
            },
            AckRejectionReason::FutureAckGeneration {
                ack_generation: u64::MAX,
                latest_generation: 11,
            },
        ),
    ];

    for (bad_ack, expected_reason) in &invalid_acks {
        let events = vec![
            BreakerEvent::InputObserved {
                generation: 10,
                metrics_snapshot: breached.clone(),
            },
            BreakerEvent::InputObserved {
                generation: 11,
                metrics_snapshot: healthy.clone(),
            },
            BreakerEvent::HumanAck(bad_ack.clone()),
        ];
        let rep = evaluate_breaker(&events, &thresholds, None, &BreakerGuards::default());
        assert_eq!(rep.state, BreakerState::Open);
        assert!(rep.acked_by.is_none());
        assert_eq!(rep.rejected_acks.len(), 1);
        assert_eq!(&rep.rejected_acks[0].reason, expected_reason);

        let rep_with_base_ack = evaluate_breaker(
            &events,
            &thresholds,
            Some(&trip_id),
            &BreakerGuards::default(),
        );
        assert_eq!(rep_with_base_ack.state, BreakerState::Closed);
        assert!(rep_with_base_ack.acked_by.is_none());
        assert_eq!(
            rep_with_base_ack.closed_by_policy_ack.as_deref(),
            Some(trip_id.as_str())
        );
        assert_eq!(rep_with_base_ack.rejected_acks.len(), 1);
        assert_eq!(&rep_with_base_ack.rejected_acks[0].reason, expected_reason);
    }

    let rejected_ack_before_recovery = vec![
        BreakerEvent::InputObserved {
            generation: 10,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "af:decision:early".to_string(),
            ack_generation: 10,
        }),
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
    ];
    let rep_early_open = evaluate_breaker(
        &rejected_ack_before_recovery,
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_early_open.state, BreakerState::Open);
    assert_eq!(rep_early_open.rejected_acks.len(), 1);
    assert_eq!(
        rep_early_open.rejected_acks[0].reason,
        AckRejectionReason::GuardrailStillBreached
    );
    let early_trip_id = rep_early_open.trip_id.clone().expect("early trip_id");
    let rep_early_closed = evaluate_breaker(
        &rejected_ack_before_recovery,
        &thresholds,
        Some(&early_trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(rep_early_closed.state, BreakerState::Closed);
    assert_eq!(
        rep_early_closed.closed_by_policy_ack.as_deref(),
        Some(early_trip_id.as_str())
    );
    assert_eq!(rep_early_closed.rejected_acks.len(), 1);
    assert_eq!(
        rep_early_closed.rejected_acks[0].reason,
        AckRejectionReason::GuardrailStillBreached
    );

    let valid_human_ack = BreakerAck {
        principal: Principal::Human {
            principal_id: "alice".to_string(),
        },
        record_ref: "af:decision:300".to_string(),
        ack_generation: 11,
    };
    let valid_close_events = vec![
        BreakerEvent::InputObserved {
            generation: 10,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
        BreakerEvent::HumanAck(valid_human_ack.clone()),
    ];
    let rep_closed = evaluate_breaker(
        &valid_close_events,
        &thresholds,
        Some(&trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(rep_closed.state, BreakerState::Closed);
    assert_eq!(rep_closed.acked_by, Some(valid_human_ack.clone()));
    assert_eq!(
        rep_closed.closed_by_policy_ack.as_deref(),
        Some(trip_id.as_str())
    );

    let two_trip_events = vec![
        BreakerEvent::InputObserved {
            generation: 10,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
        BreakerEvent::HumanAck(valid_human_ack.clone()),
        BreakerEvent::InputObserved {
            generation: 12,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 13,
            metrics_snapshot: healthy.clone(),
        },
    ];
    let rep_trip2_open = evaluate_breaker(
        &two_trip_events,
        &thresholds,
        Some(&trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(rep_trip2_open.state, BreakerState::Open);
    let trip2_id = rep_trip2_open.trip_id.clone().expect("trip2_id");
    assert_ne!(trip2_id, trip_id);
    let rep_trip2_closed = evaluate_breaker(
        &two_trip_events,
        &thresholds,
        Some(&trip2_id),
        &BreakerGuards::default(),
    );
    assert_eq!(rep_trip2_closed.state, BreakerState::Closed);
    assert_eq!(
        rep_trip2_closed.closed_by_policy_ack.as_deref(),
        Some(trip2_id.as_str())
    );
    assert!(
        check_breaker_invariants(
            &two_trip_events,
            &thresholds,
            Some(&trip2_id),
            &rep_trip2_closed,
            None
        )
        .is_empty()
    );

    let replay_ref_events = vec![
        BreakerEvent::InputObserved {
            generation: 10,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
        BreakerEvent::HumanAck(valid_human_ack.clone()),
        BreakerEvent::InputObserved {
            generation: 12,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 13,
            metrics_snapshot: healthy.clone(),
        },
        BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "af:decision:300".to_string(),
            ack_generation: 13,
        }),
    ];
    let rep_replay_ref = evaluate_breaker(
        &replay_ref_events,
        &thresholds,
        Some(&trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(rep_replay_ref.state, BreakerState::Open);
    assert_eq!(rep_replay_ref.rejected_acks.len(), 1);
    assert_eq!(
        rep_replay_ref.rejected_acks[0].reason,
        AckRejectionReason::ReplayedRecordRef {
            record_ref: "af:decision:300".to_string(),
        }
    );

    let dup_gen_after_close = vec![
        BreakerEvent::InputObserved {
            generation: 10,
            metrics_snapshot: breached,
        },
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
        BreakerEvent::HumanAck(valid_human_ack),
        BreakerEvent::InputObserved {
            generation: 11,
            metrics_snapshot: healthy.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 12,
            metrics_snapshot: healthy,
        },
        BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "af:decision:301".to_string(),
            ack_generation: 11,
        }),
    ];
    let rep_dup = evaluate_breaker(
        &dup_gen_after_close,
        &thresholds,
        Some(&trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(rep_dup.state, BreakerState::Open);
    assert!(rep_dup.causes.iter().any(|c| {
        matches!(
            c,
            BreakerCause::NonMonotonicGeneration {
                previous: 11,
                observed: 11
            }
        )
    }));
    assert_eq!(
        rep_dup.rejected_acks[0].reason,
        AckRejectionReason::StaleAckGeneration {
            ack_generation: 11,
            required_generation: 12,
        }
    );
}

#[test]
fn breaker_fail_closed_on_empty_history_invalid_counts_and_snapshot_baseline_override() {
    let thresholds = BreakerThresholds::default();

    let rep_empty = evaluate_breaker(&[], &thresholds, None, &BreakerGuards::default());
    assert_eq!(rep_empty.state, BreakerState::Open);
    assert_eq!(rep_empty.causes, vec![BreakerCause::NoObservations]);
    assert_eq!(
        rep_empty.active_breaches,
        vec![BreakerCause::NoObservations]
    );
    let no_obs_trip_id = rep_empty.trip_id.clone().expect("no-obs trip id");

    let rep_empty_with_ack = evaluate_breaker(
        &[],
        &thresholds,
        Some(&no_obs_trip_id),
        &BreakerGuards::default(),
    );
    assert_eq!(rep_empty_with_ack.state, BreakerState::Open);

    let rep_empty_guard_off = evaluate_breaker(
        &[],
        &thresholds,
        None,
        &BreakerGuards {
            require_observations: false,
            ..BreakerGuards::default()
        },
    );
    assert_eq!(rep_empty_guard_off.state, BreakerState::Closed);
    assert!(
        !check_breaker_invariants(&[], &thresholds, None, &rep_empty_guard_off, None).is_empty()
    );

    let ack_only = vec![BreakerEvent::HumanAck(BreakerAck {
        principal: Principal::Human {
            principal_id: "alice".to_string(),
        },
        record_ref: "af:decision:no-obs".to_string(),
        ack_generation: 0,
    })];
    let rep_ack_only = evaluate_breaker(&ack_only, &thresholds, None, &BreakerGuards::default());
    assert_eq!(rep_ack_only.state, BreakerState::Open);
    assert_eq!(rep_ack_only.causes, vec![BreakerCause::NoObservations]);

    assert!(
        parse_breaker_events_json(
            r#"[{"event":"input_observed","generation":1,"metrics_snapshot":{"shadow_followup_fix_baseline_bps":10000}}]"#,
        )
        .is_err(),
        "untrusted snapshot must not accept shadow_followup_fix_baseline_bps override"
    );

    let invalid_count_cases: [(&str, BreakerMetricsSnapshot); 5] = [
        ("spot_check_problems", {
            let mut s = BreakerMetricsSnapshot::healthy_default();
            s.spot_check_window_total = 0;
            s.spot_check_problems = 5;
            s
        }),
        ("main_ci_red_count", {
            let mut s = BreakerMetricsSnapshot::healthy_default();
            s.main_ci_window_total = 0;
            s.main_ci_red_count = 3;
            s
        }),
        ("auto_merge_followup_fixes", {
            let mut s = BreakerMetricsSnapshot::healthy_default();
            s.auto_merge_followup_window = 0;
            s.auto_merge_followup_fixes = 5;
            s
        }),
        ("auto_merge_reverts_in_window", {
            let mut s = BreakerMetricsSnapshot::healthy_default();
            s.auto_merge_window_total = 1;
            s.auto_merge_reverts_in_window = 2;
            s
        }),
        ("unjudged_auto_merges", {
            let mut s = BreakerMetricsSnapshot::healthy_default();
            s.auto_merge_window_total = 0;
            s.unjudged_auto_merges = 1;
            s
        }),
    ];

    for (field_name, snap) in invalid_count_cases {
        let rep = evaluate_breaker(
            &[BreakerEvent::InputObserved {
                generation: 1,
                metrics_snapshot: snap,
            }],
            &thresholds,
            None,
            &BreakerGuards::default(),
        );
        assert_eq!(rep.state, BreakerState::Open);
        assert!(
            rep.causes.iter().any(|c| matches!(
                c,
                BreakerCause::InvalidSnapshotCounts { field, .. } if field == field_name
            )),
            "expected InvalidSnapshotCounts for {field_name}, got {:?}",
            rep.causes
        );
    }
}

#[test]
fn metrics_exact_spec_6_3_h1_h4_gr1_gr4_c1_c4_n1_n3_and_denominators() {
    let unit1 = UnitMetricsRecord {
        unit_id: "u1".to_string(),
        tier: RiskTier::Low,
        eligibility: Some(MergeEligibility::Auto),
        auto_merged: true,
        human_approvals: vec![
            Principal::External {
                source: "github:alice".to_string(),
            },
            Principal::Agent {
                agent_id: "claude".to_string(),
            },
        ],
        human_decisions: vec![Principal::Agent {
            agent_id: "codex".to_string(),
        }],
        human_wait_seconds: Some(10),
        human_intervened: false,
        needs_human: false,
        round_cap_needs_human: false,
        main_ci_red: Some(false),
        main_ci_green_to_red: false,
        reverted: false,
        incident: false,
        followup_fix_within_14d: false,
        non_reviewable_escape_e: false,
        review_evaluated: true,
        review_completed_at_epoch_sec: None,
        merged_at_epoch_sec: None,
        coverage_terminal: Some(CoverageTerminal::Complete),
        first_pass_approved: true,
        revise_rounds: 0,
        rejection_count: 2,
        total_review_rounds: 1,
        spot_checked: true,
        spot_problem: false,
        findings: vec![
            sample_finding(
                "f1",
                FindingKind::Defect,
                FindingAge::NewSinceLastReview,
                1,
                1,
                FindingState::Closed,
                Some(FindingOutcome::Fixed),
            ),
            sample_finding(
                "f2",
                FindingKind::Style,
                FindingAge::PresentAtFirstReview,
                2,
                1,
                FindingState::Closed,
                Some(FindingOutcome::NotWorthFixing),
            ),
        ],
        diff_loc: None,
        shadow_observation: false,
        would_be_auto: false,
        outcome_resolved: None,
        reviewer_pair_kind: None,
        same_provider_duplicate: false,
    };

    let unit2 = UnitMetricsRecord {
        unit_id: "u2".to_string(),
        tier: RiskTier::Standard,
        eligibility: Some(MergeEligibility::HumanOnly),
        auto_merged: false,
        human_approvals: vec![Principal::Human {
            principal_id: "alice".to_string(),
        }],
        human_decisions: vec![Principal::Human {
            principal_id: "alice".to_string(),
        }],
        human_wait_seconds: Some(20),
        human_intervened: true,
        needs_human: false,
        round_cap_needs_human: false,
        main_ci_red: Some(true),
        main_ci_green_to_red: true,
        reverted: true,
        incident: false,
        followup_fix_within_14d: true,
        non_reviewable_escape_e: false,
        review_evaluated: true,
        review_completed_at_epoch_sec: None,
        merged_at_epoch_sec: None,
        coverage_terminal: Some(CoverageTerminal::Complete),
        first_pass_approved: false,
        revise_rounds: 1,
        rejection_count: 1,
        total_review_rounds: 2,
        spot_checked: true,
        spot_problem: true,
        findings: vec![
            sample_finding(
                "f3",
                FindingKind::Diagnostic,
                FindingAge::PreExisting,
                2,
                0,
                FindingState::Closed,
                Some(FindingOutcome::ReviewerWrong),
            ),
            sample_finding(
                "f4",
                FindingKind::Defect,
                FindingAge::NewSinceLastReview,
                1,
                0,
                FindingState::Closed,
                Some(FindingOutcome::Intentional),
            ),
            sample_finding(
                "f5",
                FindingKind::Cleanup,
                FindingAge::NewSinceLastReview,
                1,
                0,
                FindingState::Closed,
                Some(FindingOutcome::Fixed),
            ),
        ],
        diff_loc: None,
        shadow_observation: false,
        would_be_auto: false,
        outcome_resolved: None,
        reviewer_pair_kind: None,
        same_provider_duplicate: false,
    };

    let unit3 = UnitMetricsRecord {
        unit_id: "u3".to_string(),
        tier: RiskTier::HumanRequired,
        eligibility: Some(MergeEligibility::HumanOnly),
        auto_merged: false,
        human_approvals: vec![
            Principal::Human {
                principal_id: "alice".to_string(),
            },
            Principal::Human {
                principal_id: "bob".to_string(),
            },
        ],
        human_decisions: vec![],
        human_wait_seconds: Some(30),
        human_intervened: true,
        needs_human: true,
        round_cap_needs_human: true,
        main_ci_red: Some(false),
        main_ci_green_to_red: false,
        reverted: false,
        incident: false,
        followup_fix_within_14d: true,
        non_reviewable_escape_e: true,
        review_evaluated: true,
        review_completed_at_epoch_sec: None,
        merged_at_epoch_sec: None,
        coverage_terminal: Some(CoverageTerminal::Partial),
        first_pass_approved: false,
        revise_rounds: 1,
        rejection_count: 2,
        total_review_rounds: 3,
        spot_checked: false,
        spot_problem: false,
        findings: vec![
            sample_finding(
                "f6",
                FindingKind::Defect,
                FindingAge::PresentAtFirstReview,
                2,
                1,
                FindingState::Open,
                None,
            ),
            sample_finding(
                "f7",
                FindingKind::Defect,
                FindingAge::NewSinceLastReview,
                1,
                0,
                FindingState::Closed,
                None,
            ),
        ],
        diff_loc: None,
        shadow_observation: false,
        would_be_auto: false,
        outcome_resolved: None,
        reviewer_pair_kind: None,
        same_provider_duplicate: false,
    };

    let unit4 = UnitMetricsRecord {
        unit_id: "u4".to_string(),
        tier: RiskTier::Standard,
        eligibility: Some(MergeEligibility::HumanOnly),
        auto_merged: false,
        human_approvals: vec![],
        human_decisions: vec![],
        human_wait_seconds: Some(40),
        human_intervened: false,
        needs_human: false,
        round_cap_needs_human: false,
        main_ci_red: Some(false),
        main_ci_green_to_red: false,
        reverted: false,
        incident: false,
        followup_fix_within_14d: false,
        non_reviewable_escape_e: false,
        review_evaluated: false,
        review_completed_at_epoch_sec: None,
        merged_at_epoch_sec: None,
        coverage_terminal: None,
        first_pass_approved: false,
        revise_rounds: 0,
        rejection_count: 0,
        total_review_rounds: 0,
        spot_checked: false,
        spot_problem: false,
        findings: vec![],
        diff_loc: None,
        shadow_observation: false,
        would_be_auto: false,
        outcome_resolved: None,
        reviewer_pair_kind: None,
        same_provider_duplicate: false,
    };

    let input = MetricsInput {
        units: vec![unit1, unit2, unit3, unit4],
        extra_findings: Vec::new(),
        clean_change_samples: Some(vec![
            CleanChangeSample {
                sample_id: "c1".to_string(),
                had_grounded_blocking_or_major: true,
            },
            CleanChangeSample {
                sample_id: "c2".to_string(),
                had_grounded_blocking_or_major: false,
            },
            CleanChangeSample {
                sample_id: "c3".to_string(),
                had_grounded_blocking_or_major: false,
            },
            CleanChangeSample {
                sample_id: "c4".to_string(),
                had_grounded_blocking_or_major: false,
            },
        ]),
    };

    let report = compute_metrics(&input);
    assert_eq!(report.schema, METRICS_SCHEMA);
    assert_eq!(report.units_count, 4);

    assert_eq!(report.human_time.h1_human_approvals_per_unit.total_valid, 3);
    assert_eq!(
        report
            .human_time
            .h1_human_approvals_per_unit
            .ignored_non_human,
        2
    );
    assert_eq!(
        report.human_time.h1_human_approvals_per_unit.mean,
        Some(0.75)
    );

    assert_eq!(report.human_time.h2_human_decisions_per_unit.total_valid, 1);
    assert_eq!(
        report
            .human_time
            .h2_human_decisions_per_unit
            .ignored_non_human,
        1
    );
    assert_eq!(
        report.human_time.h2_human_decisions_per_unit.mean,
        Some(0.25)
    );

    assert_eq!(report.human_time.h3_human_wait_seconds.count, 4);
    assert_eq!(report.human_time.h3_human_wait_seconds.p50, Some(25.0));
    assert_eq!(report.human_time.h3_human_wait_seconds.p90, Some(37.0));
    assert_eq!(report.human_time.h3_human_wait_seconds.p95, Some(38.5));

    assert_eq!(report.human_time.h4_human_intervened_ratio.numerator, 2);
    assert_eq!(report.human_time.h4_human_intervened_ratio.denominator, 4);
    assert_eq!(report.human_time.h4_human_intervened_ratio.ratio, Some(0.5));
    assert_eq!(report.human_time.h4_by_tier["low"].ratio, Some(0.0));
    assert_eq!(report.human_time.h4_by_tier["standard"].ratio, Some(0.5));
    assert_eq!(
        report.human_time.h4_by_tier["human_required"].ratio,
        Some(1.0)
    );

    assert_eq!(report.guardrails.gr1_revert_ratio.numerator, 1);
    assert_eq!(report.guardrails.gr1_revert_ratio.denominator, 4);
    assert_eq!(report.guardrails.gr1_revert_ratio.ratio, Some(0.25));

    assert_eq!(report.guardrails.gr2_main_ci_red_ratio.numerator, 1);
    assert_eq!(report.guardrails.gr2_main_ci_red_ratio.denominator, 4);
    assert_eq!(report.guardrails.gr2_main_ci_red_ratio.ratio, Some(0.25));

    assert_eq!(report.guardrails.gr3_followup_fix_14d_ratio.numerator, 1);
    assert_eq!(report.guardrails.gr3_followup_fix_14d_ratio.denominator, 3);
    assert_eq!(report.guardrails.gr3_excluded_non_reviewable_escapes, 1);

    assert_eq!(report.guardrails.gr4_spot_check_problem_ratio.numerator, 1);
    assert_eq!(
        report.guardrails.gr4_spot_check_problem_ratio.denominator,
        2
    );
    assert_eq!(report.guardrails.unreviewed_merge_count, 1);

    assert_eq!(report.convergence.reviewed_units, 3);
    assert_eq!(report.convergence.accepted_approved_units, 2);
    assert_eq!(report.convergence.c1_within_one_revise_ratio.numerator, 2);
    assert_eq!(report.convergence.c1_within_one_revise_ratio.denominator, 3);
    assert_eq!(report.convergence.first_pass_approve_ratio.numerator, 1);
    assert_eq!(report.convergence.first_pass_approve_ratio.denominator, 4);
    assert_eq!(report.convergence.c3_total_revise_rounds, 1);
    assert_eq!(report.convergence.c3_total_rejections_excluded, 5);
    assert_eq!(report.convergence.c3_mean_revise_rounds, Some(0.5));
    assert_eq!(report.convergence.round_cap_needs_human_ratio.numerator, 1);
    assert_eq!(report.convergence.coverage_completion_ratio.numerator, 2);
    assert_eq!(report.convergence.coverage_completion_ratio.denominator, 3);

    assert_eq!(
        report
            .convergence
            .c4_finding_age_distribution
            .total_findings,
        7
    );
    assert_eq!(
        report
            .convergence
            .c4_finding_age_distribution
            .later_round_non_new_ratio
            .numerator,
        3
    );
    assert_eq!(
        report
            .convergence
            .c4_finding_age_distribution
            .later_round_non_new_ratio
            .denominator,
        3
    );

    assert_eq!(report.noise.n1_outcome_counts.fixed, 2);
    assert_eq!(report.noise.n1_outcome_counts.reviewer_wrong, 1);
    assert_eq!(report.noise.n1_outcome_counts.intentional, 1);
    assert_eq!(report.noise.n1_outcome_counts.not_worth_fixing, 1);
    assert_eq!(report.noise.n1_outcome_counts.closed_without_outcome, 1);
    assert_eq!(report.noise.n1_outcome_counts.open_at_merge, 1);
    assert_eq!(report.noise.n1_disposition_recorded_ratio.numerator, 5);
    assert_eq!(report.noise.n1_disposition_recorded_ratio.denominator, 6);
    assert_eq!(
        report
            .noise
            .n1_blocking_major_disposition_recorded_ratio
            .numerator,
        5
    );
    assert_eq!(
        report
            .noise
            .n1_blocking_major_disposition_recorded_ratio
            .denominator,
        7
    );
    assert_eq!(report.noise.non_defect_finding_share.numerator, 3);
    assert_eq!(report.noise.non_defect_finding_share.denominator, 7);

    assert_eq!(report.noise.n2_overall_noise_ratio.numerator, 3);
    assert_eq!(report.noise.n2_overall_noise_ratio.denominator, 5);
    assert_eq!(report.noise.n2_dual_corroborated_noise_ratio.numerator, 1);
    assert_eq!(report.noise.n2_dual_corroborated_noise_ratio.denominator, 2);
    assert_eq!(report.noise.n2_single_reviewer_noise_ratio.numerator, 2);
    assert_eq!(report.noise.n2_single_reviewer_noise_ratio.denominator, 3);
    let gap = report
        .noise
        .n2_corroboration_gap
        .expect("corroboration gap");
    assert!((gap - ((2.0 / 3.0) - 0.5)).abs() < 1e-12);

    let n3 = report
        .noise
        .n3_clean_change_false_alarm_ratio
        .as_ref()
        .expect("n3 present");
    assert_eq!(n3.numerator, 1);
    assert_eq!(n3.denominator, 4);

    assert!(parse_metrics_input_json(r#"{"units":[{"unit_id":"a","revertd":true}]}"#).is_err());
    assert!(
        parse_metrics_input_json(r#"{"units":[{"unit_id":"dup"},{"unit_id":"dup"}]}"#).is_err()
    );
    assert!(parse_metrics_input_json(r#"{"units":[{"unit_id":"   "}]}"#).is_err());
}

#[test]
fn metrics_zero_denominator_non_finite_and_extreme_interpolation_are_safe() {
    let empty_report = compute_metrics(&MetricsInput::default());
    assert_eq!(empty_report.units_count, 0);
    assert_eq!(
        empty_report.human_time.h1_human_approvals_per_unit.mean,
        None
    );
    assert_eq!(empty_report.human_time.h3_human_wait_seconds.p50, None);
    assert_eq!(empty_report.guardrails.gr1_revert_ratio.ratio, None);
    assert_eq!(empty_report.convergence.c3_mean_revise_rounds, None);
    assert_eq!(empty_report.noise.n2_overall_noise_ratio.ratio, None);
    assert_eq!(empty_report.noise.n3_clean_change_false_alarm_ratio, None);

    let serialized = serde_json::to_string(&empty_report).expect("serialize empty metrics");
    assert!(!serialized.contains("NaN"));
    assert!(!serialized.contains("Infinity"));

    let extreme = Percentiles::from_samples(&[-f64::MAX, f64::MAX]);
    assert_eq!(extreme.count, 2);
    assert_eq!(extreme.p50, Some(0.0));
    assert!(extreme.p90.is_some_and(f64::is_finite));

    let single_neg_zero = Percentiles::from_samples(&[f64::NAN, f64::INFINITY, -0.0]);
    assert_eq!(single_neg_zero.count, 1);
    let pct_json = serde_json::to_string(&single_neg_zero).expect("serialize pct");
    assert!(!pct_json.contains("-0.0"));
}

#[test]
fn policy_breaker_thresholds_and_ack_validation() {
    let minimal = parse_policy_json(r#"{"schema": 1}"#).expect("parse minimal policy");
    assert_eq!(minimal.breaker, BreakerThresholds::default());
    assert_eq!(minimal.breaker_ack, None);

    let with_ack = parse_policy_json(r#"{"schema": 1, "breaker_ack": "trip-1234567890abcdef"}"#)
        .expect("parse policy with breaker_ack");
    assert_eq!(
        with_ack.breaker_ack.as_deref(),
        Some("trip-1234567890abcdef")
    );

    assert!(parse_policy_json(r#"{"schema": 1, "breaker_ack": "   "}"#).is_err());
    assert!(parse_policy_json(r#"{"schema": 1, "breaker": {"bogus_threshold": 1}}"#).is_err());
    assert!(
        parse_policy_json(r#"{"schema": 1, "breaker": {"phase2_max_main_ci_red_bps": 10001}}"#)
            .is_err()
    );
    assert!(
        parse_policy_json(
            r#"{"schema": 1, "breaker": {"revert_window_size": 5, "max_auto_merge_reverts": 6}}"#
        )
        .is_err()
    );
    assert!(
        parse_policy_json(
            r#"{"schema": 1, "breaker": {"spot_check_window_size": 3, "max_spot_check_problems": 4}}"#
        )
        .is_err()
    );
    assert!(
        parse_policy_json(r#"{"schema": 1, "breaker": {"max_auto_merge_reverts": 0}}"#).is_err()
    );
}

#[test]
fn breaker_events_json_accepts_array_and_history_wrapper_and_rejects_unknown_keys() {
    let healthy = BreakerMetricsSnapshot::healthy_default();
    let events = vec![BreakerEvent::InputObserved {
        generation: 1,
        metrics_snapshot: healthy,
    }];
    let arr_json = serde_json::to_string(&events).expect("serialize events array");
    assert_eq!(
        parse_breaker_events_json(&arr_json).expect("parse array"),
        events
    );

    let wrapper = BreakerHistory {
        events: events.clone(),
    };
    let obj_json = serde_json::to_string(&wrapper).expect("serialize wrapper");
    assert_eq!(
        parse_breaker_events_json(&obj_json).expect("parse wrapper"),
        events
    );

    assert!(parse_breaker_events_json(r#"{"unknown": []}"#).is_err());
}

#[test]
fn cli_breaker_base_blob_policy_and_eligibility_fail_closed_e2e() {
    let repo = TempRepo::new("cli-e2e");
    let base_policy = GatePolicy {
        trusted_requesters: vec!["human:alice".to_string()],
        ..GatePolicy::default()
    };
    repo.write_file(
        DEFAULT_POLICY_REL_PATH,
        &serde_json::to_string_pretty(&base_policy).expect("serialize base policy"),
    );
    repo.write_file("docs/guide.md", "initial\n");
    let base_sha = repo.commit_all("base");

    repo.write_file("docs/guide.md", "initial\nupdated\n");
    let head_sha = repo.commit_all("docs update");

    let metrics_path = repo.path.join("metrics_in.json");
    let metrics_input = MetricsInput {
        units: vec![clean_auto_unit("u-1"), clean_auto_unit("u-2")],
        extra_findings: Vec::new(),
        clean_change_samples: None,
    };
    fs::write(
        &metrics_path,
        serde_json::to_string_pretty(&metrics_input).expect("serialize metrics input"),
    )
    .expect("write metrics input");

    let metrics_out = Command::new(bin_path())
        .args(["metrics", "--input", metrics_path.to_str().expect("utf8")])
        .output()
        .expect("run metrics");
    assert_eq!(metrics_out.status.code(), Some(0));
    let parsed_metrics: MetricsReport =
        serde_json::from_slice(&metrics_out.stdout).expect("parse metrics output");
    assert_eq!(parsed_metrics.units_count, 2);
    assert_eq!(
        parsed_metrics.inputs_sha256,
        metrics_input.canonical_sha256()
    );

    let mut breached = BreakerMetricsSnapshot::healthy_default();
    breached.auto_merge_reverts_in_window = 1;
    let healthy = BreakerMetricsSnapshot::healthy_default();

    let unacked_events_path = repo.path.join("breaker_unacked.json");
    let unacked_events = vec![
        BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: breached,
        },
        BreakerEvent::InputObserved {
            generation: 2,
            metrics_snapshot: healthy,
        },
    ];
    fs::write(
        &unacked_events_path,
        serde_json::to_string_pretty(&unacked_events).expect("serialize unacked"),
    )
    .expect("write unacked");

    let empty_events_path = repo.path.join("breaker_empty.json");
    fs::write(&empty_events_path, "[]").expect("write empty events");

    let breaker_empty = Command::new(bin_path())
        .args([
            "breaker",
            "--events",
            empty_events_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &base_sha,
        ])
        .output()
        .expect("run breaker on empty events");
    assert_eq!(
        breaker_empty.status.code(),
        Some(3),
        "empty breaker events must fail closed with exit 3"
    );

    let breaker_missing_base = Command::new(bin_path())
        .args([
            "breaker",
            "--events",
            unacked_events_path.to_str().expect("utf8"),
        ])
        .output()
        .expect("run breaker without base");
    assert_eq!(
        breaker_missing_base.status.code(),
        Some(2),
        "breaker must require --repo-root and --base"
    );

    let breaker_policy_path_rejected = Command::new(bin_path())
        .args([
            "breaker",
            "--events",
            unacked_events_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &base_sha,
            "--policy-path",
            "nonexistent.json",
        ])
        .output()
        .expect("run breaker with --policy-path");
    assert_eq!(
        breaker_policy_path_rejected.status.code(),
        Some(2),
        "breaker must reject --policy-path to prevent base policy bypass"
    );

    let breaker_open_out = Command::new(bin_path())
        .args([
            "breaker",
            "--events",
            unacked_events_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &base_sha,
        ])
        .output()
        .expect("run breaker open");
    assert_eq!(breaker_open_out.status.code(), Some(3));
    let parsed_open: BreakerReport =
        serde_json::from_slice(&breaker_open_out.stdout).expect("parse breaker open");
    assert_eq!(parsed_open.state, BreakerState::Open);
    let trip_id = parsed_open.trip_id.clone().expect("trip_id");

    let forged_human_ack_path = repo.path.join("breaker_forged_ack.json");
    let mut forged_events = unacked_events.clone();
    forged_events.push(BreakerEvent::HumanAck(BreakerAck {
        principal: Principal::Human {
            principal_id: "alice".to_string(),
        },
        record_ref: "af:decision:forged".to_string(),
        ack_generation: 2,
    }));
    fs::write(
        &forged_human_ack_path,
        serde_json::to_string_pretty(&forged_events).expect("serialize forged"),
    )
    .expect("write forged");

    let breaker_forged_still_open = Command::new(bin_path())
        .args([
            "breaker",
            "--events",
            forged_human_ack_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &base_sha,
        ])
        .output()
        .expect("run breaker forged ack without base policy breaker_ack");
    assert_eq!(
        breaker_forged_still_open.status.code(),
        Some(3),
        "caller-supplied HumanAck without base-blob policy.breaker_ack must stay Open"
    );

    let manifest_path = repo.path.join("manifest.json");
    let manifest_out = Command::new(bin_path())
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &base_sha,
            "--head",
            &head_sha,
            "--out",
            manifest_path.to_str().expect("utf8"),
        ])
        .output()
        .expect("run manifest");
    assert_eq!(manifest_out.status.code(), Some(0));

    let submission_path = repo.path.join("submission.json");
    let sub = ReviewSubmission {
        reviewer: ReviewerRef {
            provider: "claude".to_string(),
            model: "test-model".to_string(),
            session: "sess-cli".to_string(),
        },
        head_sha: head_sha.clone(),
        round: 1,
        verdict: Verdict::Approve,
        coverage: vec![CoverageClaim {
            path: "docs/guide.md".to_string(),
            state: ClaimState::Reviewed,
        }],
        findings: Vec::new(),
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-cli".to_string(),
    };
    fs::write(
        &submission_path,
        serde_json::to_string_pretty(&sub).expect("serialize sub"),
    )
    .expect("write sub");

    let elig_omitted_breaker = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("utf8"),
            "--submission",
            submission_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--current-head",
            &head_sha,
            "--requested-by",
            "human:alice",
        ])
        .output()
        .expect("run eligibility without --breaker-events");
    assert_eq!(
        elig_omitted_breaker.status.code(),
        Some(3),
        "omitting --breaker-events must fail closed to HumanOnly"
    );
    let omitted_report: EligibilityReport =
        serde_json::from_slice(&elig_omitted_breaker.stdout).expect("parse omitted report");
    assert_eq!(omitted_report.eligibility, MergeEligibility::HumanOnly);
    assert!(
        omitted_report
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::BreakerOpen { .. }))
    );

    let elig_open_derived = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("utf8"),
            "--submission",
            submission_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--current-head",
            &head_sha,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            unacked_events_path.to_str().expect("utf8"),
        ])
        .output()
        .expect("run eligibility with open breaker events");
    assert_eq!(elig_open_derived.status.code(), Some(3));
    let open_elig_report: EligibilityReport =
        serde_json::from_slice(&elig_open_derived.stdout).expect("parse open elig");
    assert_eq!(open_elig_report.eligibility, MergeEligibility::HumanOnly);
    assert!(open_elig_report.breaker_inputs_sha256.is_some());
    assert_eq!(open_elig_report.breaker_trip_id, Some(trip_id.clone()));

    let acked_policy = GatePolicy {
        trusted_requesters: vec!["human:alice".to_string()],
        breaker_ack: Some(trip_id.clone()),
        ..GatePolicy::default()
    };
    repo.write_file(
        DEFAULT_POLICY_REL_PATH,
        &serde_json::to_string_pretty(&acked_policy).expect("serialize acked policy"),
    );

    let breaker_ignores_uncommitted_worktree_ack = Command::new(bin_path())
        .args([
            "breaker",
            "--events",
            unacked_events_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &base_sha,
        ])
        .output()
        .expect("run breaker ignoring worktree ack");
    assert_eq!(
        breaker_ignores_uncommitted_worktree_ack.status.code(),
        Some(3),
        "working tree breaker_ack must be ignored; only base blob counts"
    );

    let acked_base_sha = repo.commit_all("human commits base-blob breaker_ack");
    repo.write_file("docs/guide.md", "initial\nupdated\nacked\n");
    let acked_head_sha = repo.commit_all("docs after breaker_ack");

    let breaker_closed_out = Command::new(bin_path())
        .args([
            "breaker",
            "--events",
            unacked_events_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &acked_base_sha,
        ])
        .output()
        .expect("run breaker closed with base policy ack");
    assert_eq!(breaker_closed_out.status.code(), Some(0));
    let parsed_closed: BreakerReport =
        serde_json::from_slice(&breaker_closed_out.stdout).expect("parse closed breaker");
    assert_eq!(parsed_closed.state, BreakerState::Closed);
    assert_eq!(
        parsed_closed.closed_by_policy_ack.as_deref(),
        Some(trip_id.as_str())
    );

    let acked_manifest_path = repo.path.join("manifest_acked.json");
    let acked_manifest_out = Command::new(bin_path())
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--base",
            &acked_base_sha,
            "--head",
            &acked_head_sha,
            "--out",
            acked_manifest_path.to_str().expect("utf8"),
        ])
        .output()
        .expect("run acked manifest");
    assert_eq!(acked_manifest_out.status.code(), Some(0));

    let acked_sub_path = repo.path.join("sub_acked.json");
    let acked_sub = ReviewSubmission {
        head_sha: acked_head_sha.clone(),
        ..sub
    };
    fs::write(
        &acked_sub_path,
        serde_json::to_string_pretty(&acked_sub).expect("serialize acked sub"),
    )
    .expect("write acked sub");

    let elig_auto = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            acked_manifest_path.to_str().expect("utf8"),
            "--submission",
            acked_sub_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--current-head",
            &acked_head_sha,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            unacked_events_path.to_str().expect("utf8"),
        ])
        .output()
        .expect("run eligibility auto after base-blob breaker_ack");
    assert_eq!(elig_auto.status.code(), Some(0));
    let elig_auto_report: EligibilityReport =
        serde_json::from_slice(&elig_auto.stdout).expect("parse auto elig");
    assert_eq!(elig_auto_report.eligibility, MergeEligibility::Auto);
    assert!(elig_auto_report.breaker_inputs_sha256.is_some());
    assert!(elig_auto_report.breaker_trip_id.is_none());

    let elig_override_open = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            acked_manifest_path.to_str().expect("utf8"),
            "--submission",
            acked_sub_path.to_str().expect("utf8"),
            "--repo-root",
            repo.path.to_str().expect("utf8"),
            "--current-head",
            &acked_head_sha,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            unacked_events_path.to_str().expect("utf8"),
            "--breaker-open",
        ])
        .output()
        .expect("run eligibility with healthy events plus explicit --breaker-open");
    assert_eq!(elig_override_open.status.code(), Some(3));
    let override_report: EligibilityReport =
        serde_json::from_slice(&elig_override_open.stdout).expect("parse override elig");
    assert_eq!(override_report.eligibility, MergeEligibility::HumanOnly);
    assert!(override_report.reasons.iter().any(|r| {
        matches!(
            r,
            EligibilityReason::BreakerOpen { causes }
                if causes.iter().any(|c| c == "CLI: explicit --breaker-open")
        )
    }));

    for forbidden in [
        "--disable-breaker",
        "--auto-close",
        "--skip-human-ack",
        "--no-guards",
    ] {
        let out = Command::new(bin_path())
            .args([
                "breaker",
                "--events",
                unacked_events_path.to_str().expect("utf8"),
                "--repo-root",
                repo.path.to_str().expect("utf8"),
                "--base",
                &acked_base_sha,
                forbidden,
            ])
            .output()
            .expect("run breaker with forbidden flag");
        assert_eq!(out.status.code(), Some(2));
    }
}
