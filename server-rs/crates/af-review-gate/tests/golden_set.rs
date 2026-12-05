use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_review_gate::breaker::{
    BreakerAck, BreakerCause, BreakerEvent, BreakerGuards, BreakerMetricsSnapshot, BreakerState,
    BreakerThresholds, apply_breaker_to_eligibility_input, evaluate_breaker,
    snapshot_from_metrics_input,
};
use af_review_gate::conform::{
    CONFORM_SCHEMA, ConformGuards, ConformReport, EligibilityTraceEvent, TraceEntry,
    check_trace_conformance, check_trace_conformance_with_guards,
};
use af_review_gate::eligibility::{
    EligibilityGuards, EligibilityInput, EligibilityReason, HumanSlotEvidence, MergeEligibility,
    Principal, evaluate_eligibility,
};
use af_review_gate::judge::{CoverageTerminal, GateDecision, GateGuards, GateReason, judge};
use af_review_gate::manifest::{HunkRange, ManifestBuildInput, NumberedLine, build_manifest};
use af_review_gate::metrics::{MetricsInput, UnitMetricsRecord, compute_metrics};
use af_review_gate::policy::{DEFAULT_POLICY_REL_PATH, GatePolicy};
use af_review_gate::rounds::{
    GateEvent, HumanAction, MAX_REJECTIONS_PER_ROUND, MAX_REVIEW_ROUNDS, RoundFoldError,
    RoundStage, RoundState, apply_round_event, fold_rounds,
};
use af_review_gate::submission::{
    ClaimState, CoverageClaim, Finding, FindingAge, FindingCloser, FindingKind, FindingOutcome,
    FindingRecord, FindingState, Lens, ReviewSubmission, ReviewerRef, Severity, Side, Verdict,
    compute_finding_id, parse_submission_json,
};
use af_review_gate::tier::{RiskTier, TierReason, classify_tier};
use serde_json::Value;

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "af-review-gate-golden-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn af_review_gate_bin() -> &'static str {
    env!("CARGO_BIN_EXE_af-review-gate")
}

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_temp_git_repo(dir: &Path) {
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "user.name", "Test User"]);
    run_git(dir, &["config", "user.email", "test@example.com"]);
}

fn load_golden_fixture(case_dir: &str) -> (String, ReviewSubmission, Value) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("golden")
        .join(case_dir);
    let diff = fs::read_to_string(dir.join("diff.patch")).expect("read diff.patch");
    let sub_raw = fs::read_to_string(dir.join("submission.json")).expect("read submission.json");
    let submission = parse_submission_json(&sub_raw).expect("parse submission.json");
    let expected_raw = fs::read_to_string(dir.join("expected.json")).expect("read expected.json");
    let expected: Value = serde_json::from_str(&expected_raw).expect("parse expected.json");
    (diff, submission, expected)
}

fn decision_str(d: GateDecision) -> &'static str {
    match d {
        GateDecision::Accept => "accept",
        GateDecision::Reject => "reject",
        GateDecision::NeedsHuman => "needs_human",
    }
}

fn terminal_str(t: CoverageTerminal) -> &'static str {
    match t {
        CoverageTerminal::Complete => "complete",
        CoverageTerminal::Partial => "partial",
        CoverageTerminal::Failed => "failed",
    }
}

fn tier_str(t: RiskTier) -> &'static str {
    match t {
        RiskTier::Low => "low",
        RiskTier::Standard => "standard",
        RiskTier::HumanRequired => "human_required",
    }
}

fn eligibility_str(e: MergeEligibility) -> &'static str {
    match e {
        MergeEligibility::Auto => "auto",
        MergeEligibility::HumanOnly => "human_only",
    }
}

fn age_str(a: FindingAge) -> &'static str {
    match a {
        FindingAge::NewSinceLastReview => "new_since_last_review",
        FindingAge::PresentAtFirstReview => "present_at_first_review",
        FindingAge::PreExisting => "pre_existing",
    }
}

fn sample_reviewer() -> ReviewerRef {
    ReviewerRef {
        provider: "local".to_string(),
        model: "deterministic-fixture".to_string(),
        session: "s-golden".to_string(),
    }
}

fn blocking_finding(path: &str, line: u32, message: &str) -> Finding {
    Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some(path.to_string()),
        line: Some(line),
        side: Side::New,
        snippet: None,
        class: Some("defect".to_string()),
        message: message.to_string(),
    }
}

#[test]
fn conform_valid_multi_round_breaker_and_eligibility_trace_passes_library_and_cli() {
    let mut breached = BreakerMetricsSnapshot::healthy_default();
    breached.auto_merge_reverts_in_window = 1;
    let healthy = BreakerMetricsSnapshot::healthy_default();

    let trip_events = vec![
        BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: breached.clone(),
        },
        BreakerEvent::InputObserved {
            generation: 2,
            metrics_snapshot: healthy.clone(),
        },
    ];
    let trip_report = evaluate_breaker(
        &trip_events,
        &BreakerThresholds::default(),
        None,
        &BreakerGuards::default(),
    );
    let trip_id = trip_report.trip_id.expect("trip id");

    let finding = FindingRecord {
        finding_id: "f-01".to_string(),
        path: Some("docs/guide.md".to_string()),
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        first_round: 1,
        age: FindingAge::NewSinceLastReview,
        corroborated_by: 0,
        state: FindingState::Open,
        outcome: None,
        closed_by: None,
        reason_sha256: None,
        repeats: 0,
    };

    let entries = [
        TraceEntry::Round(GateEvent::ManifestBuilt {
            head_sha: "h1".to_string(),
            round: 1,
            reviewable_paths: vec!["docs/guide.md".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        }),
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: breached,
        }),
        TraceEntry::Round(GateEvent::SubmissionJudged {
            head_sha: "h1".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![finding],
            resolved_finding_ids: Vec::new(),
        }),
        TraceEntry::Round(GateEvent::HeadUpdated {
            new_head_sha: "h2".to_string(),
            touched_paths: vec!["docs/guide.md".to_string()],
        }),
        TraceEntry::Round(GateEvent::ManifestBuilt {
            head_sha: "h2".to_string(),
            round: 2,
            reviewable_paths: vec!["docs/guide.md".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        }),
        TraceEntry::Round(GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: vec!["f-01".to_string()],
        }),
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 2,
            metrics_snapshot: healthy,
        }),
        TraceEntry::Breaker(BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "ledger-ack-1".to_string(),
            ack_generation: 2,
        })),
        TraceEntry::Eligibility(EligibilityTraceEvent {
            head_sha: "h2".to_string(),
            tier: RiskTier::Low,
            requested_by: Principal::Human {
                principal_id: "alice".to_string(),
            },
            human_slot_evidence: None,
            eligibility: MergeEligibility::Auto,
            allow_standard_human_requested: false,
            trusted_requesters: vec!["human:alice".to_string()],
        }),
        TraceEntry::Round(GateEvent::HumanDecision {
            actor: "human:alice".to_string(),
            record_ref: "merge-rec-1".to_string(),
            action: HumanAction::ApproveAndMerge,
            target_finding_id: None,
        }),
    ];

    let jsonl = entries
        .iter()
        .map(|e| serde_json::to_string(e).expect("serialize entry"))
        .collect::<Vec<_>>()
        .join("\n");

    let report = check_trace_conformance(&jsonl, None, Some(&trip_id));
    assert_eq!(report.schema, CONFORM_SCHEMA);
    assert!(report.valid, "violations: {:?}", report.violations);
    assert_eq!(report.entries_checked, 10);
    assert_eq!(report.parse_errors, 0);
    assert_eq!(
        report.final_round_state.as_ref().map(|s| s.stage),
        Some(RoundStage::Merged)
    );
    assert_eq!(
        report.final_breaker_report.as_ref().map(|b| b.state),
        Some(BreakerState::Closed)
    );
    assert_eq!(report.final_eligibility, Some(MergeEligibility::Auto));

    let tmp = TempDir::new("conform-base-blob");
    let repo = tmp.path().join("repo");
    fs::create_dir_all(repo.join(".agent-flow")).expect("mkdir .agent-flow");
    init_temp_git_repo(&repo);
    let policy = GatePolicy {
        breaker_ack: Some(trip_id),
        ..GatePolicy::default()
    };
    fs::write(
        repo.join(DEFAULT_POLICY_REL_PATH),
        serde_json::to_vec_pretty(&policy).expect("ser policy"),
    )
    .expect("write base policy");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "base with breaker_ack"]);
    let base_sha = run_git(&repo, &["rev-parse", "HEAD"]);

    let tampered_wt_policy = GatePolicy {
        breaker_ack: Some("trip-wrong".to_string()),
        ..GatePolicy::default()
    };
    fs::write(
        repo.join(DEFAULT_POLICY_REL_PATH),
        serde_json::to_vec_pretty(&tampered_wt_policy).expect("ser wt"),
    )
    .expect("write wt policy");

    let trace_path = tmp.path().join("trace.jsonl");
    fs::write(&trace_path, format!("{jsonl}\n")).expect("write trace");

    let out = Command::new(af_review_gate_bin())
        .args([
            "conform",
            "--trace",
            trace_path.to_str().expect("utf8"),
            "--repo-root",
            repo.to_str().expect("utf8"),
            "--base",
            &base_sha,
        ])
        .output()
        .expect("run conform cli");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cli_report: ConformReport =
        serde_json::from_slice(&out.stdout).expect("parse conform output");
    assert!(cli_report.valid);
}

#[test]
fn conform_model_oracle_rejects_empty_out_of_order_i1_i4_i5_i6_i7_i8_i9_and_consecutive_acks_disable_to_fail()
 {
    let empty_on = check_trace_conformance("   \n\n", None, None);
    assert!(!empty_on.valid);
    assert_eq!(empty_on.violations[0].code, "empty_trace");
    let empty_off = check_trace_conformance_with_guards(
        "   \n",
        None,
        None,
        &ConformGuards {
            reject_empty_trace: false,
            ..ConformGuards::default()
        },
    );
    assert!(empty_off.valid);

    let out_of_order = serde_json::to_string(&TraceEntry::Round(GateEvent::SubmissionJudged {
        head_sha: "h1".to_string(),
        verdict: Verdict::Approve,
        decision: GateDecision::Accept,
        coverage_terminal: CoverageTerminal::Complete,
        findings: Vec::new(),
        resolved_finding_ids: Vec::new(),
    }))
    .expect("ser");
    let rep_order = check_trace_conformance(&out_of_order, None, None);
    assert!(!rep_order.valid);
    assert_eq!(rep_order.violations[0].code, "invalid_transition");

    let mut i1_i4_entries = Vec::new();
    for round in 1..=3u8 {
        let head = format!("h{round}");
        if round > 1 {
            i1_i4_entries.push(TraceEntry::Round(GateEvent::HeadUpdated {
                new_head_sha: head.clone(),
                touched_paths: vec!["src/a.rs".to_string()],
            }));
        }
        i1_i4_entries.push(TraceEntry::Round(GateEvent::ManifestBuilt {
            head_sha: head.clone(),
            round,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        }));
        i1_i4_entries.push(TraceEntry::Round(GateEvent::SubmissionJudged {
            head_sha: head,
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        }));
    }
    i1_i4_entries.push(TraceEntry::Round(GateEvent::ManifestBuilt {
        head_sha: "h4".to_string(),
        round: 4,
        reviewable_paths: vec!["src/a.rs".to_string()],
        hunks_by_path: BTreeMap::new(),
        auto_rereview: true,
    }));
    let i1_i4_jsonl = i1_i4_entries
        .iter()
        .map(|e| serde_json::to_string(e).expect("ser"))
        .collect::<Vec<_>>()
        .join("\n");
    let rep_i1_i4 = check_trace_conformance(&i1_i4_jsonl, None, None);
    assert!(!rep_i1_i4.valid);
    assert!(
        rep_i1_i4
            .violations
            .iter()
            .any(|v| v.code == "i4_needs_human_requires_human_decision")
    );

    let i6_i8_entries = [
        TraceEntry::Round(GateEvent::ManifestBuilt {
            head_sha: "h1".to_string(),
            round: 1,
            reviewable_paths: vec!["docs/a.md".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        }),
        TraceEntry::Round(GateEvent::SubmissionJudged {
            head_sha: "h1".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        }),
        TraceEntry::Eligibility(EligibilityTraceEvent {
            head_sha: "h1".to_string(),
            tier: RiskTier::Low,
            requested_by: Principal::Human {
                principal_id: "alice".to_string(),
            },
            human_slot_evidence: Some(HumanSlotEvidence {
                principal: Principal::Agent {
                    agent_id: "reviewer-bot".to_string(),
                },
                record_ref: "forged-slot".to_string(),
                head_sha: "h1".to_string(),
            }),
            eligibility: MergeEligibility::Auto,
            allow_standard_human_requested: false,
            trusted_requesters: vec!["human:alice".to_string()],
        }),
        TraceEntry::Round(GateEvent::HeadUpdated {
            new_head_sha: "h2".to_string(),
            touched_paths: vec!["docs/a.md".to_string()],
        }),
        TraceEntry::Eligibility(EligibilityTraceEvent {
            head_sha: "h1".to_string(),
            tier: RiskTier::Low,
            requested_by: Principal::Human {
                principal_id: "alice".to_string(),
            },
            human_slot_evidence: None,
            eligibility: MergeEligibility::Auto,
            allow_standard_human_requested: false,
            trusted_requesters: vec!["human:alice".to_string()],
        }),
    ];
    let i6_i8_jsonl = i6_i8_entries
        .iter()
        .map(|e| serde_json::to_string(e).expect("ser"))
        .collect::<Vec<_>>()
        .join("\n");
    let rep_i6_i8_on = check_trace_conformance(&i6_i8_jsonl, None, None);
    assert!(!rep_i6_i8_on.valid);
    assert!(
        rep_i6_i8_on
            .violations
            .iter()
            .any(|v| v.code == "i6_invariant_violation" && v.line == 3)
    );
    assert!(
        rep_i6_i8_on
            .violations
            .iter()
            .any(|v| v.code == "i8_invariant_violation" && v.line == 5)
    );
    let rep_i6_i8_off = check_trace_conformance_with_guards(
        &i6_i8_jsonl,
        None,
        None,
        &ConformGuards {
            enforce_model_oracle: false,
            reject_empty_trace: true,
        },
    );
    assert!(rep_i6_i8_off.valid);

    let i9_entries = [
        TraceEntry::Round(GateEvent::ManifestBuilt {
            head_sha: "h1".to_string(),
            round: 1,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        }),
        TraceEntry::Round(GateEvent::SubmissionJudged {
            head_sha: "h1".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![FindingRecord {
                finding_id: "f-self-closed".to_string(),
                path: Some("src/a.rs".to_string()),
                severity: Severity::Blocking,
                kind: FindingKind::Defect,
                lens: Lens::Bug,
                first_round: 1,
                age: FindingAge::NewSinceLastReview,
                corroborated_by: 0,
                state: FindingState::Closed,
                outcome: Some(FindingOutcome::NotWorthFixing),
                closed_by: Some(FindingCloser::Author),
                reason_sha256: Some("abc".to_string()),
                repeats: 0,
            }],
            resolved_finding_ids: Vec::new(),
        }),
    ];
    let i9_jsonl = i9_entries
        .iter()
        .map(|e| serde_json::to_string(e).expect("ser"))
        .collect::<Vec<_>>()
        .join("\n");
    let rep_i9 = check_trace_conformance(&i9_jsonl, None, None);
    assert!(!rep_i9.valid);
    assert!(
        rep_i9
            .violations
            .iter()
            .any(|v| v.code == "i9_invariant_violation")
    );

    let mut breached = BreakerMetricsSnapshot::healthy_default();
    breached.auto_merge_reverts_in_window = 1;
    let consecutive_acks = [
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: breached,
        }),
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 2,
            metrics_snapshot: BreakerMetricsSnapshot::healthy_default(),
        }),
        TraceEntry::Breaker(BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "rec-1".to_string(),
            ack_generation: 2,
        })),
        TraceEntry::Breaker(BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "rec-2".to_string(),
            ack_generation: 2,
        })),
        TraceEntry::Breaker(BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Agent {
                agent_id: "reviewer-bot".to_string(),
            },
            record_ref: "forged-3".to_string(),
            ack_generation: 2,
        })),
    ];
    let consec_jsonl = consecutive_acks
        .iter()
        .map(|e| serde_json::to_string(e).expect("ser"))
        .collect::<Vec<_>>()
        .join("\n");
    let rep_consec = check_trace_conformance(&consec_jsonl, None, None);
    assert!(!rep_consec.valid);
    assert_eq!(rep_consec.violations.len(), 3);
    assert_eq!(rep_consec.violations[0].line, 3);
    assert!(
        rep_consec.violations[0]
            .message
            .contains("missing_or_mismatched_policy_ack")
    );
    assert_eq!(rep_consec.violations[1].line, 4);
    assert!(
        rep_consec.violations[1]
            .message
            .contains("missing_or_mismatched_policy_ack")
    );
    assert_eq!(rep_consec.violations[2].line, 5);
    assert!(
        rep_consec.violations[2]
            .message
            .contains("non_human_principal")
    );

    let tmp = TempDir::new("conform-cli-errors");
    let empty_path = tmp.path().join("empty.jsonl");
    fs::write(&empty_path, "\n  \n").expect("write empty");
    let cli_empty = Command::new(af_review_gate_bin())
        .args(["conform", "--trace", empty_path.to_str().expect("utf8")])
        .output()
        .expect("run conform empty");
    assert_eq!(cli_empty.status.code(), Some(1));

    let bad_path = tmp.path().join("bad.jsonl");
    fs::write(
        &bad_path,
        "{\"stream\":\"round\",\"payload\":{},\"extra\":1}\n",
    )
    .expect("write bad");
    let cli_parse = Command::new(af_review_gate_bin())
        .args(["conform", "--trace", bad_path.to_str().expect("utf8")])
        .output()
        .expect("run conform parse err");
    assert_eq!(cli_parse.status.code(), Some(2));
}

#[test]
fn conform_post_ack_healthy_observation_and_retrip_trip_id_match() {
    let mut breached_g1 = BreakerMetricsSnapshot::healthy_default();
    breached_g1.auto_merge_reverts_in_window = 1;
    let healthy = BreakerMetricsSnapshot::healthy_default();

    let trip1_report = evaluate_breaker(
        &[
            BreakerEvent::InputObserved {
                generation: 1,
                metrics_snapshot: breached_g1.clone(),
            },
            BreakerEvent::InputObserved {
                generation: 2,
                metrics_snapshot: healthy.clone(),
            },
        ],
        &BreakerThresholds::default(),
        None,
        &BreakerGuards::default(),
    );
    let trip1_id = trip1_report.trip_id.expect("trip1 id");

    let post_ack_healthy_entries = [
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: breached_g1.clone(),
        }),
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 2,
            metrics_snapshot: healthy.clone(),
        }),
        TraceEntry::Breaker(BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "ack-rec-1".to_string(),
            ack_generation: 2,
        })),
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 3,
            metrics_snapshot: healthy.clone(),
        }),
    ];
    let post_ack_jsonl = post_ack_healthy_entries
        .iter()
        .map(|e| serde_json::to_string(e).expect("ser"))
        .collect::<Vec<_>>()
        .join("\n");

    let post_ack_report = check_trace_conformance(&post_ack_jsonl, None, Some(&trip1_id));
    assert!(
        post_ack_report.valid,
        "post-ack healthy observation must not trigger model_impl_divergence: {:?}",
        post_ack_report.violations
    );
    assert_eq!(
        post_ack_report
            .final_breaker_report
            .as_ref()
            .map(|r| r.state),
        Some(BreakerState::Closed)
    );

    let tmp = TempDir::new("conform-post-ack");
    let repo = tmp.path().join("repo");
    fs::create_dir_all(repo.join(".agent-flow")).expect("mkdir .agent-flow");
    init_temp_git_repo(&repo);
    let policy = GatePolicy {
        breaker_ack: Some(trip1_id.clone()),
        ..GatePolicy::default()
    };
    fs::write(
        repo.join(DEFAULT_POLICY_REL_PATH),
        serde_json::to_vec_pretty(&policy).expect("ser policy"),
    )
    .expect("write policy");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "base"]);
    let base_sha = run_git(&repo, &["rev-parse", "HEAD"]);

    let trace_path = tmp.path().join("post-ack.jsonl");
    fs::write(&trace_path, format!("{post_ack_jsonl}\n")).expect("write trace");
    let cli_out = Command::new(af_review_gate_bin())
        .args([
            "conform",
            "--trace",
            trace_path.to_str().expect("utf8"),
            "--repo-root",
            repo.to_str().expect("utf8"),
            "--base",
            &base_sha,
        ])
        .output()
        .expect("run conform post-ack");
    assert_eq!(
        cli_out.status.code(),
        Some(0),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&cli_out.stdout),
        String::from_utf8_lossy(&cli_out.stderr)
    );

    let mut breached_g3 = BreakerMetricsSnapshot::healthy_default();
    breached_g3.main_ci_green_to_red_transitions = 1;
    let retrip_entries = [
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: breached_g1,
        }),
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 2,
            metrics_snapshot: healthy,
        }),
        TraceEntry::Breaker(BreakerEvent::HumanAck(BreakerAck {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "ack-rec-1".to_string(),
            ack_generation: 2,
        })),
        TraceEntry::Breaker(BreakerEvent::InputObserved {
            generation: 3,
            metrics_snapshot: breached_g3,
        }),
    ];
    let retrip_jsonl = retrip_entries
        .iter()
        .map(|e| serde_json::to_string(e).expect("ser"))
        .collect::<Vec<_>>()
        .join("\n");

    let retrip_report = check_trace_conformance(&retrip_jsonl, None, Some(&trip1_id));
    assert!(
        retrip_report.valid,
        "re-trip after valid ack must agree on trip_id without divergence: {:?}",
        retrip_report.violations
    );
    let final_brk = retrip_report.final_breaker_report.expect("breaker report");
    assert_eq!(final_brk.state, BreakerState::Open);
    assert_eq!(final_brk.tripped_generation, Some(3));
    assert_ne!(final_brk.trip_id.as_deref(), Some(trip1_id.as_str()));
}

#[test]
fn golden_g01_pr126_large_change_low_coverage() {
    let (diff, sub, expected) = load_golden_fixture("g01");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g1",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g1",
        round: sub.round,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);
    assert_eq!(
        report.coverage.total as u64,
        expected["coverage_total"].as_u64().expect("u64")
    );
    assert_eq!(
        report.coverage.reviewed as u64,
        expected["coverage_reviewed"].as_u64().expect("u64")
    );
    assert_eq!(
        report.coverage.unmentioned as u64,
        expected["coverage_unmentioned"].as_u64().expect("u64")
    );
    assert_eq!(
        terminal_str(report.coverage.terminal),
        expected["coverage_terminal"]
    );
    assert!(
        report
            .reasons
            .iter()
            .any(|r| matches!(r, GateReason::CoverageIncomplete { .. }))
    );
}

#[test]
fn golden_g02_pr134_large_change_low_coverage() {
    let (diff, sub, expected) = load_golden_fixture("g02");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g2",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g2",
        round: sub.round,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);
    assert_eq!(
        report.coverage.total as u64,
        expected["coverage_total"].as_u64().expect("u64")
    );
    assert_eq!(
        report.coverage.reviewed as u64,
        expected["coverage_reviewed"].as_u64().expect("u64")
    );
    assert_eq!(
        report.coverage.unmentioned as u64,
        expected["coverage_unmentioned"].as_u64().expect("u64")
    );
    assert_eq!(
        terminal_str(report.coverage.terminal),
        expected["coverage_terminal"]
    );
    assert!(
        report
            .reasons
            .iter()
            .any(|r| matches!(r, GateReason::CoverageIncomplete { paths } if paths.len() == 11))
    );
}

#[test]
fn golden_g03_pr136_review_did_not_run_and_rejection_cap() {
    let (diff, sub, expected) = load_golden_fixture("g03");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g3",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g3",
        round: sub.round,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let state = RoundState {
        rejections_in_round: MAX_REJECTIONS_PER_ROUND,
        ..RoundState::default()
    };
    let report = judge(&manifest, &sub, &state, &GateGuards::default());
    assert_eq!(decision_str(report.decision), expected["decision"]);
    assert_eq!(
        report.coverage.total as u64,
        expected["coverage_total"].as_u64().expect("u64")
    );
    assert_eq!(
        report.coverage.unmentioned as u64,
        expected["coverage_unmentioned"].as_u64().expect("u64")
    );
    assert_eq!(
        terminal_str(report.coverage.terminal),
        expected["coverage_terminal"]
    );
    assert!(
        report
            .reasons
            .iter()
            .any(|r| matches!(r, GateReason::RejectionCapExceeded { .. }))
    );
}

#[test]
fn golden_g04_pr82_file_limit_skipped_partial_coverage() {
    let (diff, sub, expected) = load_golden_fixture("g04");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g4",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g4",
        round: sub.round,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);
    assert_eq!(
        report.coverage.skipped as u64,
        expected["coverage_skipped"].as_u64().expect("u64")
    );
    assert_eq!(
        terminal_str(report.coverage.terminal),
        expected["coverage_terminal"]
    );
    assert!(
        report
            .reasons
            .iter()
            .any(|r| matches!(r, GateReason::PartialCoverageApprove { .. }))
    );
}

#[test]
fn golden_g05_pr80_three_findings_fixed_by_followup_diff() {
    let (diff_r2, sub_r2, expected) = load_golden_fixture("g05");
    assert_eq!(sub_r2.responses.len(), 3);

    let policy = GatePolicy::default();
    let diff_r1 = "diff --git a/src/target.rs b/src/target.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/target.rs\n@@ -0,0 +1,3 @@\n+let a = 1;\n+let b = 2;\n+let c = 3;\n";
    let manifest_r1 = build_manifest(&ManifestBuildInput {
        base_sha: "base-g5",
        head_sha: "head-g5-r1",
        range_base_sha: "base-g5",
        round: 1,
        diff_text: diff_r1,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let sub_r1 = ReviewSubmission {
        reviewer: sample_reviewer(),
        head_sha: "head-g5-r1".to_string(),
        round: 1,
        verdict: Verdict::RequestChanges,
        coverage: vec![CoverageClaim {
            path: "src/target.rs".to_string(),
            state: ClaimState::Reviewed,
        }],
        findings: vec![
            blocking_finding("src/target.rs", 1, "fix a"),
            blocking_finding("src/target.rs", 2, "fix b"),
            blocking_finding("src/target.rs", 3, "fix c"),
        ],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-g5-r1".to_string(),
    };
    let rep_r1 = judge(
        &manifest_r1,
        &sub_r1,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(rep_r1.decision, GateDecision::Accept);

    let round_state = fold_rounds(&[
        GateEvent::ManifestBuilt {
            head_sha: "head-g5-r1".to_string(),
            round: 1,
            reviewable_paths: vec!["src/target.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
        GateEvent::SubmissionJudged {
            head_sha: "head-g5-r1".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: rep_r1.findings,
            resolved_finding_ids: Vec::new(),
        },
        GateEvent::HeadUpdated {
            new_head_sha: sub_r2.head_sha.clone(),
            touched_paths: vec!["src/target.rs".to_string()],
        },
        GateEvent::ManifestBuilt {
            head_sha: sub_r2.head_sha.clone(),
            round: 2,
            reviewable_paths: vec!["src/target.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
    ])
    .expect("fold g5");

    let manifest_r2 = build_manifest(&ManifestBuildInput {
        base_sha: "base-g5",
        head_sha: &sub_r2.head_sha,
        range_base_sha: "head-g5-r1",
        round: 2,
        diff_text: &diff_r2,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let rep_r2 = judge(&manifest_r2, &sub_r2, &round_state, &GateGuards::default());
    assert_eq!(decision_str(rep_r2.decision), expected["decision"]);
    assert_eq!(
        rep_r2.findings.len() as u64,
        expected["fixed_count"].as_u64().expect("u64")
    );
    assert!(rep_r2.findings.iter().all(|rec| {
        rec.state == FindingState::Closed
            && rec.outcome == Some(FindingOutcome::Fixed)
            && rec.closed_by
                == Some(FindingCloser::Diff {
                    head: sub_r2.head_sha.clone(),
                })
    }));
}

#[test]
fn golden_g06_pr125_151_153_unresolved_p1_blocks_approve() {
    let (diff, sub_r2, expected) = load_golden_fixture("g06");
    let policy = GatePolicy::default();
    let manifest_r1 = build_manifest(&ManifestBuildInput {
        base_sha: "base-g6",
        head_sha: &sub_r2.head_sha,
        range_base_sha: "base-g6",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let p1 = blocking_finding("src/p125.rs", 1, "P1 race condition");
    let p1_id = compute_finding_id(&p1);
    let sub_r1 = ReviewSubmission {
        reviewer: sample_reviewer(),
        head_sha: sub_r2.head_sha.clone(),
        round: 1,
        verdict: Verdict::RequestChanges,
        coverage: vec![CoverageClaim {
            path: "src/p125.rs".to_string(),
            state: ClaimState::Reviewed,
        }],
        findings: vec![p1],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-g6-r1".to_string(),
    };
    let rep_r1 = judge(
        &manifest_r1,
        &sub_r1,
        &RoundState::default(),
        &GateGuards::default(),
    );
    let round_state = fold_rounds(&[
        GateEvent::ManifestBuilt {
            head_sha: sub_r2.head_sha.clone(),
            round: 1,
            reviewable_paths: vec!["src/p125.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
        GateEvent::SubmissionJudged {
            head_sha: sub_r2.head_sha.clone(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: rep_r1.findings,
            resolved_finding_ids: Vec::new(),
        },
        GateEvent::ManifestBuilt {
            head_sha: sub_r2.head_sha.clone(),
            round: 2,
            reviewable_paths: vec!["src/p125.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
    ])
    .expect("fold g6");

    let manifest_r2 = build_manifest(&ManifestBuildInput {
        base_sha: "base-g6",
        head_sha: &sub_r2.head_sha,
        range_base_sha: "base-g6",
        round: 2,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let rep_r2 = judge(&manifest_r2, &sub_r2, &round_state, &GateGuards::default());
    assert_eq!(decision_str(rep_r2.decision), expected["decision"]);
    assert!(rep_r2.reasons.iter().any(|r| matches!(
        r,
        GateReason::UnresolvedFinding { finding_ids } if finding_ids.contains(&p1_id)
    )));
}

#[test]
fn golden_g07_pr157_medium_change_complete_coverage_and_approve_block() {
    let (diff, sub_req, expected) = load_golden_fixture("g07");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g7",
        head_sha: &sub_req.head_sha,
        range_base_sha: "base-g7",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let rep_req = judge(
        &manifest,
        &sub_req,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(rep_req.decision), expected["decision"]);
    assert_eq!(
        rep_req.coverage.total as u64,
        expected["coverage_total"].as_u64().expect("u64")
    );
    assert_eq!(
        terminal_str(rep_req.coverage.terminal),
        expected["coverage_terminal"]
    );

    let sub_approve = ReviewSubmission {
        verdict: Verdict::Approve,
        ..sub_req
    };
    let rep_approve = judge(
        &manifest,
        &sub_approve,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(
        decision_str(rep_approve.decision),
        expected["approve_decision"]
    );
    assert!(
        rep_approve
            .reasons
            .iter()
            .any(|r| matches!(r, GateReason::ApproveWithBlocking { count: 3 }))
    );
}

#[test]
fn golden_g08_95350e683_round_53_capped_at_three_rounds() {
    let (diff, sub_r4, expected) = load_golden_fixture("g08");
    let mut state = RoundState::default();
    for round in 1..=3u8 {
        let head = format!("sha-r{round}");
        if round > 1 {
            state = apply_round_event(
                &state,
                &GateEvent::HeadUpdated {
                    new_head_sha: head.clone(),
                    touched_paths: vec!["src/loop.rs".to_string()],
                },
            )
            .expect("head updated");
        }
        state = apply_round_event(
            &state,
            &GateEvent::ManifestBuilt {
                head_sha: head.clone(),
                round,
                reviewable_paths: vec!["src/loop.rs".to_string()],
                hunks_by_path: BTreeMap::new(),
                auto_rereview: false,
            },
        )
        .expect("manifest built");
        state = apply_round_event(
            &state,
            &GateEvent::SubmissionJudged {
                head_sha: head,
                verdict: Verdict::RequestChanges,
                decision: GateDecision::Accept,
                coverage_terminal: CoverageTerminal::Complete,
                findings: Vec::new(),
                resolved_finding_ids: Vec::new(),
            },
        )
        .expect("judged");
    }
    assert_eq!(state.stage, RoundStage::NeedsHuman);
    assert!(state.cap_reached_needs_human);
    assert_eq!(state.opened_rounds, MAX_REVIEW_ROUNDS);
    assert_eq!(
        apply_round_event(
            &state,
            &GateEvent::ManifestBuilt {
                head_sha: sub_r4.head_sha.clone(),
                round: 4,
                reviewable_paths: vec!["src/loop.rs".to_string()],
                hunks_by_path: BTreeMap::new(),
                auto_rereview: true,
            },
        ),
        Err(RoundFoldError::NeedsHumanRequiresHumanDecision)
    );

    let policy = GatePolicy::default();
    let manifest_r4 = build_manifest(&ManifestBuildInput {
        base_sha: "base-g8",
        head_sha: &sub_r4.head_sha,
        range_base_sha: "base-g8",
        round: sub_r4.round,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let rep_r4 = judge(&manifest_r4, &sub_r4, &state, &GateGuards::default());
    assert_eq!(decision_str(rep_r4.decision), expected["decision"]);
    assert!(rep_r4.reasons.iter().any(|r| matches!(
        r,
        GateReason::RoundCapExceeded {
            round: 4,
            max_rounds: 3
        }
    )));
}

#[test]
fn golden_g09_9f6251152_adr_collision_deferred_per_spec_6_1_and_standard_tier() {
    let (diff, sub, expected) = load_golden_fixture("g09");
    assert_eq!(expected["collision_check_deferred_per_spec_6_1"], true);
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g9",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g9",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier_str(tier.tier), expected["tier"]);
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);
}

#[test]
fn golden_g10_1b1862c79_80c1c406d_cross_file_context_type_d() {
    let (diff, sub, expected) = load_golden_fixture("g10");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g10",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g10",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier_str(tier.tier), expected["tier"]);
}

#[test]
fn golden_g11_b20e50a99_runtime_layout_type_e_negative_case() {
    let (diff, sub, expected) = load_golden_fixture("g11");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g11",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g11",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier_str(tier.tier), expected["tier"]);
}

#[test]
fn golden_g12_docs_only_low_tier_complete_and_auto_eligible() {
    let (diff, sub, expected) = load_golden_fixture("g12");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g12",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g12",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let tier = classify_tier(&manifest, &policy);
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);
    assert_eq!(
        terminal_str(report.coverage.terminal),
        expected["coverage_terminal"]
    );
    assert_eq!(tier_str(tier.tier), expected["tier"]);

    let elig = evaluate_eligibility(
        &EligibilityInput {
            manifest_sha256: manifest.canonical_sha256(),
            manifest_policy_sha256: manifest.policy_sha256.clone(),
            manifest_head_sha: manifest.head_sha.clone(),
            current_head_sha: sub.head_sha.clone(),
            tier_outcome: tier,
            requested_by: Principal::Human {
                principal_id: "alice".to_string(),
            },
            human_slot_evidence: None,
            gate_report: report,
            breaker_open: false,
            breaker_causes: Vec::new(),
            breaker_inputs_sha256: None,
            breaker_trip_id: None,
            allow_standard_human_requested: false,
            trusted_requesters: vec!["human:alice".to_string()],
        },
        &EligibilityGuards::default(),
    );
    assert_eq!(eligibility_str(elig.eligibility), expected["eligibility"]);

    let lock_diff = "diff --git a/Cargo.lock b/Cargo.lock\nnew file mode 100644\n--- /dev/null\n+++ b/Cargo.lock\n@@ -0,0 +1,1 @@\n+version = 4\n";
    let lock_manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g12-lock",
        head_sha: "head-g12-lock",
        range_base_sha: "base-g12-lock",
        round: 1,
        diff_text: lock_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let lock_sub = ReviewSubmission {
        reviewer: sample_reviewer(),
        head_sha: "head-g12-lock".to_string(),
        round: 1,
        verdict: Verdict::Approve,
        coverage: Vec::new(),
        findings: Vec::new(),
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-g12-lock".to_string(),
    };
    let lock_rep = judge(
        &lock_manifest,
        &lock_sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(lock_rep.coverage.total, 0);
    assert_eq!(lock_rep.coverage.terminal, CoverageTerminal::Complete);
}

#[test]
fn golden_g13_pr162_four_commits_after_review_stale_eligibility() {
    let (diff, sub, expected) = load_golden_fixture("g13");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g13",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g13",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let tier = classify_tier(&manifest, &policy);
    let report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(report.decision), expected["decision"]);

    let current_head = expected["current_head_sha"].as_str().expect("str");
    let elig = evaluate_eligibility(
        &EligibilityInput {
            manifest_sha256: manifest.canonical_sha256(),
            manifest_policy_sha256: manifest.policy_sha256.clone(),
            manifest_head_sha: manifest.head_sha.clone(),
            current_head_sha: current_head.to_string(),
            tier_outcome: tier,
            requested_by: Principal::Human {
                principal_id: "alice".to_string(),
            },
            human_slot_evidence: None,
            gate_report: report,
            breaker_open: false,
            breaker_causes: Vec::new(),
            breaker_inputs_sha256: None,
            breaker_trip_id: None,
            allow_standard_human_requested: false,
            trusted_requesters: vec!["human:alice".to_string()],
        },
        &EligibilityGuards::default(),
    );
    assert_eq!(eligibility_str(elig.eligibility), expected["eligibility"]);
    assert!(
        elig.reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::StaleEligibility { .. }))
    );

    let stale_state = fold_rounds(&[
        GateEvent::ManifestBuilt {
            head_sha: sub.head_sha.clone(),
            round: 1,
            reviewable_paths: vec!["docs/release-notes.md".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
        GateEvent::SubmissionJudged {
            head_sha: sub.head_sha,
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
        GateEvent::HeadUpdated {
            new_head_sha: current_head.to_string(),
            touched_paths: vec!["docs/release-notes.md".to_string()],
        },
    ])
    .expect("fold stale");
    assert_eq!(stale_state.stage, RoundStage::Stale);
}

#[test]
fn golden_g14_post_merge_review_timestamps_derive_unreviewed_and_trip_b5() {
    let (diff, sub, expected) = load_golden_fixture("g14");
    let before_merge_unit = UnitMetricsRecord {
        unit_id: "pr-reviewed-before-merge".to_string(),
        tier: RiskTier::Low,
        eligibility: Some(MergeEligibility::Auto),
        auto_merged: true,
        review_evaluated: true,
        review_completed_at_epoch_sec: Some(1_700_000_100),
        merged_at_epoch_sec: Some(1_700_000_200),
        coverage_terminal: Some(CoverageTerminal::Complete),
        ..UnitMetricsRecord::default()
    };
    assert_eq!(
        before_merge_unit.is_unreviewed_merge(),
        expected["before_merge_unreviewed"].as_bool().expect("bool")
    );
    let metrics_before = compute_metrics(&MetricsInput {
        units: vec![before_merge_unit.clone()],
        ..MetricsInput::default()
    });
    assert_eq!(metrics_before.convergence.reviewed_units, 1);
    assert_eq!(metrics_before.convergence.accepted_approved_units, 1);
    let thresholds = BreakerThresholds::default();
    let snap_before = snapshot_from_metrics_input(
        &MetricsInput {
            units: vec![before_merge_unit],
            ..MetricsInput::default()
        },
        &thresholds,
    );
    assert_eq!(snap_before.unjudged_auto_merges, 0);

    let after_merge_unit = UnitMetricsRecord {
        unit_id: "pr-reviewed-after-merge".to_string(),
        tier: RiskTier::Low,
        eligibility: Some(MergeEligibility::Auto),
        auto_merged: true,
        review_evaluated: true,
        review_completed_at_epoch_sec: Some(1_700_000_500),
        merged_at_epoch_sec: Some(1_700_000_200),
        coverage_terminal: Some(CoverageTerminal::Complete),
        ..UnitMetricsRecord::default()
    };
    assert_eq!(
        after_merge_unit.is_unreviewed_merge(),
        expected["after_merge_unreviewed"].as_bool().expect("bool")
    );
    let metrics_after = compute_metrics(&MetricsInput {
        units: vec![after_merge_unit.clone()],
        ..MetricsInput::default()
    });
    assert_eq!(metrics_after.guardrails.unreviewed_merge_count, 1);
    assert_eq!(metrics_after.convergence.reviewed_units, 0);
    assert_eq!(metrics_after.convergence.accepted_approved_units, 0);

    let snap_after = snapshot_from_metrics_input(
        &MetricsInput {
            units: vec![after_merge_unit],
            ..MetricsInput::default()
        },
        &thresholds,
    );
    assert_eq!(snap_after.unjudged_auto_merges, 1);

    let breaker_report = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: snap_after,
        }],
        &thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(breaker_report.state, BreakerState::Open);
    assert!(
        breaker_report
            .causes
            .iter()
            .any(|c| matches!(c, BreakerCause::UnjudgedAutoMerge { count: 1, .. }))
    );

    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g14",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g14",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let tier = classify_tier(&manifest, &policy);
    let gate_report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(gate_report.decision), expected["decision"]);

    let mut elig_input = EligibilityInput {
        manifest_sha256: manifest.canonical_sha256(),
        manifest_policy_sha256: manifest.policy_sha256.clone(),
        manifest_head_sha: manifest.head_sha.clone(),
        current_head_sha: sub.head_sha,
        tier_outcome: tier,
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
        trusted_requesters: vec!["human:alice".to_string()],
    };
    apply_breaker_to_eligibility_input(&mut elig_input, &breaker_report);
    let elig = evaluate_eligibility(&elig_input, &EligibilityGuards::default());
    assert_eq!(
        eligibility_str(elig.eligibility),
        expected["eligibility_after_merge"]
    );
    assert!(
        elig.reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::BreakerOpen { .. }))
    );
}

#[test]
fn golden_g15_c57d30661_round_53_finding_age_classification_and_c4() {
    let (diff_r2, sub_r2, expected) = load_golden_fixture("g15");
    let mut r1_hunks = BTreeMap::new();
    r1_hunks.insert(
        "src/core.rs".to_string(),
        vec![HunkRange {
            new_start: 10,
            new_count: 1,
            removed_lines: Vec::new(),
            new_lines: vec![NumberedLine {
                line_no: 10,
                text: "let from_r1 = 1;".to_string(),
                is_added: true,
            }],
        }],
    );

    let round_state = fold_rounds(&[
        GateEvent::ManifestBuilt {
            head_sha: "c57d-r1".to_string(),
            round: 1,
            reviewable_paths: vec!["src/core.rs".to_string()],
            hunks_by_path: r1_hunks,
            auto_rereview: false,
        },
        GateEvent::SubmissionJudged {
            head_sha: "c57d-r1".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
        GateEvent::HeadUpdated {
            new_head_sha: sub_r2.head_sha.clone(),
            touched_paths: vec!["src/core.rs".to_string()],
        },
        GateEvent::ManifestBuilt {
            head_sha: sub_r2.head_sha.clone(),
            round: 2,
            reviewable_paths: vec!["src/core.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
    ])
    .expect("fold g15");

    let policy = GatePolicy::default();
    let manifest_r2 = build_manifest(&ManifestBuildInput {
        base_sha: "base-g15",
        head_sha: &sub_r2.head_sha,
        range_base_sha: "c57d-r1",
        round: 2,
        diff_text: &diff_r2,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let rep_r2 = judge(&manifest_r2, &sub_r2, &round_state, &GateGuards::default());
    assert_eq!(decision_str(rep_r2.decision), expected["decision"]);
    let actual_ages: Vec<&str> = rep_r2.findings.iter().map(|f| age_str(f.age)).collect();
    let expected_ages: Vec<&str> = expected["ages"]
        .as_array()
        .expect("ages array")
        .iter()
        .map(|v| v.as_str().expect("str"))
        .collect();
    assert_eq!(actual_ages, expected_ages);

    let metrics_report = compute_metrics(&MetricsInput {
        units: vec![UnitMetricsRecord {
            unit_id: "c57d30661".to_string(),
            review_evaluated: true,
            coverage_terminal: Some(CoverageTerminal::Complete),
            revise_rounds: 2,
            total_review_rounds: 2,
            findings: rep_r2.findings,
            ..UnitMetricsRecord::default()
        }],
        ..MetricsInput::default()
    });
    assert_eq!(
        metrics_report
            .convergence
            .c4_finding_age_distribution
            .later_round_non_new_ratio
            .numerator,
        expected["c4_numerator"].as_u64().expect("u64")
    );
    assert_eq!(
        metrics_report
            .convergence
            .c4_finding_age_distribution
            .later_round_non_new_ratio
            .denominator,
        expected["c4_denominator"].as_u64().expect("u64")
    );
}

#[test]
fn golden_g16_migration_touched_forces_human_required_tier() {
    let (diff, sub, expected) = load_golden_fixture("g16");
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base-g16",
        head_sha: &sub.head_sha,
        range_base_sha: "base-g16",
        round: 1,
        diff_text: &diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier_str(tier.tier), expected["tier"]);
    assert!(tier.reasons.iter().any(|r| matches!(
        r,
        TierReason::HumanRequiredPath { path, .. }
            if path == "app/apps/server/drizzle/20261205_add_idx/migration.sql"
    )));

    let gate_report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(decision_str(gate_report.decision), expected["decision"]);

    let elig = evaluate_eligibility(
        &EligibilityInput {
            manifest_sha256: manifest.canonical_sha256(),
            manifest_policy_sha256: manifest.policy_sha256.clone(),
            manifest_head_sha: manifest.head_sha.clone(),
            current_head_sha: sub.head_sha,
            tier_outcome: tier,
            requested_by: Principal::Human {
                principal_id: "alice".to_string(),
            },
            human_slot_evidence: None,
            gate_report,
            breaker_open: false,
            breaker_causes: Vec::new(),
            breaker_inputs_sha256: None,
            breaker_trip_id: None,
            allow_standard_human_requested: true,
            trusted_requesters: vec!["human:alice".to_string()],
        },
        &EligibilityGuards::default(),
    );
    assert_eq!(eligibility_str(elig.eligibility), expected["eligibility"]);
    assert!(
        elig.reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::TierHumanRequired { .. }))
    );
}
