use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_diff_text::diff::FileStatus;
use af_review_gate::eligibility::{
    EligibilityGuards, EligibilityInput, EligibilityReason, EligibilityReport, HumanSlotEvidence,
    MergeEligibility, Principal, check_eligibility_invariants, evaluate_eligibility,
    parse_principal,
};
use af_review_gate::git_io::resolve_commit_sha;
use af_review_gate::judge::{CoverageTerminal, GateDecision, GateGuards, GateReport, judge};
use af_review_gate::manifest::{
    DiffIntegrity, ItemDisposition, ManifestBuildInput, ManifestItem, ReviewManifest,
    build_manifest,
};
use af_review_gate::policy::{GatePolicy, default_trusted_requesters, parse_policy_json};
use af_review_gate::rounds::RoundState;
use af_review_gate::submission::{
    ClaimState, CoverageClaim, FindingAge, FindingCloser, FindingKind, FindingOutcome,
    FindingRecord, FindingState, Lens, ReviewSubmission, ReviewerRef, Severity, Verdict,
    parse_submission_json,
};
use af_review_gate::tier::{
    EscalationRequest, RiskTier, TierGuards, TierOutcome, TierPolicy, TierReason, apply_raise,
    classify_tier,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRepo {
    path: PathBuf,
}

impl TempRepo {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("af-rg-step5-{label}-{pid}-{seq}"));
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

fn single_file_diff(path: &str, added_line: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,3 @@\n first\n+{added_line}\n last\n"
    )
}

fn rename_diff(old_path: &str, new_path: &str) -> String {
    format!(
        "diff --git a/{old_path} b/{new_path}\nsimilarity index 90%\nrename from {old_path}\nrename to {new_path}\n--- a/{old_path}\n+++ b/{new_path}\n@@ -1,2 +1,3 @@\n first\n+moved\n last\n"
    )
}

fn binary_diff(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\nindex 0000000..1111111\nBinary files /dev/null and b/{path} differ\n"
    )
}

fn build_manifest_for(diff_text: &str, head_sha: &str, policy: &GatePolicy) -> ReviewManifest {
    build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha,
        range_base_sha: "base000",
        round: 1,
        diff_text,
        expected_paths: None,
        diff_truncated: false,
        policy,
        policy_sha256: None,
    })
}

fn approve_submission_for(manifest: &ReviewManifest) -> ReviewSubmission {
    let coverage = manifest
        .reviewable_paths()
        .into_iter()
        .map(|p| CoverageClaim {
            path: p.to_string(),
            state: ClaimState::Reviewed,
        })
        .collect();
    ReviewSubmission {
        reviewer: ReviewerRef {
            provider: "local-reviewer".to_string(),
            model: "test-model".to_string(),
            session: "sess-step5".to_string(),
        },
        head_sha: manifest.head_sha.clone(),
        round: manifest.round,
        verdict: Verdict::Approve,
        coverage,
        findings: Vec::new(),
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-step5".to_string(),
    }
}

fn clean_accept_report(manifest: &ReviewManifest) -> GateReport {
    let sub = approve_submission_for(manifest);
    let report = judge(
        manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(report.decision, GateDecision::Accept);
    assert_eq!(report.effective_verdict, Verdict::Approve);
    assert_eq!(report.coverage.terminal, CoverageTerminal::Complete);
    report
}

fn explicit_alice_trusted() -> Vec<String> {
    vec!["human:alice".to_string()]
}

fn base_eligibility_input(
    manifest: &ReviewManifest,
    tier_outcome: TierOutcome,
    gate_report: GateReport,
    requested_by: Principal,
) -> EligibilityInput {
    EligibilityInput {
        manifest_sha256: manifest.canonical_sha256(),
        manifest_policy_sha256: manifest.policy_sha256.clone(),
        manifest_head_sha: manifest.head_sha.clone(),
        current_head_sha: manifest.head_sha.clone(),
        tier_outcome,
        requested_by,
        human_slot_evidence: None,
        gate_report,
        breaker_open: false,
        breaker_causes: Vec::new(),
        breaker_inputs_sha256: None,
        breaker_trip_id: None,
        allow_standard_human_requested: false,
        trusted_requesters: explicit_alice_trusted(),
    }
}

#[test]
fn t15_human_required_drizzle_migration_disable_to_fail() {
    let policy = GatePolicy::default();
    let diff = single_file_diff(
        "app/apps/server/drizzle/20261205_idx/migration.sql",
        "CREATE INDEX idx_items ON items(id);",
    );
    let manifest = build_manifest_for(&diff, "head15", &policy);
    let report = clean_accept_report(&manifest);
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier.tier, RiskTier::HumanRequired);
    assert_eq!(tier.policy_sha256, policy.canonical_sha256());
    assert!(tier.reasons.iter().any(|r| {
        matches!(
            r,
            TierReason::HumanRequiredPath { path, glob }
                if path == "app/apps/server/drizzle/20261205_idx/migration.sql"
                    && glob == "app/apps/server/drizzle/**"
        )
    }));

    let desk_db_diff = single_file_diff(
        "server-rs/crates/af-desk-db/migrations/20261205_idx/migration.sql",
        "CREATE INDEX idx_items ON items(id);",
    );
    let desk_db_manifest = build_manifest_for(&desk_db_diff, "head15b", &policy);
    assert_eq!(
        classify_tier(&desk_db_manifest, &policy).tier,
        RiskTier::HumanRequired
    );

    let input = base_eligibility_input(
        &manifest,
        tier,
        report,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );

    let enabled = evaluate_eligibility(&input, &EligibilityGuards::default());
    assert_eq!(enabled.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(enabled.tier, RiskTier::HumanRequired);
    assert_eq!(enabled.head_sha, "head15");
    assert!(enabled.reasons.iter().any(|r| {
        matches!(r, EligibilityReason::TierHumanRequired { reasons } if !reasons.is_empty())
    }));
    assert!(check_eligibility_invariants(&input, &enabled).is_empty());

    let disabled = evaluate_eligibility(
        &input,
        &EligibilityGuards {
            check_tier_human_required: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(disabled.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&input, &disabled)
            .iter()
            .any(|v| v.starts_with("I6:"))
    );
}

#[test]
fn t16_standard_no_human_requester_disable_to_fail() {
    let policy = GatePolicy::default();
    let diff = single_file_diff("src/a.rs", "let x = 1;");
    let manifest = build_manifest_for(&diff, "head16", &policy);
    let report = clean_accept_report(&manifest);
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier.tier, RiskTier::Standard);

    let mut input = base_eligibility_input(
        &manifest,
        tier,
        report,
        Principal::Agent {
            agent_id: "harness".to_string(),
        },
    );
    input.allow_standard_human_requested = true;

    let enabled = evaluate_eligibility(&input, &EligibilityGuards::default());
    assert_eq!(enabled.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(
        enabled.reasons,
        vec![EligibilityReason::NoHumanRequester {
            requested_by: Principal::Agent {
                agent_id: "harness".to_string(),
            },
        }]
    );
    assert!(check_eligibility_invariants(&input, &enabled).is_empty());

    let disabled = evaluate_eligibility(
        &input,
        &EligibilityGuards {
            check_human_requester: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(disabled.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&input, &disabled)
            .iter()
            .any(|v| v.starts_with("I6:"))
    );
}

#[test]
fn t17_low_untrusted_and_empty_default_trusted_requesters_disable_to_fail() {
    let policy = GatePolicy::default();
    assert!(
        policy.trusted_requesters.is_empty(),
        "M1: default trusted_requesters must be empty (fail closed)"
    );
    assert!(default_trusted_requesters().is_empty());

    let diff = single_file_diff("docs/guide.md", "Updated documentation.");
    let manifest = build_manifest_for(&diff, "head17", &policy);
    let report = clean_accept_report(&manifest);
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier.tier, RiskTier::Low);

    let cases: [(Principal, Vec<String>); 9] = [
        (
            Principal::Human {
                principal_id: "mallory".to_string(),
            },
            default_trusted_requesters(),
        ),
        (
            Principal::Human {
                principal_id: "mallory".to_string(),
            },
            vec!["human".to_string()],
        ),
        (
            Principal::Human {
                principal_id: "human".to_string(),
            },
            vec!["human".to_string()],
        ),
        (
            Principal::Agent {
                agent_id: "scout".to_string(),
            },
            explicit_alice_trusted(),
        ),
        (
            Principal::Role {
                role: "orchestrator".to_string(),
            },
            explicit_alice_trusted(),
        ),
        (
            Principal::External {
                source: "github:contributor".to_string(),
            },
            explicit_alice_trusted(),
        ),
        (
            Principal::Human {
                principal_id: "   ".to_string(),
            },
            explicit_alice_trusted(),
        ),
        (
            Principal::Human {
                principal_id: "harness".to_string(),
            },
            explicit_alice_trusted(),
        ),
        (
            Principal::Human {
                principal_id: "guest".to_string(),
            },
            explicit_alice_trusted(),
        ),
    ];

    for (requester, trusted) in cases {
        let mut input =
            base_eligibility_input(&manifest, tier.clone(), report.clone(), requester.clone());
        input.trusted_requesters = trusted;

        let enabled = evaluate_eligibility(&input, &EligibilityGuards::default());
        assert_eq!(enabled.eligibility, MergeEligibility::HumanOnly);
        assert_eq!(
            enabled.reasons,
            vec![EligibilityReason::UntrustedRequester {
                requested_by: requester,
            }]
        );
        assert!(check_eligibility_invariants(&input, &enabled).is_empty());

        let disabled = evaluate_eligibility(
            &input,
            &EligibilityGuards {
                check_trusted_requester: false,
                ..EligibilityGuards::default()
            },
        );
        assert_eq!(disabled.eligibility, MergeEligibility::Auto);
        assert!(
            check_eligibility_invariants(&input, &disabled)
                .iter()
                .any(|v| v.starts_with("I6:"))
        );
    }
}

#[test]
fn t18_reviewer_agent_github_and_stale_slot_cannot_fill_human_slot_disable_to_fail() {
    let policy = GatePolicy::default();
    let docs_diff = single_file_diff("docs/guide.md", "Docs line.");
    let docs_manifest = build_manifest_for(&docs_diff, "head18", &policy);
    let docs_report = clean_accept_report(&docs_manifest);
    let docs_tier = classify_tier(&docs_manifest, &policy);
    assert_eq!(docs_tier.tier, RiskTier::Low);

    let std_diff = single_file_diff("src/a.rs", "let x = 2;");
    let std_manifest = build_manifest_for(&std_diff, "head18", &policy);
    let std_report = clean_accept_report(&std_manifest);
    let std_tier = classify_tier(&std_manifest, &policy);
    assert_eq!(std_tier.tier, RiskTier::Standard);

    let invalid_evidences = [
        HumanSlotEvidence {
            principal: Principal::Agent {
                agent_id: "reviewer:dual-approve".to_string(),
            },
            record_ref: "rev-1".to_string(),
            head_sha: "head18".to_string(),
        },
        HumanSlotEvidence {
            principal: Principal::External {
                source: "github:approved".to_string(),
            },
            record_ref: "gh-pr-42".to_string(),
            head_sha: "head18".to_string(),
        },
        HumanSlotEvidence {
            principal: Principal::Role {
                role: "pm".to_string(),
            },
            record_ref: "role-1".to_string(),
            head_sha: "head18".to_string(),
        },
        HumanSlotEvidence {
            principal: Principal::Human {
                principal_id: "   ".to_string(),
            },
            record_ref: "dec-blank-id".to_string(),
            head_sha: "head18".to_string(),
        },
        HumanSlotEvidence {
            principal: Principal::Human {
                principal_id: "ci".to_string(),
            },
            record_ref: "dec-reserved".to_string(),
            head_sha: "head18".to_string(),
        },
        HumanSlotEvidence {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "   ".to_string(),
            head_sha: "head18".to_string(),
        },
        HumanSlotEvidence {
            principal: Principal::Human {
                principal_id: "alice".to_string(),
            },
            record_ref: "dec-old-head".to_string(),
            head_sha: "oldHead17".to_string(),
        },
    ];

    for bad_ev in &invalid_evidences {
        let mut isolated_r19 = base_eligibility_input(
            &docs_manifest,
            docs_tier.clone(),
            docs_report.clone(),
            Principal::Human {
                principal_id: "alice".to_string(),
            },
        );
        isolated_r19.human_slot_evidence = Some(bad_ev.clone());

        let enabled = evaluate_eligibility(&isolated_r19, &EligibilityGuards::default());
        assert_eq!(enabled.eligibility, MergeEligibility::HumanOnly);
        assert_eq!(
            enabled.reasons,
            vec![EligibilityReason::HumanSlotUnfilled {
                attempted: Some(bad_ev.clone()),
            }]
        );
        assert!(check_eligibility_invariants(&isolated_r19, &enabled).is_empty());

        let disabled = evaluate_eligibility(
            &isolated_r19,
            &EligibilityGuards {
                check_human_slot_proof: false,
                ..EligibilityGuards::default()
            },
        );
        assert_eq!(disabled.eligibility, MergeEligibility::Auto);
        assert!(
            check_eligibility_invariants(&isolated_r19, &disabled)
                .iter()
                .any(|v| v.starts_with("I6:"))
        );

        let mut std_harness = base_eligibility_input(
            &std_manifest,
            std_tier.clone(),
            std_report.clone(),
            Principal::Agent {
                agent_id: "harness".to_string(),
            },
        );
        std_harness.allow_standard_human_requested = true;
        std_harness.human_slot_evidence = Some(bad_ev.clone());

        let both_enabled = evaluate_eligibility(&std_harness, &EligibilityGuards::default());
        assert_eq!(both_enabled.eligibility, MergeEligibility::HumanOnly);
        assert!(
            both_enabled
                .reasons
                .iter()
                .any(|r| matches!(r, EligibilityReason::NoHumanRequester { .. }))
        );
        assert!(
            both_enabled
                .reasons
                .iter()
                .any(|r| matches!(r, EligibilityReason::HumanSlotUnfilled { .. }))
        );

        let only_slot_guard_off = evaluate_eligibility(
            &std_harness,
            &EligibilityGuards {
                check_human_slot_proof: false,
                ..EligibilityGuards::default()
            },
        );
        assert_eq!(
            only_slot_guard_off.eligibility,
            MergeEligibility::HumanOnly,
            "m3: disabling check_human_slot_proof must not bypass check_human_requester"
        );
        assert_eq!(
            only_slot_guard_off.reasons,
            vec![EligibilityReason::NoHumanRequester {
                requested_by: Principal::Agent {
                    agent_id: "harness".to_string(),
                },
            }]
        );
    }

    let mut non_human_req_with_valid_human_slot = base_eligibility_input(
        &std_manifest,
        std_tier.clone(),
        std_report.clone(),
        Principal::Agent {
            agent_id: "harness".to_string(),
        },
    );
    non_human_req_with_valid_human_slot.allow_standard_human_requested = true;
    non_human_req_with_valid_human_slot.human_slot_evidence = Some(HumanSlotEvidence {
        principal: Principal::Human {
            principal_id: "alice".to_string(),
        },
        record_ref: "af-ledger-dec-1".to_string(),
        head_sha: "head18".to_string(),
    });
    let i6_aligned = evaluate_eligibility(
        &non_human_req_with_valid_human_slot,
        &EligibilityGuards::default(),
    );
    assert_eq!(i6_aligned.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(
        i6_aligned.reasons,
        vec![EligibilityReason::NoHumanRequester {
            requested_by: Principal::Agent {
                agent_id: "harness".to_string(),
            },
        }]
    );

    let mut human_req_ok = base_eligibility_input(
        &std_manifest,
        std_tier,
        std_report,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    human_req_ok.allow_standard_human_requested = true;
    let ok_res = evaluate_eligibility(&human_req_ok, &EligibilityGuards::default());
    assert_eq!(ok_res.eligibility, MergeEligibility::Auto);
    assert!(check_eligibility_invariants(&human_req_ok, &ok_res).is_empty());
}

#[test]
fn t19_stale_head_eligibility_disable_to_fail() {
    let policy = GatePolicy::default();
    let diff = single_file_diff("docs/notes.md", "Docs line.");
    let manifest_a = build_manifest_for(&diff, "headA", &policy);
    let report_a = clean_accept_report(&manifest_a);
    let tier_a = classify_tier(&manifest_a, &policy);
    assert_eq!(tier_a.tier, RiskTier::Low);

    let fresh_input = base_eligibility_input(
        &manifest_a,
        tier_a.clone(),
        report_a.clone(),
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    let fresh_res = evaluate_eligibility(&fresh_input, &EligibilityGuards::default());
    assert_eq!(fresh_res.eligibility, MergeEligibility::Auto);

    let mut stale_input = fresh_input.clone();
    stale_input.current_head_sha = "headB".to_string();

    let enabled = evaluate_eligibility(&stale_input, &EligibilityGuards::default());
    assert_eq!(enabled.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(enabled.head_sha, "headB");
    assert_eq!(
        enabled.reasons,
        vec![EligibilityReason::StaleEligibility {
            manifest_head_sha: "headA".to_string(),
            tier_head_sha: "headA".to_string(),
            current_head_sha: "headB".to_string(),
        }]
    );
    assert!(check_eligibility_invariants(&stale_input, &enabled).is_empty());

    let disabled = evaluate_eligibility(
        &stale_input,
        &EligibilityGuards {
            check_head_freshness: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(disabled.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&stale_input, &disabled)
            .iter()
            .any(|v| v.starts_with("I8:"))
    );

    let mut stale_tier_only = fresh_input.clone();
    stale_tier_only.manifest_head_sha = "headB".to_string();
    stale_tier_only.current_head_sha = "headB".to_string();
    let stale_tier_res = evaluate_eligibility(&stale_tier_only, &EligibilityGuards::default());
    assert_eq!(stale_tier_res.eligibility, MergeEligibility::HumanOnly);
    assert!(stale_tier_res.reasons.iter().any(|r| {
        matches!(
            r,
            EligibilityReason::StaleEligibility {
                manifest_head_sha,
                tier_head_sha,
                current_head_sha,
            } if manifest_head_sha == "headB" && tier_head_sha == "headA" && current_head_sha == "headB"
        )
    }));

    let mut stale_manifest_only = fresh_input.clone();
    stale_manifest_only.tier_outcome.head_sha = "headB".to_string();
    stale_manifest_only.current_head_sha = "headB".to_string();
    let stale_manifest_res =
        evaluate_eligibility(&stale_manifest_only, &EligibilityGuards::default());
    assert_eq!(stale_manifest_res.eligibility, MergeEligibility::HumanOnly);
    assert!(stale_manifest_res.reasons.iter().any(|r| {
        matches!(
            r,
            EligibilityReason::StaleEligibility {
                manifest_head_sha,
                tier_head_sha,
                current_head_sha,
            } if manifest_head_sha == "headA" && tier_head_sha == "headB" && current_head_sha == "headB"
        )
    }));

    let mut blank_head = fresh_input;
    blank_head.manifest_head_sha = "".to_string();
    blank_head.tier_outcome.head_sha = "".to_string();
    blank_head.current_head_sha = "".to_string();
    let blank_res = evaluate_eligibility(&blank_head, &EligibilityGuards::default());
    assert_eq!(blank_res.eligibility, MergeEligibility::HumanOnly);
    assert!(
        blank_res
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::StaleEligibility { .. }))
    );
}

#[test]
fn t20_breaker_open_blocks_auto_disable_to_fail() {
    let policy = GatePolicy::default();
    let diff = single_file_diff("docs/readme.md", "Docs change.");
    let manifest = build_manifest_for(&diff, "head20", &policy);
    let report = clean_accept_report(&manifest);
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier.tier, RiskTier::Low);

    let mut input = base_eligibility_input(
        &manifest,
        tier,
        report,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    input.breaker_open = true;
    input.breaker_causes = vec!["B-1: auto-merged commit reverted".to_string()];

    let enabled = evaluate_eligibility(&input, &EligibilityGuards::default());
    assert_eq!(enabled.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(
        enabled.reasons,
        vec![EligibilityReason::BreakerOpen {
            causes: vec!["B-1: auto-merged commit reverted".to_string()],
        }]
    );
    assert!(check_eligibility_invariants(&input, &enabled).is_empty());

    let disabled = evaluate_eligibility(
        &input,
        &EligibilityGuards {
            check_breaker: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(disabled.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&input, &disabled)
            .iter()
            .any(|v| v.starts_with("I7:"))
    );
}

#[test]
fn t21_partial_coverage_and_tampered_gate_report_disable_to_fail() {
    let policy = GatePolicy::default();
    let diff = single_file_diff("docs/guide.md", "More docs.");
    let manifest = build_manifest_for(&diff, "head21", &policy);
    let tier = classify_tier(&manifest, &policy);
    assert_eq!(tier.tier, RiskTier::Low);

    let mut skipped_sub = approve_submission_for(&manifest);
    skipped_sub.coverage = vec![CoverageClaim {
        path: "docs/guide.md".to_string(),
        state: ClaimState::Skipped {
            reason: "file too large".to_string(),
        },
    }];
    let partial_report = judge(
        &manifest,
        &skipped_sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(partial_report.decision, GateDecision::NeedsHuman);
    assert_eq!(partial_report.coverage.terminal, CoverageTerminal::Partial);

    let input = base_eligibility_input(
        &manifest,
        tier.clone(),
        partial_report,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );

    let enabled = evaluate_eligibility(&input, &EligibilityGuards::default());
    assert_eq!(enabled.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(
        enabled.reasons,
        vec![EligibilityReason::GateIncomplete {
            decision: GateDecision::NeedsHuman,
            verdict: Verdict::Approve,
            coverage_terminal: CoverageTerminal::Partial,
        }]
    );
    assert!(check_eligibility_invariants(&input, &enabled).is_empty());

    let disabled = evaluate_eligibility(
        &input,
        &EligibilityGuards {
            check_gate_complete: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(disabled.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&input, &disabled)
            .iter()
            .any(|v| v.starts_with("I5:"))
    );

    let mut accept_but_unmentioned = clean_accept_report(&manifest);
    accept_but_unmentioned.coverage.unmentioned = 1;
    let unmentioned_input = base_eligibility_input(
        &manifest,
        tier.clone(),
        accept_but_unmentioned,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    assert_eq!(
        evaluate_eligibility(&unmentioned_input, &EligibilityGuards::default()).eligibility,
        MergeEligibility::HumanOnly
    );

    let mut accept_but_skipped = clean_accept_report(&manifest);
    accept_but_skipped.coverage.skipped = 1;
    let skipped_count_input = base_eligibility_input(
        &manifest,
        tier.clone(),
        accept_but_skipped,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    assert_eq!(
        evaluate_eligibility(&skipped_count_input, &EligibilityGuards::default()).eligibility,
        MergeEligibility::HumanOnly
    );

    let mut tampered_i9_finding = clean_accept_report(&manifest);
    tampered_i9_finding.findings.push(FindingRecord {
        finding_id: "f-author-closed-blocking".to_string(),
        path: Some("docs/guide.md".to_string()),
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        first_round: 1,
        age: FindingAge::NewSinceLastReview,
        corroborated_by: 0,
        state: FindingState::Closed,
        outcome: Some(FindingOutcome::NotWorthFixing),
        closed_by: Some(FindingCloser::Author),
        reason_sha256: None,
        repeats: 0,
    });
    let tampered_i9_input = base_eligibility_input(
        &manifest,
        tier.clone(),
        tampered_i9_finding,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    assert_eq!(
        evaluate_eligibility(&tampered_i9_input, &EligibilityGuards::default()).eligibility,
        MergeEligibility::HumanOnly
    );

    let mut blank_sub_sha = clean_accept_report(&manifest);
    blank_sub_sha.submission_sha256 = "   ".to_string();
    let blank_sub_input = base_eligibility_input(
        &manifest,
        tier,
        blank_sub_sha,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    assert_eq!(
        evaluate_eligibility(&blank_sub_input, &EligibilityGuards::default()).eligibility,
        MergeEligibility::HumanOnly
    );
}

#[test]
fn t27_unified_b7_apply_raise_can_only_raise_never_lower_disable_to_fail() {
    let policy = GatePolicy::default();
    let hr_diff = single_file_diff(
        "app/apps/server/drizzle/0001_init.sql",
        "CREATE TABLE t (id INT);",
    );
    let hr_manifest = build_manifest_for(&hr_diff, "head27", &policy);
    let hr_base = classify_tier(&hr_manifest, &policy);
    assert_eq!(hr_base.tier, RiskTier::HumanRequired);

    let tampered_downgrade = EscalationRequest {
        target_tier: RiskTier::Low,
        reason: "tampered downgrade request".to_string(),
    };

    let enabled = apply_raise(
        hr_base.clone(),
        Some(&tampered_downgrade),
        &TierGuards::default(),
    );
    assert_eq!(enabled.tier, RiskTier::HumanRequired);
    assert_eq!(enabled.reasons, hr_base.reasons);

    let disabled = apply_raise(
        hr_base.clone(),
        Some(&tampered_downgrade),
        &TierGuards {
            check_monotonic_escalation: false,
        },
    );
    assert_eq!(disabled.tier, RiskTier::Low);

    let std_diff = single_file_diff("src/service.rs", "pub fn run() {}");
    let std_manifest = build_manifest_for(&std_diff, "head27b", &policy);
    let std_base = classify_tier(&std_manifest, &policy);
    assert_eq!(std_base.tier, RiskTier::Standard);

    let std_downgrade_blocked = apply_raise(
        std_base.clone(),
        Some(&tampered_downgrade),
        &TierGuards::default(),
    );
    assert_eq!(std_downgrade_blocked.tier, RiskTier::Standard);

    let std_downgrade_disabled = apply_raise(
        std_base.clone(),
        Some(&tampered_downgrade),
        &TierGuards {
            check_monotonic_escalation: false,
        },
    );
    assert_eq!(std_downgrade_disabled.tier, RiskTier::Low);

    let low_diff = single_file_diff("docs/overview.md", "Plain docs.");
    let low_manifest = build_manifest_for(&low_diff, "head27c", &policy);
    let low_base = classify_tier(&low_manifest, &policy);
    assert_eq!(low_base.tier, RiskTier::Low);

    let default_esc = EscalationRequest::default();
    assert_eq!(default_esc.target_tier, RiskTier::HumanRequired);

    let low_raised = apply_raise(low_base.clone(), Some(&default_esc), &TierGuards::default());
    assert_eq!(low_raised.tier, RiskTier::HumanRequired);
    assert!(low_raised.reasons.iter().any(|r| {
        matches!(
            r,
            TierReason::ReviewerEscalated {
                from: RiskTier::Low,
                to: RiskTier::HumanRequired,
                ..
            }
        )
    }));

    let std_raised = apply_raise(std_base.clone(), Some(&default_esc), &TierGuards::default());
    assert_eq!(std_raised.tier, RiskTier::HumanRequired);
    assert!(std_raised.reasons.iter().any(|r| {
        matches!(
            r,
            TierReason::ReviewerEscalated {
                from: RiskTier::Standard,
                to: RiskTier::HumanRequired,
                ..
            }
        )
    }));

    let hr_stay = apply_raise(hr_base.clone(), Some(&default_esc), &TierGuards::default());
    assert_eq!(hr_stay.tier, RiskTier::HumanRequired);
    assert_eq!(hr_stay.reasons.len(), hr_base.reasons.len());

    assert_eq!(
        apply_raise(low_base.clone(), None, &TierGuards::default()),
        low_base
    );

    let parsed_sub = parse_submission_json(
        r#"{
            "reviewer": {"provider": "local", "model": "m", "session": "s"},
            "head_sha": "head27c",
            "round": 1,
            "verdict": "approve",
            "coverage": [{"path": "docs/overview.md", "state": {"status": "reviewed"}}],
            "escalate": {"reason": "subtle security note in docs"}
        }"#,
    )
    .expect("parse submission with escalate");
    let sub_esc = parsed_sub.escalate.as_ref().expect("escalate parsed");
    assert_eq!(sub_esc.target_tier, RiskTier::HumanRequired);
    assert_eq!(
        apply_raise(low_base, Some(sub_esc), &TierGuards::default()).tier,
        RiskTier::HumanRequired
    );

    let typo_esc = parse_submission_json(
        r#"{
            "reviewer": {"provider": "local", "model": "m", "session": "s"},
            "head_sha": "head27c",
            "round": 1,
            "verdict": "approve",
            "coverage": [],
            "escalate": {"target": "human_required"}
        }"#,
    );
    assert!(
        typo_esc.is_err(),
        "m2: EscalationRequest must deny unknown fields"
    );
}

#[test]
fn manifest_and_policy_sha_binding_non_tautological_disable_to_fail() {
    let strict_policy = parse_policy_json(
        r#"{
            "schema": 1,
            "tier": {
                "human_required_globs": ["sensitive/**"],
                "docs_only_globs": ["**/*.md"]
            },
            "trusted_requesters": ["human:alice"]
        }"#,
    )
    .expect("parse strict policy");
    let lax_policy = GatePolicy::default();

    let diff = single_file_diff("docs/guide.md", "Docs line.");
    let manifest = build_manifest_for(&diff, "head-bind", &strict_policy);
    let report = clean_accept_report(&manifest);
    let tier_strict = classify_tier(&manifest, &strict_policy);
    assert_eq!(tier_strict.policy_sha256, manifest.policy_sha256);

    let tier_mismatched_policy = classify_tier(&manifest, &lax_policy);
    assert_ne!(
        tier_mismatched_policy.policy_sha256, manifest.policy_sha256,
        "m1: classify_tier must record the policy actually evaluated, not blindly copy manifest.policy_sha256"
    );

    let mismatched_policy_input = base_eligibility_input(
        &manifest,
        tier_mismatched_policy,
        report.clone(),
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    let enabled_p = evaluate_eligibility(&mismatched_policy_input, &EligibilityGuards::default());
    assert_eq!(enabled_p.eligibility, MergeEligibility::HumanOnly);
    assert!(
        enabled_p
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::ManifestBindingMismatch { .. }))
    );
    let disabled_p = evaluate_eligibility(
        &mismatched_policy_input,
        &EligibilityGuards {
            check_manifest_binding: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(disabled_p.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&mismatched_policy_input, &disabled_p)
            .iter()
            .any(|v| v.starts_with("I8:"))
    );

    let mut wrong_manifest_sha = base_eligibility_input(
        &manifest,
        tier_strict,
        report,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    wrong_manifest_sha.manifest_sha256 = "different-manifest-sha".to_string();

    let enabled_m = evaluate_eligibility(&wrong_manifest_sha, &EligibilityGuards::default());
    assert_eq!(enabled_m.eligibility, MergeEligibility::HumanOnly);
    assert!(
        enabled_m
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::ManifestBindingMismatch { .. }))
    );
    let disabled_m = evaluate_eligibility(
        &wrong_manifest_sha,
        &EligibilityGuards {
            check_manifest_binding: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(disabled_m.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&wrong_manifest_sha, &disabled_m)
            .iter()
            .any(|v| v.starts_with("I8:"))
    );
}

#[test]
fn q8_low_only_default_blocks_standard_and_allows_low_docs() {
    let policy = GatePolicy::default();

    let std_diff = single_file_diff("src/core.rs", "pub fn ok() -> bool { true }");
    let std_manifest = build_manifest_for(&std_diff, "head-q8-std", &policy);
    let std_report = clean_accept_report(&std_manifest);
    let std_tier = classify_tier(&std_manifest, &policy);
    assert_eq!(std_tier.tier, RiskTier::Standard);

    let std_input = base_eligibility_input(
        &std_manifest,
        std_tier,
        std_report,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    assert!(!std_input.allow_standard_human_requested);

    let std_enabled = evaluate_eligibility(&std_input, &EligibilityGuards::default());
    assert_eq!(std_enabled.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(
        std_enabled.reasons,
        vec![EligibilityReason::StandardAutoMergeDisabled]
    );
    assert!(check_eligibility_invariants(&std_input, &std_enabled).is_empty());

    let std_disabled = evaluate_eligibility(
        &std_input,
        &EligibilityGuards {
            check_standard_auto_merge_policy: false,
            ..EligibilityGuards::default()
        },
    );
    assert_eq!(std_disabled.eligibility, MergeEligibility::Auto);
    assert!(
        check_eligibility_invariants(&std_input, &std_disabled)
            .iter()
            .any(|v| v.starts_with("I6:"))
    );

    let low_diff = single_file_diff("docs/handbook.md", "Docs only update.");
    let low_manifest = build_manifest_for(&low_diff, "head-q8-low", &policy);
    let low_report = clean_accept_report(&low_manifest);
    let low_tier = classify_tier(&low_manifest, &policy);
    assert_eq!(low_tier.tier, RiskTier::Low);

    let low_input = base_eligibility_input(
        &low_manifest,
        low_tier,
        low_report,
        Principal::Human {
            principal_id: "alice".to_string(),
        },
    );
    let low_res = evaluate_eligibility(&low_input, &EligibilityGuards::default());
    assert_eq!(low_res.eligibility, MergeEligibility::Auto);
    assert!(low_res.reasons.is_empty());
    assert!(check_eligibility_invariants(&low_input, &low_res).is_empty());
}

#[test]
fn round2_incremental_manifest_and_empty_paths_fail_closed_to_human_required() {
    let policy = GatePolicy::default();
    let docs_diff = single_file_diff("docs/readme.md", "Round 2 docs tweak.");

    let incremental_manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head-r2",
        range_base_sha: "head-r1",
        round: 2,
        diff_text: &docs_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let inc_tier = classify_tier(&incremental_manifest, &policy);
    assert_eq!(inc_tier.tier, RiskTier::HumanRequired);
    assert!(inc_tier.reasons.iter().any(|r| {
        matches!(
            r,
            TierReason::IncrementalManifestNotAllowed {
                base_sha,
                range_base_sha,
            } if base_sha == "base000" && range_base_sha == "head-r1"
        )
    }));

    for bad_path in ["", "./", "/"] {
        let mut tampered = build_manifest_for(&docs_diff, "head-bad-path", &policy);
        tampered.items = vec![ManifestItem {
            path: bad_path.to_string(),
            old_path: None,
            status: FileStatus::Modified,
            disposition: ItemDisposition::Reviewable,
            hunks: Vec::new(),
            added: 1,
            removed: 0,
        }];
        let tier = classify_tier(&tampered, &policy);
        assert_eq!(
            tier.tier,
            RiskTier::HumanRequired,
            "empty normalized path {bad_path:?} must fail closed to HumanRequired"
        );
        assert!(
            tier.reasons
                .iter()
                .any(|r| matches!(r, TierReason::InvalidManifestPath { .. }))
        );
    }

    let mut bad_schema = build_manifest_for(&docs_diff, "head-bad-schema", &policy);
    bad_schema.schema = "af-review-gate/999".to_string();
    assert_eq!(
        classify_tier(&bad_schema, &policy).tier,
        RiskTier::HumanRequired
    );
}

#[test]
fn tier_classification_matrix_paths_renames_secrets_integrity_and_custom_policy() {
    let policy = GatePolicy::default();

    let human_required_paths = [
        "REVIEW.md",
        "review.md",
        "AGENTS.md",
        "CLAUDE.md",
        "tools/lint-diff.sh",
        "tools/check-adr-ci.sh",
        ".agent-flow/review-gate-policy.json",
        ".github/workflows/ci.yml",
        "tools/check-skills-ci.sh",
        "app/apps/server/drizzle/0001_init.sql",
        "db/migrations/002_users.sql",
        "server-rs/crates/af-desk-db/src/migrate.rs",
        "design/SPEC/CONTRACTS.md",
        "design/model/src/bin/review_gate_model.rs",
        "Design/model/x.md",
        "server-rs/crates/af-desk-server/src/auth/jwt.rs",
        "server-rs/crates/af-desk-server/src/auth.rs",
        "auth.rs",
        "src/auth.ts",
        "auth_middleware.rs",
        "src/auth-guard.ts",
        "server-rs/crates/af-desk-server/src/security/guard.rs",
        "server-rs/crates/af-skills-sync/trusted_keys.txt",
        "mobile/ios/AgentFlowApp/AgentFlow.entitlements",
        "deploy/prod.yaml",
        "Deploy/notes.txt",
        "skills/skills.lock.json",
        "LICENSE",
        "THIRD_PARTY_NOTICES.md",
        "server-rs/Cargo.toml",
        "crates/demo/build.rs",
        "Dockerfile",
    ];

    for path in human_required_paths {
        let diff = single_file_diff(path, "changed");
        let manifest = build_manifest_for(&diff, "head-hr", &policy);
        let outcome = classify_tier(&manifest, &policy);
        assert_eq!(
            outcome.tier,
            RiskTier::HumanRequired,
            "expected HumanRequired for {path}"
        );
    }

    for non_auth_path in [
        "author.rs",
        "authority.rs",
        "src/authors/list.rs",
        "server-rs/crates/af-desk-server/src/authorship.rs",
    ] {
        let diff = single_file_diff(non_auth_path, "changed");
        let manifest = build_manifest_for(&diff, "head-std", &policy);
        let outcome = classify_tier(&manifest, &policy);
        assert_eq!(
            outcome.tier,
            RiskTier::Standard,
            "expected Standard (no auth false positive) for {non_auth_path}"
        );
    }
    let authors_doc_diff = single_file_diff("docs/authors.md", "changed");
    let authors_doc_manifest = build_manifest_for(&authors_doc_diff, "head-doc", &policy);
    assert_eq!(
        classify_tier(&authors_doc_manifest, &policy).tier,
        RiskTier::Low
    );

    let secret_diff = single_file_diff("config/.env", "API_KEY=redacted");
    let secret_manifest = build_manifest_for(&secret_diff, "head-sec", &policy);
    let secret_tier = classify_tier(&secret_manifest, &policy);
    assert_eq!(secret_tier.tier, RiskTier::HumanRequired);
    assert!(
        secret_tier
            .reasons
            .iter()
            .any(|r| matches!(r, TierReason::SecretPathTouched { path } if path == "config/.env"))
    );

    let truncated_manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head-trunc",
        range_base_sha: "base000",
        round: 1,
        diff_text: &single_file_diff("docs/guide.md", "line"),
        expected_paths: None,
        diff_truncated: true,
        policy: &policy,
        policy_sha256: None,
    });
    let truncated_tier = classify_tier(&truncated_manifest, &policy);
    assert_eq!(truncated_tier.tier, RiskTier::HumanRequired);
    assert!(truncated_tier.reasons.iter().any(|r| {
        matches!(
            r,
            TierReason::DiffIncomplete {
                integrity: DiffIntegrity::Truncated
            }
        )
    }));

    let mismatch_manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head-mismatch",
        range_base_sha: "base000",
        round: 1,
        diff_text: &single_file_diff("docs/guide.md", "line"),
        expected_paths: Some(&["docs/guide.md".to_string(), "docs/other.md".to_string()]),
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let mismatch_tier = classify_tier(&mismatch_manifest, &policy);
    assert_eq!(mismatch_tier.tier, RiskTier::HumanRequired);
    assert!(mismatch_tier.reasons.iter().any(|r| {
        matches!(
            r,
            TierReason::DiffIncomplete {
                integrity: DiffIntegrity::CountMismatch
            }
        )
    }));

    let rename_hr = rename_diff("app/apps/server/drizzle/0001.sql", "docs/archive.md");
    let rename_hr_manifest = build_manifest_for(&rename_hr, "head-ren-hr", &policy);
    assert_eq!(
        classify_tier(&rename_hr_manifest, &policy).tier,
        RiskTier::HumanRequired
    );

    let rename_code_to_doc = rename_diff("src/lib.rs", "docs/moved.md");
    let rename_code_manifest = build_manifest_for(&rename_code_to_doc, "head-ren-std", &policy);
    assert_eq!(
        classify_tier(&rename_code_manifest, &policy).tier,
        RiskTier::Standard
    );

    let docs_paths = [
        "README.md",
        "docs/architecture.md",
        "docs/notes.txt",
        "docs/manual.rst",
        "DOCS/UPPERCASE.MD",
    ];
    for path in docs_paths {
        let diff = single_file_diff(path, "prose");
        let manifest = build_manifest_for(&diff, "head-doc", &policy);
        let outcome = classify_tier(&manifest, &policy);
        assert_eq!(outcome.tier, RiskTier::Low, "expected Low for {path}");
    }

    let img_diff = binary_diff("docs/images/diagram.png");
    let img_manifest = build_manifest_for(&img_diff, "head-img", &policy);
    assert_eq!(classify_tier(&img_manifest, &policy).tier, RiskTier::Low);

    let non_doc_standard_paths = [
        "src/lib.rs",
        "docs/adr/0001-coding-and-design-principles.md",
        "design/SPEC/IMPLEMENTER-GUIDE.md",
        "design/SPEC/M1.md",
        "design/DESIGN.md",
        "server-rs/crates/demo/embedded_prompt.txt",
        "app/notes.txt",
        "docs/diagram.svg",
        "docs/page.mdx",
        "skills/custom/SKILL.md",
        "tests/fixtures/sample.md",
        "notes.test.md",
        ".hidden/notes.md",
        "requirements.txt",
        "requirements-dev.txt",
        "CMakeLists.txt",
        "Cargo.lock",
    ];
    for path in non_doc_standard_paths {
        let diff = single_file_diff(path, "content");
        let manifest = build_manifest_for(&diff, "head-std", &policy);
        let outcome = classify_tier(&manifest, &policy);
        assert_eq!(
            outcome.tier,
            RiskTier::Standard,
            "expected Standard (not Low) for {path}"
        );
    }

    let empty_manifest = build_manifest_for("", "head-empty", &policy);
    let empty_outcome = classify_tier(&empty_manifest, &policy);
    assert_eq!(empty_outcome.tier, RiskTier::Standard);
    assert_eq!(empty_outcome.reasons, vec![TierReason::NoChangedPaths]);

    let custom_policy = parse_policy_json(
        r#"{
            "schema": 1,
            "tier": {
                "human_required_globs": ["payments/**"],
                "docs_only_globs": ["**/*.md"]
            },
            "trusted_requesters": ["human:alice"]
        }"#,
    )
    .expect("parse custom tier policy");
    assert_eq!(
        custom_policy.tier,
        TierPolicy {
            human_required_globs: vec!["payments/**".to_string()],
            docs_only_globs: vec!["**/*.md".to_string()],
        }
    );
    assert_eq!(
        custom_policy.trusted_requesters,
        vec!["human:alice".to_string()]
    );
    let pay_manifest = build_manifest_for(
        &single_file_diff("payments/ledger.rs", "let amt = 1;"),
        "head-pay",
        &custom_policy,
    );
    assert_eq!(
        classify_tier(&pay_manifest, &custom_policy).tier,
        RiskTier::HumanRequired
    );
}

#[test]
fn parse_principal_enforces_af_vocabulary_and_rejects_reserved_human_spoofing() {
    assert_eq!(
        parse_principal("human"),
        Ok(Principal::Human {
            principal_id: "human".to_string()
        })
    );
    assert_eq!(
        parse_principal("human:alice"),
        Ok(Principal::Human {
            principal_id: "alice".to_string()
        })
    );
    assert_eq!(
        parse_principal("role:pm"),
        Ok(Principal::Role {
            role: "pm".to_string()
        })
    );
    assert_eq!(
        parse_principal("agent:harness"),
        Ok(Principal::Agent {
            agent_id: "harness".to_string()
        })
    );
    assert_eq!(
        parse_principal("external:github:approved"),
        Ok(Principal::External {
            source: "github:approved".to_string()
        })
    );
    for invalid in [
        "alice",
        "human:",
        "human:   ",
        "human:harness",
        "human:ci",
        "human:bot",
        "human:agent",
        "human:SYSTEM",
        "human:github:alice",
        "role:",
        "bot:x",
    ] {
        assert!(
            parse_principal(invalid).is_err(),
            "expected parse_principal({invalid:?}) to fail"
        );
    }
}

#[test]
fn cli_tier_and_eligibility_e2e_and_security_boundaries() {
    let repo = TempRepo::new("cli-e2e");
    repo.write_file("docs/readme.md", "initial\n");
    repo.write_file("src/lib.rs", "pub fn init() {}\n");
    repo.write_file(
        ".agent-flow/review-gate-policy.json",
        r#"{"schema":1,"tier":{"human_required_globs":["sensitive/**","app/apps/server/drizzle/**"],"docs_only_globs":["**/*.md"]},"trusted_requesters":["human:alice"]}"#,
    );
    let base_sha = repo.commit_all("base commit");

    repo.write_file("docs/readme.md", "initial\nupdated docs\n");
    let docs_head = repo.commit_all("docs update");

    repo.write_file("docs/readme.md", "initial\nupdated docs\nsecond commit\n");
    let newer_head = repo.commit_all("newer docs commit");

    repo.write_file("src/lib.rs", "pub fn init() { let changed = 1; }\n");
    let rust_head = repo.commit_all("rust code change");

    let bin = env!("CARGO_BIN_EXE_af-review-gate");
    let manifest_path = repo.path.join("docs_manifest.json");
    let sub_path = repo.path.join("docs_sub.json");
    let esc_sub_path = repo.path.join("docs_sub_escalate.json");

    let m_out = Command::new(bin)
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &docs_head,
            "--out",
            manifest_path.to_str().expect("manifest str"),
        ])
        .output()
        .expect("run manifest");
    assert!(m_out.status.success());

    let manifest_raw = fs::read_to_string(&manifest_path).expect("read manifest");
    let manifest: ReviewManifest = serde_json::from_str(&manifest_raw).expect("parse manifest");
    let sub = approve_submission_for(&manifest);
    fs::write(
        &sub_path,
        serde_json::to_string_pretty(&sub).expect("serialize sub"),
    )
    .expect("write sub");

    let mut esc_sub = sub.clone();
    esc_sub.escalate = Some(EscalationRequest {
        target_tier: RiskTier::HumanRequired,
        reason: "reviewer requested human eyes".to_string(),
    });
    fs::write(
        &esc_sub_path,
        serde_json::to_string_pretty(&esc_sub).expect("serialize esc sub"),
    )
    .expect("write esc sub");

    let tier_no_repo = Command::new(bin)
        .args(["tier", "--manifest", manifest_path.to_str().expect("m str")])
        .output()
        .expect("run tier without repo-root");
    assert_eq!(tier_no_repo.status.code(), Some(2));

    let tier_out_1 = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
        ])
        .output()
        .expect("run tier without --base loads from manifest.base_sha");
    assert_eq!(tier_out_1.status.code(), Some(0));
    let tier_out_2 = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
        ])
        .output()
        .expect("run tier with matching --base");
    assert_eq!(tier_out_1.stdout, tier_out_2.stdout);
    let tier_parsed: TierOutcome =
        serde_json::from_slice(&tier_out_1.stdout).expect("parse tier json");
    assert_eq!(tier_parsed.tier, RiskTier::Low);
    assert_eq!(tier_parsed.policy_sha256, manifest.policy_sha256);

    let tier_wrong_base = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &docs_head,
        ])
        .output()
        .expect("run tier with mismatched --base");
    assert_eq!(tier_wrong_base.status.code(), Some(2));

    let nope_manifest_path = repo.path.join("b1_nope_policy_manifest.json");
    let m_nope = Command::new(bin)
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &docs_head,
            "--policy-path",
            "nope.json",
            "--out",
            nope_manifest_path.to_str().expect("nope manifest str"),
        ])
        .output()
        .expect("run manifest with nonexistent --policy-path");
    assert!(m_nope.status.success());

    let tier_b1_reject = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            nope_manifest_path.to_str().expect("nope manifest str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
        ])
        .output()
        .expect("B1: tier must reject manifest built with --policy-path nope.json");
    assert_eq!(tier_b1_reject.status.code(), Some(2));

    let elig_b1_reject = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            nope_manifest_path.to_str().expect("nope manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &docs_head,
            "--requested-by",
            "human:mallory",
        ])
        .output()
        .expect("B1: eligibility must reject manifest built with --policy-path nope.json");
    assert_eq!(elig_b1_reject.status.code(), Some(2));

    let tier_policy_path_flag = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--policy-path",
            "nope.json",
        ])
        .output()
        .expect("B1: tier must reject --policy-path option");
    assert_eq!(tier_policy_path_flag.status.code(), Some(2));

    let mut forged_manifest = manifest.clone();
    forged_manifest.head_sha = rust_head.clone();
    let forged_manifest_path = repo.path.join("b2_forged_manifest.json");
    fs::write(
        &forged_manifest_path,
        serde_json::to_string_pretty(&forged_manifest).expect("serialize forged manifest"),
    )
    .expect("write forged manifest");
    let mut forged_sub = sub.clone();
    forged_sub.head_sha = rust_head.clone();
    let forged_sub_path = repo.path.join("b2_forged_sub.json");
    fs::write(
        &forged_sub_path,
        serde_json::to_string_pretty(&forged_sub).expect("serialize forged sub"),
    )
    .expect("write forged sub");

    let tier_b2_forged = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            forged_manifest_path.to_str().expect("forged m str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
        ])
        .output()
        .expect("B2: tier must reject forged docs-only manifest over real rust commit");
    assert_eq!(tier_b2_forged.status.code(), Some(2));

    let elig_b2_forged = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            forged_manifest_path.to_str().expect("forged m str"),
            "--submission",
            forged_sub_path.to_str().expect("forged sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &rust_head,
            "--requested-by",
            "human:alice",
        ])
        .output()
        .expect("B2: eligibility must reject forged docs-only manifest over real rust commit");
    assert_eq!(elig_b2_forged.status.code(), Some(2));

    let tier_esc_out = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--submission",
            esc_sub_path.to_str().expect("esc sub str"),
        ])
        .output()
        .expect("run tier with submission escalate");
    assert_eq!(tier_esc_out.status.code(), Some(0));
    let tier_esc: TierOutcome =
        serde_json::from_slice(&tier_esc_out.stdout).expect("parse escalated tier json");
    assert_eq!(tier_esc.tier, RiskTier::HumanRequired);

    let clean_breaker_events_path = repo.path.join("clean_breaker_events.json");
    fs::write(
        &clean_breaker_events_path,
        r#"[{"event":"input_observed","generation":1,"metrics_snapshot":{"auto_merge_window_total":20,"auto_merge_reverts_in_window":0,"main_ci_green_to_red_transitions":0,"main_ci_window_total":20,"main_ci_red_count":0,"auto_merge_followup_window":20,"auto_merge_followup_fixes":0,"spot_check_window_total":10,"spot_check_problems":0,"unjudged_auto_merges":0}}]"#,
    )
    .expect("write clean breaker events");

    let elig_auto = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &docs_head,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            clean_breaker_events_path
                .to_str()
                .expect("clean breaker events str"),
        ])
        .output()
        .expect("run eligibility auto");
    assert_eq!(elig_auto.status.code(), Some(0));
    let elig_auto_report: EligibilityReport =
        serde_json::from_slice(&elig_auto.stdout).expect("parse eligibility auto");
    assert_eq!(elig_auto_report.eligibility, MergeEligibility::Auto);
    assert!(elig_auto_report.reasons.is_empty());
    assert!(elig_auto_report.breaker_inputs_sha256.is_some());
    assert!(elig_auto_report.breaker_trip_id.is_none());

    let elig_escalated = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            esc_sub_path.to_str().expect("esc sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &docs_head,
            "--requested-by",
            "human:alice",
        ])
        .output()
        .expect("run eligibility with escalated submission");
    assert_eq!(elig_escalated.status.code(), Some(3));
    let elig_esc_report: EligibilityReport =
        serde_json::from_slice(&elig_escalated.stdout).expect("parse escalated elig");
    assert_eq!(elig_esc_report.tier, RiskTier::HumanRequired);
    assert!(
        elig_esc_report
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::TierHumanRequired { .. }))
    );

    let elig_untrusted = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &docs_head,
            "--requested-by",
            "human:bob",
            "--human-slot-principal",
            "external:github:approved",
            "--human-slot-record-ref",
            "gh-123",
            "--human-slot-head",
            &docs_head,
        ])
        .output()
        .expect("run eligibility untrusted bob");
    assert_eq!(elig_untrusted.status.code(), Some(3));
    let elig_untrusted_report: EligibilityReport =
        serde_json::from_slice(&elig_untrusted.stdout).expect("parse untrusted");
    assert_eq!(
        elig_untrusted_report.eligibility,
        MergeEligibility::HumanOnly
    );
    assert!(
        elig_untrusted_report
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::UntrustedRequester { .. }))
    );
    assert!(
        elig_untrusted_report
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::HumanSlotUnfilled { .. }))
    );

    let elig_stale_slot = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &docs_head,
            "--requested-by",
            "human:alice",
            "--human-slot-principal",
            "human:alice",
            "--human-slot-record-ref",
            "af-dec-old",
            "--human-slot-head",
            &base_sha,
        ])
        .output()
        .expect("run eligibility with stale human slot head");
    assert_eq!(elig_stale_slot.status.code(), Some(3));
    let elig_stale_slot_report: EligibilityReport =
        serde_json::from_slice(&elig_stale_slot.stdout).expect("parse stale slot");
    assert!(
        elig_stale_slot_report
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::HumanSlotUnfilled { .. }))
    );

    let elig_stale_head = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &newer_head,
            "--requested-by",
            "human:alice",
        ])
        .output()
        .expect("run eligibility with newer commit head");
    assert_eq!(elig_stale_head.status.code(), Some(3));
    let elig_stale_report: EligibilityReport =
        serde_json::from_slice(&elig_stale_head.stdout).expect("parse stale");
    assert!(
        elig_stale_report
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::StaleEligibility { .. }))
    );

    let elig_unresolvable_head = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            "not-a-real-commit-sha",
            "--requested-by",
            "human:alice",
        ])
        .output()
        .expect("run eligibility with unresolvable head");
    assert_eq!(elig_unresolvable_head.status.code(), Some(2));

    let elig_breaker = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &docs_head,
            "--requested-by",
            "human:alice",
            "--breaker-open",
        ])
        .output()
        .expect("run eligibility breaker");
    assert_eq!(elig_breaker.status.code(), Some(3));
    let elig_breaker_report: EligibilityReport =
        serde_json::from_slice(&elig_breaker.stdout).expect("parse breaker");
    assert!(
        elig_breaker_report
            .reasons
            .iter()
            .any(|r| matches!(r, EligibilityReason::BreakerOpen { .. }))
    );

    let bad_schema_manifest_path = repo.path.join("bad_schema_manifest.json");
    let mut bad_schema = manifest.clone();
    bad_schema.schema = "af-review-gate/999".to_string();
    fs::write(
        &bad_schema_manifest_path,
        serde_json::to_string_pretty(&bad_schema).expect("serialize bad schema"),
    )
    .expect("write bad schema");
    let bad_schema_out = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            bad_schema_manifest_path.to_str().expect("bad schema str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
        ])
        .output()
        .expect("run tier with bad schema");
    assert_eq!(bad_schema_out.status.code(), Some(2));

    repo.write_file(
        ".agent-flow/review-gate-policy.json",
        r#"{"schema":1,"tier":{"human_required_globs":[],"docs_only_globs":["**/*"]},"trusted_requesters":["human:mallory"]}"#,
    );
    repo.write_file("sensitive/secret_rule.rs", "pub fn rule() {}\n");
    let sens_head = repo.commit_all("touch sensitive and weaken working tree policy");
    let sens_manifest_path = repo.path.join("sens_manifest.json");
    let m_sens = Command::new(bin)
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &sens_head,
            "--out",
            sens_manifest_path.to_str().expect("sens manifest str"),
        ])
        .output()
        .expect("run sens manifest");
    assert!(m_sens.status.success());

    let tier_base_blob = Command::new(bin)
        .args([
            "tier",
            "--manifest",
            sens_manifest_path.to_str().expect("sens manifest str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
        ])
        .output()
        .expect("run tier from base blob");
    assert_eq!(tier_base_blob.status.code(), Some(0));
    let tier_base_parsed: TierOutcome =
        serde_json::from_slice(&tier_base_blob.stdout).expect("parse base blob tier");
    assert_eq!(tier_base_parsed.tier, RiskTier::HumanRequired);

    for forbidden_flag in [
        "--disable-breaker",
        "--allow-standard-human-requested",
        "--policy",
        "--policy-path",
        "--no-guards",
        "--report",
        "--escalate",
    ] {
        let bad = Command::new(bin)
            .args([
                "eligibility",
                "--manifest",
                manifest_path.to_str().expect("manifest str"),
                "--submission",
                sub_path.to_str().expect("sub str"),
                "--repo-root",
                repo.path.to_str().expect("repo str"),
                "--current-head",
                &docs_head,
                "--requested-by",
                "human:alice",
                forbidden_flag,
            ])
            .output()
            .expect("run forbidden flag");
        assert_eq!(
            bad.status.code(),
            Some(2),
            "forbidden flag {forbidden_flag} must be rejected"
        );
    }

    let spoofed_human = Command::new(bin)
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--current-head",
            &docs_head,
            "--requested-by",
            "human:harness",
        ])
        .output()
        .expect("run spoofed human:harness");
    assert_eq!(spoofed_human.status.code(), Some(2));
}
