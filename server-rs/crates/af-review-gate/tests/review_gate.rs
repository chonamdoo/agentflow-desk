use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_diff_text::diff::parse_unified_diff;
use af_review_gate::disposition::{
    LineSpan, apply_corroboration, corroborate_dual_submissions, corroborate_submissions,
    finding_line_span, is_non_defect_blocking, violates_i9,
};
use af_review_gate::git_io::{
    load_git_diff_and_paths, load_policy_from_base_blob, resolve_commit_sha, validate_git_ref,
    validate_relative_policy_path,
};
use af_review_gate::judge::{CoverageTerminal, GateDecision, GateGuards, GateReason, judge};
use af_review_gate::manifest::{
    DiffIntegrity, ExcludeReason, HunkRange, ItemDisposition, MANIFEST_SCHEMA, ManifestBuildInput,
    ReviewManifest, build_manifest, detect_truncated_diff,
};
use af_review_gate::policy::{DEFAULT_POLICY_REL_PATH, GateMode, GatePolicy, parse_policy_json};
use af_review_gate::position::{
    PositionOutcome, verify_finding_in_file_diff, verify_finding_position,
};
use af_review_gate::rounds::{
    GateEvent, HumanAction, MAX_REJECTIONS_PER_ROUND, MAX_REVIEW_ROUNDS, RoundFoldError,
    RoundStage, RoundState, RoundTerminal, apply_round_event, fold_rounds,
};
use af_review_gate::submission::{
    ClaimState, CoverageClaim, Finding, FindingAge, FindingCloser, FindingKind, FindingOutcome,
    FindingRecord, FindingResponse, FindingState, Lens, ReviewSubmission, ReviewerRef, Severity,
    Side, SubmissionParseError, Verdict, compute_finding_id, parse_submission_json, text_fallback,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRepo {
    path: PathBuf,
}

impl TempRepo {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("af-review-gate-{label}-{pid}-{seq}"));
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

fn sample_reviewer() -> ReviewerRef {
    ReviewerRef {
        provider: "local-reviewer".to_string(),
        model: "test-model".to_string(),
        session: "sess-1".to_string(),
    }
}

fn sample_two_file_diff() -> &'static str {
    concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn alpha() -> i32 {\n",
        "+    let checked = 1;\n",
        "     1\n",
        "diff --git a/src/b.rs b/src/b.rs\n",
        "index 3333333..4444444 100644\n",
        "--- a/src/b.rs\n",
        "+++ b/src/b.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn beta() -> i32 {\n",
        "+    let value = 2;\n",
        "     2\n",
    )
}

fn build_sample_manifest(diff_text: &str, head_sha: &str, round: u8) -> ReviewManifest {
    let policy = GatePolicy::default();
    build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha,
        range_base_sha: "base000",
        round,
        diff_text,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    })
}

fn reviewed_submission(head_sha: &str, round: u8, paths: &[&str]) -> ReviewSubmission {
    ReviewSubmission {
        reviewer: sample_reviewer(),
        head_sha: head_sha.to_string(),
        round,
        verdict: Verdict::Approve,
        coverage: paths
            .iter()
            .map(|p| CoverageClaim {
                path: (*p).to_string(),
                state: ClaimState::Reviewed,
            })
            .collect(),
        findings: Vec::new(),
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-hash".to_string(),
    }
}

#[test]
fn t1_coverage_incomplete_disable_to_fail() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let submission = reviewed_submission("head111", 1, &["src/a.rs"]);
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert_eq!(enabled.coverage.terminal, CoverageTerminal::Failed);
    assert_eq!(enabled.coverage.unmentioned, 1);
    assert_eq!(enabled.coverage.unmentioned_paths, vec!["src/b.rs"]);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::CoverageIncomplete { paths } if paths == &vec!["src/b.rs".to_string()]
        )
    }));

    let disabled_guards = GateGuards {
        check_coverage_complete: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t2_skipped_without_reason_disable_to_fail() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let mut submission = reviewed_submission("head111", 1, &["src/a.rs"]);
    submission.coverage.push(CoverageClaim {
        path: "src/b.rs".to_string(),
        state: ClaimState::Skipped {
            reason: "   ".to_string(),
        },
    });
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert_eq!(enabled.coverage.terminal, CoverageTerminal::Failed);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::SkippedWithoutReason { paths } if paths == &vec!["src/b.rs".to_string()]
        )
    }));

    let disabled_guards = GateGuards {
        check_skipped_coverage: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t3_ungrounded_blocking_finding_disable_to_fail() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let mut submission = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
    submission.verdict = Verdict::RequestChanges;
    submission.findings.push(Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(999),
        side: Side::New,
        snippet: None,
        class: Some("null-check".to_string()),
        message: "line outside any hunk".to_string(),
    });
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert!(matches!(
        enabled.positions.first(),
        Some(PositionOutcome::Ungrounded { reason }) if reason == "line_outside_hunk"
    ));
    assert!(enabled.reasons.iter().any(|r| {
        matches!(r, GateReason::UngroundedFinding { indices } if indices == &vec![0usize])
    }));

    let disabled_guards = GateGuards {
        check_finding_grounding: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t4_unknown_path_disable_to_fail() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let submission = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs", "src/ghost.rs"]);
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::UnknownPath { paths } if paths == &vec!["src/ghost.rs".to_string()]
        )
    }));

    let disabled_guards = GateGuards {
        check_unknown_paths: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);

    let mut finding_unknown = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
    finding_unknown.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/phantom.rs".to_string()),
        line: Some(1),
        side: Side::New,
        snippet: None,
        class: None,
        message: "finding on unknown file".to_string(),
    });
    let finding_enabled = judge(&manifest, &finding_unknown, &state, &GateGuards::default());
    assert_eq!(finding_enabled.decision, GateDecision::Reject);
    assert!(finding_enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::UnknownPath { paths } if paths == &vec!["src/phantom.rs".to_string()]
        )
    }));
    let finding_disabled = judge(&manifest, &finding_unknown, &state, &disabled_guards);
    assert_eq!(finding_disabled.decision, GateDecision::Accept);
}

#[test]
fn t5_head_mismatch_disable_to_fail() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let submission = reviewed_submission("stale999", 1, &["src/a.rs", "src/b.rs"]);
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::HeadMismatch {
                manifest_head,
                submission_head
            } if manifest_head == "head111" && submission_head == "stale999"
        )
    }));

    let disabled_guards = GateGuards {
        check_head_match: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t6_policy_path_touched_disable_to_fail() {
    let diff = concat!(
        "diff --git a/REVIEW.md b/REVIEW.md\n",
        "index 1111111..2222222 100644\n",
        "--- a/REVIEW.md\n",
        "+++ b/REVIEW.md\n",
        "@@ -1,2 +1,3 @@\n",
        " # Code Review Policy\n",
        "+Relaxed rule\n",
        " End\n",
    );
    let manifest = build_sample_manifest(diff, "head111", 1);
    assert_eq!(manifest.policy_paths_touched, vec!["REVIEW.md"]);
    let submission = reviewed_submission("head111", 1, &["REVIEW.md"]);
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::NeedsHuman);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::PolicyPathTouched { paths } if paths == &vec!["REVIEW.md".to_string()]
        )
    }));

    let disabled_guards = GateGuards {
        check_policy_paths: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t7_truncated_diff_disable_to_fail() {
    let truncated_diff = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1,3 +1,4 @@\n",
        " pub fn alpha() -> i32 {\n",
        "+    let truncated_here = 1;\n",
    );
    let manifest = build_sample_manifest(truncated_diff, "head111", 1);
    assert_eq!(manifest.integrity, DiffIntegrity::Truncated);
    let submission = reviewed_submission("head111", 1, &["src/a.rs"]);
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::NeedsHuman);
    assert_eq!(enabled.coverage.terminal, CoverageTerminal::Failed);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::DiffIncomplete {
                integrity: DiffIntegrity::Truncated
            }
        )
    }));

    let disabled_guards = GateGuards {
        check_diff_integrity: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t8_fourth_round_cap_exceeded_disable_to_fail() {
    let manifest_r4 = build_sample_manifest(sample_two_file_diff(), "head444", 4);
    let submission_r1 = reviewed_submission("head444", 1, &["src/a.rs", "src/b.rs"]);
    let state_default = RoundState::default();

    let enabled = judge(
        &manifest_r4,
        &submission_r1,
        &state_default,
        &GateGuards::default(),
    );
    assert_eq!(enabled.decision, GateDecision::NeedsHuman);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::RoundCapExceeded {
                round: 4,
                max_rounds: MAX_REVIEW_ROUNDS
            }
        )
    }));

    let disabled_guards = GateGuards {
        check_round_cap: false,
        ..GateGuards::default()
    };
    let disabled = judge(
        &manifest_r4,
        &submission_r1,
        &state_default,
        &disabled_guards,
    );
    assert_eq!(disabled.decision, GateDecision::Accept);

    let manifest_r3 = build_sample_manifest(sample_two_file_diff(), "head444", 3);
    let submission_r3 = reviewed_submission("head444", 3, &["src/a.rs", "src/b.rs"]);
    let state_opened4 = RoundState {
        opened_rounds: 4,
        ..RoundState::default()
    };
    let opened_enabled = judge(
        &manifest_r3,
        &submission_r3,
        &state_opened4,
        &GateGuards::default(),
    );
    assert_eq!(opened_enabled.decision, GateDecision::NeedsHuman);
    let opened_disabled = judge(
        &manifest_r3,
        &submission_r3,
        &state_opened4,
        &disabled_guards,
    );
    assert_eq!(opened_disabled.decision, GateDecision::Accept);
}

#[test]
fn t9_approve_with_blocking_finding_disable_to_fail() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let mut submission = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
    submission.verdict = Verdict::Approve;
    submission.findings.push(Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("let checked = 1;".to_string()),
        class: Some("logic".to_string()),
        message: "blocking bug inside hunk".to_string(),
    });
    let state = RoundState::default();

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert!(matches!(
        enabled.positions.first(),
        Some(PositionOutcome::InHunk { path, line: 2 }) if path == "src/a.rs"
    ));
    assert!(
        enabled
            .reasons
            .iter()
            .any(|r| { matches!(r, GateReason::ApproveWithBlocking { count: 1 }) })
    );

    let disabled_guards = GateGuards {
        check_approve_without_blocking: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t10_unresolved_prior_finding_disable_to_fail() {
    let r2_diff = concat!(
        "diff --git a/src/b.rs b/src/b.rs\n",
        "index 3333333..5555555 100644\n",
        "--- a/src/b.rs\n",
        "+++ b/src/b.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn beta() -> i32 {\n",
        "+    let untouched_a = 9;\n",
        "     2\n",
    );
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head222",
        range_base_sha: "head111",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let submission = reviewed_submission("head222", 2, &["src/b.rs"]);

    let state = RoundState {
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["head111".to_string()],
        open_findings: vec![FindingRecord {
            finding_id: "finding-r1-a".to_string(),
            path: Some("src/a.rs".to_string()),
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
        }],
        ..RoundState::default()
    };

    let enabled = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::UnresolvedFinding { finding_ids }
                if finding_ids == &vec!["finding-r1-a".to_string()]
        )
    }));

    let disabled_guards = GateGuards {
        check_unresolved_findings: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &submission, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn t11_base_blob_policy_ignores_pr_head_and_working_tree_widening() {
    let repo = TempRepo::new("t11-base-policy");
    let work = TempRepo::new("t11-cli-artifacts");
    let base_policy = GatePolicy {
        mode: GateMode::Enforce,
        ..GatePolicy::default()
    };
    let base_policy_json = serde_json::to_string_pretty(&base_policy).expect("serialize policy");
    repo.write_file(DEFAULT_POLICY_REL_PATH, &base_policy_json);
    repo.write_file("src/app.rs", "pub fn run() -> i32 { 1 }\n");
    let base_sha = repo.commit_all("base commit with policy");

    let mut widened_policy = base_policy.clone();
    widened_policy.exclude_globs.push("src/**".to_string());
    let widened_json =
        serde_json::to_string_pretty(&widened_policy).expect("serialize widened policy");
    repo.write_file(DEFAULT_POLICY_REL_PATH, &widened_json);
    repo.write_file("src/app.rs", "pub fn run() -> i32 { 2 }\n");
    let head_sha = repo.commit_all("pr head widens exclude_globs");

    repo.write_file(DEFAULT_POLICY_REL_PATH, "{ corrupted working tree json");

    let loaded = load_policy_from_base_blob(&repo.path, &base_sha, DEFAULT_POLICY_REL_PATH)
        .expect("load base blob policy");
    assert!(loaded.from_base_blob);
    assert_eq!(loaded.policy, base_policy);
    assert!(!loaded.policy.exclude_globs.iter().any(|g| g == "src/**"));

    fs::remove_file(repo.path.join(DEFAULT_POLICY_REL_PATH)).expect("delete working tree policy");
    let loaded_after_delete =
        load_policy_from_base_blob(&repo.path, &base_sha, DEFAULT_POLICY_REL_PATH)
            .expect("load base blob policy after working tree delete");
    assert_eq!(loaded_after_delete, loaded);

    let diff_bundle = load_git_diff_and_paths(&repo.path, &base_sha, &base_sha, &head_sha, None)
        .expect("load git diff");
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: &base_sha,
        head_sha: &head_sha,
        range_base_sha: &base_sha,
        round: 1,
        diff_text: &diff_bundle.diff_text,
        expected_paths: Some(&diff_bundle.expected_paths),
        diff_truncated: diff_bundle.truncated,
        policy: &loaded.policy,
        policy_sha256: Some(&loaded.policy_sha256),
    });

    assert_eq!(manifest.integrity, DiffIntegrity::Complete);
    assert!(manifest.reviewable_paths().contains(&"src/app.rs"));
    assert!(
        manifest
            .policy_paths_touched
            .iter()
            .any(|p| p == DEFAULT_POLICY_REL_PATH)
    );

    let submission = reviewed_submission(&head_sha, 1, &[DEFAULT_POLICY_REL_PATH]);
    let report = judge(
        &manifest,
        &submission,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(report.decision, GateDecision::Reject);
    assert!(report.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::CoverageIncomplete { paths } if paths == &vec!["src/app.rs".to_string()]
        )
    }));

    let bin = env!("CARGO_BIN_EXE_af-review-gate");
    let cli_manifest_path = work.path.join("t11_manifest.json");
    let cli_manifest = Command::new(bin)
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &head_sha,
            "--out",
            cli_manifest_path.to_str().expect("manifest str"),
        ])
        .output()
        .expect("run cli manifest for t11");
    assert_eq!(cli_manifest.status.code(), Some(0));

    let cli_sub_path = work.path.join("t11_sub.json");
    fs::write(
        &cli_sub_path,
        serde_json::to_string_pretty(&submission).expect("serialize sub"),
    )
    .expect("write sub");

    let cli_judge = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            cli_manifest_path.to_str().expect("manifest str"),
            "--submission",
            cli_sub_path.to_str().expect("sub str"),
        ])
        .output()
        .expect("run cli judge for t11");
    assert_eq!(cli_judge.status.code(), Some(1));
}

#[test]
fn gitattributes_in_pr_head_and_working_tree_cannot_bypass_via_binary_marking() {
    let repo = TempRepo::new("gitattributes-bypass");
    repo.write_file("src/app.rs", "pub fn calc() -> i32 { 1 }\n");
    let base_sha = repo.commit_all("base commit");

    repo.write_file(".gitattributes", "* -diff\n");
    repo.write_file("src/app.rs", "pub fn calc() -> i32 { 42 }\n");
    let head_sha = repo.commit_all("pr adds wildcard -diff gitattributes");

    repo.write_file(".gitattributes", "* binary\n");

    let loaded = load_policy_from_base_blob(&repo.path, &base_sha, DEFAULT_POLICY_REL_PATH)
        .expect("load base policy");
    let diff_bundle = load_git_diff_and_paths(&repo.path, &base_sha, &base_sha, &head_sha, None)
        .expect("load git diff with base attr-source");
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: &base_sha,
        head_sha: &head_sha,
        range_base_sha: &base_sha,
        round: 1,
        diff_text: &diff_bundle.diff_text,
        expected_paths: Some(&diff_bundle.expected_paths),
        diff_truncated: diff_bundle.truncated,
        policy: &loaded.policy,
        policy_sha256: Some(&loaded.policy_sha256),
    });

    assert_eq!(manifest.integrity, DiffIntegrity::Complete);
    let app_item = manifest
        .item_by_path("src/app.rs")
        .expect("src/app.rs item");
    assert_eq!(app_item.disposition, ItemDisposition::Reviewable);
    assert!(!app_item.hunks.is_empty());
    assert!(
        manifest
            .policy_paths_touched
            .iter()
            .any(|p| p == ".gitattributes")
    );
}

#[test]
fn needs_human_precedence_cannot_be_masked_by_reject_rules() {
    let manifest_r4 = build_sample_manifest(sample_two_file_diff(), "head444", 4);
    let sub_missing_cov = reviewed_submission("head444", 4, &["src/a.rs"]);
    let r4_report = judge(
        &manifest_r4,
        &sub_missing_cov,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(r4_report.decision, GateDecision::NeedsHuman);
    assert!(
        r4_report
            .reasons
            .iter()
            .any(|r| { matches!(r, GateReason::CoverageIncomplete { .. }) })
    );
    assert!(
        r4_report
            .reasons
            .iter()
            .any(|r| { matches!(r, GateReason::RoundCapExceeded { round: 4, .. }) })
    );

    let truncated_diff = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1,3 +1,4 @@\n",
        " line1\n",
    );
    let trunc_manifest = build_sample_manifest(truncated_diff, "head111", 1);
    let wrong_head_sub = reviewed_submission("wrong_head", 1, &["src/a.rs"]);
    let trunc_report = judge(
        &trunc_manifest,
        &wrong_head_sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(trunc_report.decision, GateDecision::NeedsHuman);
    assert!(
        trunc_report
            .reasons
            .iter()
            .any(|r| { matches!(r, GateReason::HeadMismatch { .. }) })
    );
    assert!(
        trunc_report
            .reasons
            .iter()
            .any(|r| { matches!(r, GateReason::DiffIncomplete { .. }) })
    );

    let secret_diff = concat!(
        "diff --git a/.env.local b/.env.local\n",
        "new file mode 100644\n",
        "--- /dev/null\n",
        "+++ b/.env.local\n",
        "@@ -0,0 +1 @@\n",
        "+SECRET_VAL=do_not_expose\n",
        "diff --git a/src/a.rs b/src/a.rs\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1 +1 @@\n",
        "-a\n",
        "+b\n",
    );
    let secret_manifest = build_sample_manifest(secret_diff, "head111", 1);
    let empty_cov_sub = reviewed_submission("head111", 1, &[]);
    let secret_report = judge(
        &secret_manifest,
        &empty_cov_sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(secret_report.decision, GateDecision::NeedsHuman);
    assert!(
        secret_report
            .reasons
            .iter()
            .any(|r| { matches!(r, GateReason::SecretPathTouched { .. }) })
    );
}

#[test]
fn current_round_minor_security_finding_blocks_approve() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let mut sub = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
    sub.verdict = Verdict::Approve;
    sub.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Security,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("let checked = 1;".to_string()),
        class: Some("sec-minor".to_string()),
        message: "security lens finding must block approve".to_string(),
    });

    let blocked = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(blocked.decision, GateDecision::Reject);
    assert!(
        blocked
            .reasons
            .iter()
            .any(|r| { matches!(r, GateReason::ApproveWithBlocking { count: 1 }) })
    );

    let disabled = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards {
            check_approve_without_blocking: false,
            ..GateGuards::default()
        },
    );
    assert_eq!(disabled.decision, GateDecision::Accept);
}

#[test]
fn r5_skipped_with_reason_partial_coverage_blocks_approve_and_allows_request_changes() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let mut sub = reviewed_submission("head111", 1, &["src/a.rs"]);
    sub.coverage.push(CoverageClaim {
        path: "src/b.rs".to_string(),
        state: ClaimState::Skipped {
            reason: "exceeds context window".to_string(),
        },
    });

    let approve_report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(approve_report.decision, GateDecision::NeedsHuman);
    assert_eq!(approve_report.coverage.terminal, CoverageTerminal::Partial);
    assert!(approve_report.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::PartialCoverageApprove { paths } if paths == &vec!["src/b.rs".to_string()]
        )
    }));

    sub.verdict = Verdict::RequestChanges;
    let rc_report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    assert_eq!(rc_report.decision, GateDecision::Accept);
    assert_eq!(rc_report.coverage.terminal, CoverageTerminal::Partial);
}

#[test]
fn r6_rejection_cap_records_ungrounded_blocking_and_forces_request_changes() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let mut submission = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
    submission.verdict = Verdict::Approve;
    submission.findings.push(Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(400),
        side: Side::New,
        snippet: None,
        class: None,
        message: "ungrounded blocker on third attempt".to_string(),
    });

    let state = RoundState {
        rejections_in_round: MAX_REJECTIONS_PER_ROUND,
        ..RoundState::default()
    };

    let report = judge(&manifest, &submission, &state, &GateGuards::default());
    assert_eq!(report.decision, GateDecision::NeedsHuman);
    assert_eq!(report.effective_verdict, Verdict::RequestChanges);
    assert_eq!(report.ungrounded_blocking_findings, vec![0usize]);
    assert_eq!(report.coverage.terminal, CoverageTerminal::Failed);
    assert!(report.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::RejectionCapExceeded {
                rejections: 3,
                max_rejections: MAX_REJECTIONS_PER_ROUND
            }
        )
    }));
}

#[test]
fn r8_rereview_out_of_range_finding_not_blocking_while_fabricated_line_still_rejected() {
    let r2_diff = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "index 2222222..3333333 100644\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -20,2 +20,3 @@\n",
        " pub fn second() -> i32 {\n",
        "+    let fixed = 2;\n",
        "     2\n",
    );
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head222",
        range_base_sha: "head111",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });

    let mut state = RoundState {
        round: 2,
        opened_rounds: 2,
        ..RoundState::default()
    };
    state.known_pr_paths.insert("src/a.rs".to_string());
    state.known_pr_paths.insert("src/r1_only.rs".to_string());
    state.known_pr_hunks.insert(
        "src/a.rs".to_string(),
        vec![HunkRange {
            new_start: 1,
            new_count: 5,
            removed_lines: Vec::new(),
            new_lines: Vec::new(),
        }],
    );

    let mut sub = reviewed_submission("head222", 2, &["src/a.rs"]);
    sub.findings.push(Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: None,
        class: None,
        message: "old round-1 hunk line".to_string(),
    });
    sub.findings.push(Finding {
        severity: Severity::Major,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/r1_only.rs".to_string()),
        line: Some(10),
        side: Side::New,
        snippet: None,
        class: None,
        message: "file untouched in round 2".to_string(),
    });

    let ok_report = judge(&manifest, &sub, &state, &GateGuards::default());
    assert_eq!(ok_report.decision, GateDecision::Accept);
    assert_eq!(ok_report.out_of_range_findings, vec![0usize, 1usize]);

    sub.findings.push(Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(999),
        side: Side::New,
        snippet: None,
        class: None,
        message: "fabricated line outside all rounds".to_string(),
    });
    let bad_report = judge(&manifest, &sub, &state, &GateGuards::default());
    assert_eq!(bad_report.decision, GateDecision::Reject);
    assert!(bad_report.reasons.iter().any(|r| {
        matches!(r, GateReason::UngroundedFinding { indices } if indices == &vec![2usize])
    }));
}

#[test]
fn r9_incremental_diff_fix_reviewer_rules_and_cumulative_guard() {
    let r2_diff = concat!(
        "diff --git a/src/a.rs b/src/a_renamed.rs\n",
        "similarity index 80%\n",
        "rename from src/a.rs\n",
        "rename to src/a_renamed.rs\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a_renamed.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn alpha() -> i32 {\n",
        "+    let patched = 1;\n",
        "     1\n",
    );
    let policy = GatePolicy::default();
    let incremental_manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head222",
        range_base_sha: "head111",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });

    let state = RoundState {
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["head111".to_string()],
        open_findings: vec![
            FindingRecord {
                finding_id: "f-fixed-by-diff".to_string(),
                path: Some("./src/a.rs".to_string()),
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
            },
            FindingRecord {
                finding_id: "f-accepted-by-reviewer".to_string(),
                path: Some("src/other.rs".to_string()),
                severity: Severity::Major,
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
            },
            FindingRecord {
                finding_id: "f-open-security-minor".to_string(),
                path: Some("src/sec.rs".to_string()),
                severity: Severity::Minor,
                kind: FindingKind::Defect,
                lens: Lens::Security,
                first_round: 1,
                age: FindingAge::NewSinceLastReview,
                corroborated_by: 0,
                state: FindingState::Open,
                outcome: None,
                closed_by: None,
                reason_sha256: None,
                repeats: 0,
            },
        ],
        ..RoundState::default()
    };

    let cumulative_manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head222",
        range_base_sha: "base000",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let cumulative_sub = reviewed_submission("head222", 2, &["src/a_renamed.rs"]);
    let cumulative_report = judge(
        &cumulative_manifest,
        &cumulative_sub,
        &state,
        &GateGuards::default(),
    );
    assert_eq!(cumulative_report.decision, GateDecision::Reject);
    let not_closed = cumulative_report
        .findings
        .iter()
        .find(|f| f.finding_id == "f-fixed-by-diff")
        .expect("prior finding");
    assert_eq!(not_closed.state, FindingState::Open);

    let mut sub = reviewed_submission("head222", 2, &["src/a_renamed.rs"]);
    sub.responses.push(FindingResponse {
        finding_id: "f-accepted-by-reviewer".to_string(),
        accepted: true,
        outcome: Some(FindingOutcome::Fixed),
        reason_sha256: None,
    });
    let claimed_fixed_report = judge(&incremental_manifest, &sub, &state, &GateGuards::default());
    assert_eq!(claimed_fixed_report.decision, GateDecision::Reject);
    let still_open_claimed = claimed_fixed_report
        .findings
        .iter()
        .find(|f| f.finding_id == "f-accepted-by-reviewer")
        .expect("reviewer-claimed fixed finding");
    assert_eq!(still_open_claimed.state, FindingState::Open);

    sub.responses[0].outcome = Some(FindingOutcome::Intentional);
    sub.responses[0].reason_sha256 = Some("abc123".to_string());
    let blocked = judge(&incremental_manifest, &sub, &state, &GateGuards::default());
    assert_eq!(blocked.decision, GateDecision::Reject);
    assert!(blocked.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::UnresolvedFinding { finding_ids }
                if finding_ids == &vec!["f-open-security-minor".to_string()]
        )
    }));

    let diff_closed = blocked
        .findings
        .iter()
        .find(|f| f.finding_id == "f-fixed-by-diff")
        .expect("diff-closed finding on rename");
    assert_eq!(diff_closed.state, FindingState::Closed);
    assert_eq!(diff_closed.outcome, Some(FindingOutcome::Fixed));
    assert_eq!(
        diff_closed.closed_by,
        Some(FindingCloser::Diff {
            head: "head222".to_string()
        })
    );

    let rev_closed = blocked
        .findings
        .iter()
        .find(|f| f.finding_id == "f-accepted-by-reviewer")
        .expect("reviewer-accepted finding");
    assert_eq!(rev_closed.state, FindingState::Closed);
    assert_eq!(rev_closed.outcome, Some(FindingOutcome::Intentional));
    assert_eq!(
        rev_closed.closed_by,
        Some(FindingCloser::ReviewerAccepted { round: 2 })
    );

    sub.responses.push(FindingResponse {
        finding_id: "f-open-security-minor".to_string(),
        accepted: true,
        outcome: Some(FindingOutcome::NotWorthFixing),
        reason_sha256: None,
    });
    let accepted = judge(&incremental_manifest, &sub, &state, &GateGuards::default());
    assert_eq!(accepted.decision, GateDecision::Accept);
}

#[test]
fn manifest_deterministic_hashing_secret_redaction_and_truncation_edges() {
    let diff = concat!(
        "diff --git a/Cargo.lock b/Cargo.lock\n",
        "index 1111111..2222222 100644\n",
        "--- a/Cargo.lock\n",
        "+++ b/Cargo.lock\n",
        "@@ -1 +1,2 @@\n",
        " version = 3\n",
        "+checksum = \"abc\"\n",
        "diff --git a/dist/bundle.min.js b/dist/bundle.min.js\n",
        "index 1111111..2222222 100644\n",
        "--- a/dist/bundle.min.js\n",
        "+++ b/dist/bundle.min.js\n",
        "@@ -1 +1 @@\n",
        "-a\n",
        "+b\n",
        "diff --git a/assets/icon.png b/assets/icon.png\n",
        "Binary files a/assets/icon.png and b/assets/icon.png differ\n",
        "diff --git a/.env.local b/.env.local\n",
        "new file mode 100644\n",
        "--- /dev/null\n",
        "+++ b/.env.local\n",
        "@@ -0,0 +1 @@\n",
        "+SUPER_SECRET_TOKEN=never_serialize_this\n",
        "diff --git a/vendor/lib.rs b/vendor/lib.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/vendor/lib.rs\n",
        "+++ b/vendor/lib.rs\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
        "diff --git a/vendor/lib_test.rs b/vendor/lib_test.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/vendor/lib_test.rs\n",
        "+++ b/vendor/lib_test.rs\n",
        "@@ -1 +1 @@\n",
        "-old\n",
        "+new\n",
    );
    let mut policy = GatePolicy::default();
    policy.exclude_globs.push("vendor/**".to_string());

    let m1 = build_manifest(&ManifestBuildInput {
        base_sha: "base",
        head_sha: "head",
        range_base_sha: "base",
        round: 1,
        diff_text: diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let m2 = build_manifest(&ManifestBuildInput {
        base_sha: "base",
        head_sha: "head",
        range_base_sha: "base",
        round: 1,
        diff_text: diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });

    assert_eq!(m1.schema, MANIFEST_SCHEMA);
    assert_eq!(m1.canonical_sha256(), m2.canonical_sha256());
    assert_eq!(m1.diff_sha256, m2.diff_sha256);
    assert_eq!(m1.policy_sha256, m2.policy_sha256);

    assert_eq!(
        m1.item_by_path("Cargo.lock").expect("lockfile").disposition,
        ItemDisposition::Excluded(ExcludeReason::Lockfile)
    );
    assert_eq!(
        m1.item_by_path("dist/bundle.min.js")
            .expect("generated")
            .disposition,
        ItemDisposition::Excluded(ExcludeReason::Generated)
    );
    assert_eq!(
        m1.item_by_path("assets/icon.png")
            .expect("binary")
            .disposition,
        ItemDisposition::Excluded(ExcludeReason::Binary)
    );
    let env_item = m1.item_by_path(".env.local").expect("secret");
    assert_eq!(
        env_item.disposition,
        ItemDisposition::Excluded(ExcludeReason::SecretPath)
    );
    assert!(env_item.hunks.is_empty());
    assert_eq!(env_item.added, 1);

    let serialized_manifest = serde_json::to_string(&m1).expect("serialize manifest");
    assert!(!serialized_manifest.contains("SUPER_SECRET_TOKEN"));
    assert!(!serialized_manifest.contains("never_serialize_this"));

    let secret_finding = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Security,
        path: Some(".env.local".to_string()),
        line: Some(1),
        side: Side::New,
        snippet: None,
        class: None,
        message: "cannot ground into secret path".to_string(),
    };
    assert_eq!(
        verify_finding_position(&m1, &secret_finding),
        PositionOutcome::Ungrounded {
            reason: "secret_path".to_string()
        }
    );
    let parsed_all = parse_unified_diff(diff);
    let env_file_diff = parsed_all
        .iter()
        .find(|f| f.target_path() == Some(".env.local"))
        .expect("env file diff");
    assert_eq!(
        verify_finding_in_file_diff(env_file_diff, &secret_finding),
        PositionOutcome::Ungrounded {
            reason: "secret_path".to_string()
        }
    );

    assert_eq!(
        m1.item_by_path("vendor/lib.rs")
            .expect("policy glob")
            .disposition,
        ItemDisposition::Excluded(ExcludeReason::PolicyGlob("vendor/**".to_string()))
    );
    assert_eq!(
        m1.item_by_path("vendor/lib_test.rs")
            .expect("always reviewable test")
            .disposition,
        ItemDisposition::Reviewable
    );

    let expected_extra = vec!["Cargo.lock".to_string(), "src/missing.rs".to_string()];
    let mismatched = build_manifest(&ManifestBuildInput {
        base_sha: "base",
        head_sha: "head",
        range_base_sha: "base",
        round: 1,
        diff_text: diff,
        expected_paths: Some(&expected_extra),
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    assert_eq!(mismatched.integrity, DiffIntegrity::CountMismatch);

    let truncated_after_plus_header = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
    );
    assert!(detect_truncated_diff(truncated_after_plus_header));

    let valid_edge_diff = concat!(
        "diff --git a/empty.txt b/empty.txt\r\n",
        "new file mode 100644\r\n",
        "index 0000000..e69de29\r\n",
        "diff --git a/old_name.rs b/new_name.rs\r\n",
        "similarity index 100%\r\n",
        "rename from old_name.rs\r\n",
        "rename to new_name.rs\r\n",
        "diff --git a/src/no_nl.rs b/src/no_nl.rs\r\n",
        "--- a/src/no_nl.rs\r\n",
        "+++ b/src/no_nl.rs\r\n",
        "@@ -1,2 +1,2 @@\r\n",
        " line1\r\n",
        "-old\r\n",
        "\\ No newline at end of file\r\n",
        "+new\r\n",
        "\\ No newline at end of file\r\n",
    );
    assert!(!detect_truncated_diff(valid_edge_diff));
}

#[test]
fn position_grounding_rigor_multiline_old_side_and_anti_bypass() {
    let diff = concat!(
        "diff --git a/src/lib.rs b/src/lib.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/lib.rs\n",
        "+++ b/src/lib.rs\n",
        "@@ -10,5 +10,7 @@\n",
        " fn compute(x: i32) -> i32 {\n",
        "-    let legacy = check_guard(x);\n",
        "-\n",
        "-    legacy + 1\n",
        "+    let modern = x * 2;\n",
        "+\n",
        "+    let adjusted = modern + 1;\n",
        "+    let duplicate_stmt = x + 1;\n",
        "+    let duplicate_stmt = x + 1;\n",
        " }\n",
    );
    let manifest = build_sample_manifest(diff, "head111", 1);
    let parsed_diffs = parse_unified_diff(diff);
    let file_diff = &parsed_diffs[0];

    let old_ok = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/lib.rs".to_string()),
        line: Some(11),
        side: Side::Old,
        snippet: Some("let   legacy  = check_guard(x);".to_string()),
        class: None,
        message: "removed guard".to_string(),
    };
    assert_eq!(
        verify_finding_position(&manifest, &old_ok),
        PositionOutcome::InFile {
            path: "src/lib.rs".to_string(),
            line: Some(11),
        }
    );
    assert_eq!(
        verify_finding_in_file_diff(file_diff, &old_ok),
        PositionOutcome::InFile {
            path: "src/lib.rs".to_string(),
            line: Some(11),
        }
    );

    let old_multiline_blank = Finding {
        snippet: Some("let legacy = check_guard(x);\n\nlegacy + 1".to_string()),
        ..old_ok.clone()
    };
    assert!(verify_finding_position(&manifest, &old_multiline_blank).is_grounded());

    let old_short_bypass = Finding {
        snippet: Some("1".to_string()),
        ..old_ok.clone()
    };
    assert_eq!(
        verify_finding_position(&manifest, &old_short_bypass),
        PositionOutcome::Ungrounded {
            reason: "old_side_snippet_not_found".to_string(),
        }
    );

    let new_multiline_in_hunk = Finding {
        severity: Severity::Major,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/lib.rs".to_string()),
        line: Some(11),
        side: Side::New,
        snippet: Some("let modern = x * 2;\n\nlet adjusted = modern + 1;".to_string()),
        class: None,
        message: "multi-line snippet spanning blank line".to_string(),
    };
    assert_eq!(
        verify_finding_position(&manifest, &new_multiline_in_hunk),
        PositionOutcome::InHunk {
            path: "src/lib.rs".to_string(),
            line: 11,
        }
    );

    let new_short_bypass = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/lib.rs".to_string()),
        line: Some(999),
        side: Side::New,
        snippet: Some("1".to_string()),
        class: None,
        message: "short substring must not relocate".to_string(),
    };
    assert_eq!(
        verify_finding_position(&manifest, &new_short_bypass),
        PositionOutcome::Ungrounded {
            reason: "line_outside_hunk".to_string(),
        }
    );

    let new_relocated_near = Finding {
        severity: Severity::Major,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/lib.rs".to_string()),
        line: Some(20),
        side: Side::New,
        snippet: Some("let modern = x * 2;".to_string()),
        class: None,
        message: "unique snippet within bounded distance".to_string(),
    };
    assert_eq!(
        verify_finding_position(&manifest, &new_relocated_near),
        PositionOutcome::Relocated {
            path: "src/lib.rs".to_string(),
            line: 11,
        }
    );

    let new_relocated_too_far = Finding {
        line: Some(100),
        ..new_relocated_near
    };
    assert_eq!(
        verify_finding_position(&manifest, &new_relocated_too_far),
        PositionOutcome::Ungrounded {
            reason: "line_outside_hunk".to_string(),
        }
    );

    let new_ambiguous = Finding {
        severity: Severity::Major,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/lib.rs".to_string()),
        line: Some(20),
        side: Side::New,
        snippet: Some("let duplicate_stmt = x + 1;".to_string()),
        class: None,
        message: "ambiguous duplicate snippet must not relocate".to_string(),
    };
    assert_eq!(
        verify_finding_position(&manifest, &new_ambiguous),
        PositionOutcome::Ungrounded {
            reason: "line_outside_hunk".to_string(),
        }
    );
}

#[test]
fn rounds_fold_enforces_invariants_i1_through_i5_and_manifest_refresh() {
    let mut events = vec![
        GateEvent::ManifestBuilt {
            head_sha: "h1".to_string(),
            round: 1,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
        GateEvent::HeadUpdated {
            new_head_sha: "h1b".to_string(),
            touched_paths: vec!["src/a.rs".to_string()],
        },
    ];
    let after_push = fold_rounds(&events).expect("head push during reviewing");
    assert_eq!(after_push.stage, RoundStage::Reviewing);

    let skip_manifest_accept = apply_round_event(
        &after_push,
        &GateEvent::SubmissionJudged {
            head_sha: "h1b".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
    );
    assert!(matches!(
        skip_manifest_accept,
        Err(RoundFoldError::InvariantViolation(_))
    ));

    let stale_rc_accept = apply_round_event(
        &after_push,
        &GateEvent::SubmissionJudged {
            head_sha: "h1".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
    );
    assert!(matches!(
        stale_rc_accept,
        Err(RoundFoldError::InvariantViolation(_))
    ));

    let premature_human_merge = apply_round_event(
        &after_push,
        &GateEvent::HumanDecision {
            actor: "human".to_string(),
            record_ref: "dec-0".to_string(),
            action: HumanAction::ApproveAndMerge,
            target_finding_id: None,
        },
    );
    assert!(matches!(
        premature_human_merge,
        Err(RoundFoldError::InvalidTransition {
            stage: RoundStage::Reviewing,
            event: "human_approve_and_merge"
        })
    ));

    events.push(GateEvent::SubmissionJudged {
        head_sha: "h1".to_string(),
        verdict: Verdict::Approve,
        decision: GateDecision::Reject,
        coverage_terminal: CoverageTerminal::Failed,
        findings: Vec::new(),
        resolved_finding_ids: Vec::new(),
    });
    events.push(GateEvent::ManifestBuilt {
        head_sha: "h1b".to_string(),
        round: 1,
        reviewable_paths: vec!["src/a.rs".to_string()],
        hunks_by_path: BTreeMap::new(),
        auto_rereview: false,
    });
    events.push(GateEvent::SubmissionJudged {
        head_sha: "h1b".to_string(),
        verdict: Verdict::Approve,
        decision: GateDecision::Reject,
        coverage_terminal: CoverageTerminal::Failed,
        findings: Vec::new(),
        resolved_finding_ids: Vec::new(),
    });

    let after_two_rejects = fold_rounds(&events).expect("two rejections + manifest refresh in r1");
    assert_eq!(after_two_rejects.round, 1);
    assert_eq!(after_two_rejects.opened_rounds, 1);
    assert_eq!(after_two_rejects.rejections_in_round, 2);
    assert_eq!(after_two_rejects.manifest_head_sha.as_deref(), Some("h1b"));
    assert!(after_two_rejects.check_invariants().is_empty());

    let third_reject = apply_round_event(
        &after_two_rejects,
        &GateEvent::SubmissionJudged {
            head_sha: "h1b".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Reject,
            coverage_terminal: CoverageTerminal::Failed,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("third rejection escalates to NeedsHuman");
    assert_eq!(third_reject.stage, RoundStage::NeedsHuman);
    assert_eq!(
        third_reject.last_coverage_terminal,
        Some(CoverageTerminal::Failed)
    );
    assert!(third_reject.check_invariants().is_empty());

    let partial_approve_err = apply_round_event(
        &after_two_rejects,
        &GateEvent::SubmissionJudged {
            head_sha: "h1b".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Partial,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
    );
    assert!(matches!(
        partial_approve_err,
        Err(RoundFoldError::InvariantViolation(_))
    ));

    events.push(GateEvent::SubmissionJudged {
        head_sha: "h1b".to_string(),
        verdict: Verdict::Approve,
        decision: GateDecision::Accept,
        coverage_terminal: CoverageTerminal::Complete,
        findings: Vec::new(),
        resolved_finding_ids: Vec::new(),
    });
    events.push(GateEvent::HeadUpdated {
        new_head_sha: "h2".to_string(),
        touched_paths: vec!["src/a.rs".to_string()],
    });
    let stale_state = fold_rounds(&events).expect("head update invalidates Accepted to Stale");
    assert_eq!(stale_state.stage, RoundStage::Stale);
    assert_eq!(stale_state.accepted_head_sha, None);
    assert!(stale_state.check_invariants().is_empty());

    let rollback_head_in_stale = apply_round_event(
        &stale_state,
        &GateEvent::ManifestBuilt {
            head_sha: "h1b".to_string(),
            round: 2,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: true,
        },
    );
    assert!(matches!(
        rollback_head_in_stale,
        Err(RoundFoldError::InvalidTransition {
            stage: RoundStage::Stale,
            event: "manifest_built_head_mismatch"
        })
    ));

    let wrong_round_manifest = apply_round_event(
        &stale_state,
        &GateEvent::ManifestBuilt {
            head_sha: "h2".to_string(),
            round: 3,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: true,
        },
    );
    assert!(matches!(
        wrong_round_manifest,
        Err(RoundFoldError::InvalidTransition {
            stage: RoundStage::Stale,
            event: "manifest_built_round_mismatch"
        })
    ));

    events.push(GateEvent::ManifestBuilt {
        head_sha: "h2".to_string(),
        round: 2,
        reviewable_paths: vec!["src/a.rs".to_string()],
        hunks_by_path: BTreeMap::new(),
        auto_rereview: true,
    });
    let r2_open_finding = FindingRecord {
        finding_id: "r2-blocker".to_string(),
        path: Some("src/a.rs".to_string()),
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        first_round: 2,
        age: FindingAge::NewSinceLastReview,
        corroborated_by: 0,
        state: FindingState::Open,
        outcome: None,
        closed_by: None,
        reason_sha256: None,
        repeats: 0,
    };
    let r2_reviewing = fold_rounds(&events).expect("round 2 reviewing");
    let r9_approve_with_open_err = apply_round_event(
        &r2_reviewing,
        &GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![r2_open_finding.clone()],
            resolved_finding_ids: Vec::new(),
        },
    );
    assert!(matches!(
        r9_approve_with_open_err,
        Err(RoundFoldError::InvariantViolation(_))
    ));

    events.push(GateEvent::SubmissionJudged {
        head_sha: "h2".to_string(),
        verdict: Verdict::RequestChanges,
        decision: GateDecision::Accept,
        coverage_terminal: CoverageTerminal::Complete,
        findings: vec![r2_open_finding],
        resolved_finding_ids: Vec::new(),
    });
    events.push(GateEvent::HeadUpdated {
        new_head_sha: "h3".to_string(),
        touched_paths: vec!["src/a.rs".to_string()],
    });
    let r2_revising_updated = fold_rounds(&events).expect("revising with updated head h3");
    let rollback_head_in_revising = apply_round_event(
        &r2_revising_updated,
        &GateEvent::ManifestBuilt {
            head_sha: "h2".to_string(),
            round: 3,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
    );
    assert!(matches!(
        rollback_head_in_revising,
        Err(RoundFoldError::InvalidTransition {
            stage: RoundStage::Revising,
            event: "manifest_built_head_mismatch"
        })
    ));

    events.push(GateEvent::ManifestBuilt {
        head_sha: "h3".to_string(),
        round: 3,
        reviewable_paths: vec!["src/a.rs".to_string()],
        hunks_by_path: BTreeMap::new(),
        auto_rereview: false,
    });
    let r3_reviewing = fold_rounds(&events).expect("round 3 reviewing with open r2-blocker");
    let r9_approve_unresolved_prior_err = apply_round_event(
        &r3_reviewing,
        &GateEvent::SubmissionJudged {
            head_sha: "h3".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
    );
    assert!(matches!(
        r9_approve_unresolved_prior_err,
        Err(RoundFoldError::InvariantViolation(_))
    ));

    let bad_i9_state = RoundState {
        closed_findings: vec![FindingRecord {
            finding_id: "bad-i9".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::NotWorthFixing),
            closed_by: None,
            reason_sha256: None,
            repeats: 0,
        }],
        ..RoundState::default()
    };
    assert!(
        bad_i9_state
            .check_invariants()
            .iter()
            .any(|v| v.starts_with("I9:"))
    );

    events.push(GateEvent::SubmissionJudged {
        head_sha: "h3".to_string(),
        verdict: Verdict::RequestChanges,
        decision: GateDecision::Accept,
        coverage_terminal: CoverageTerminal::Complete,
        findings: Vec::new(),
        resolved_finding_ids: Vec::new(),
    });

    let capped = fold_rounds(&events).expect("round 3 RequestChanges enters NeedsHuman");
    assert_eq!(capped.stage, RoundStage::NeedsHuman);
    assert_eq!(capped.terminal, Some(RoundTerminal::NeedsHuman));
    assert_eq!(capped.opened_rounds, MAX_REVIEW_ROUNDS);
    assert!(capped.cap_reached_needs_human);
    assert!(capped.check_invariants().is_empty());

    let non_human_exit = apply_round_event(
        &capped,
        &GateEvent::ManifestBuilt {
            head_sha: "h4".to_string(),
            round: 4,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: true,
        },
    );
    assert_eq!(
        non_human_exit,
        Err(RoundFoldError::NeedsHumanRequiresHumanDecision)
    );

    let merged = apply_round_event(
        &capped,
        &GateEvent::HumanDecision {
            actor: "human".to_string(),
            record_ref: "dec-01".to_string(),
            action: HumanAction::ApproveAndMerge,
            target_finding_id: None,
        },
    )
    .expect("human decision exits NeedsHuman");
    assert_eq!(merged.stage, RoundStage::Merged);
    assert_eq!(merged.terminal, Some(RoundTerminal::Merged));
    assert!(merged.check_invariants().is_empty());
}

#[test]
fn submission_json_policy_strict_fields_git_validators_and_fail_closed_text_fallback() {
    let json = serde_json::to_string(&reviewed_submission("head111", 1, &["./src//a.rs"]))
        .expect("serialize submission");
    let parsed = parse_submission_json(&json).expect("parse submission json");
    assert_eq!(parsed.coverage[0].path, "src/a.rs");

    assert!(parse_policy_json(r#"{"schema":1,"unknown_typo_field":true}"#).is_err());

    assert!(validate_git_ref("--upload-pack=evil", "ref").is_err());
    assert!(validate_git_ref("main..HEAD", "ref").is_err());
    assert!(validate_git_ref("HEAD:src/a.rs", "ref").is_err());
    assert!(validate_git_ref("main@{0}", "ref").is_err());
    assert!(validate_git_ref("abc123def", "ref").is_ok());

    assert!(validate_relative_policy_path("../outside.json").is_err());
    assert!(validate_relative_policy_path("/etc/passwd").is_err());
    assert!(validate_relative_policy_path("-flag").is_err());
    assert_eq!(
        validate_relative_policy_path("./.agent-flow/review-gate-policy.json").expect("valid path"),
        ".agent-flow/review-gate-policy.json"
    );

    let markdown_wrapped = concat!(
        "## **BLOCKING: 1 | MAJOR: 0 | MINOR: 1**\n",
        "- coverage: reviewed src/a.rs\n",
        "- coverage: skipped src/b.rs generated snapshot\n",
        "1. **[BLOCKING]** `src/a.rs:2` missing overflow check\n",
        "2. [MINOR] src/a.rs:3 rename local variable\n",
    );
    let parsed_md =
        text_fallback::parse_review_md_text(markdown_wrapped, sample_reviewer(), "head111", 1)
            .expect("parse markdown-decorated REVIEW.md text");
    assert_eq!(parsed_md.verdict, Verdict::RequestChanges);
    assert_eq!(parsed_md.coverage.len(), 2);
    assert_eq!(parsed_md.findings.len(), 2);
    assert_eq!(parsed_md.findings[0].severity, Severity::Blocking);
    assert_eq!(parsed_md.findings[0].path.as_deref(), Some("src/a.rs"));
    assert_eq!(parsed_md.findings[0].line, Some(2));
    assert_eq!(
        compute_finding_id(&parsed_md.findings[0]),
        compute_finding_id(&parsed_md.findings[0])
    );

    let coverage_only = "coverage: reviewed src/a.rs\nmalformed summary without verdict\n";
    let err = text_fallback::parse_review_md_text(coverage_only, sample_reviewer(), "head111", 1);
    assert!(matches!(err, Err(SubmissionParseError::InvalidFormat(_))));

    let clean_md = "BLOCKING: 0 | MAJOR: 0 | MINOR: 0\ncoverage: reviewed src/a.rs\n";
    let clean_parsed =
        text_fallback::parse_review_md_text(clean_md, sample_reviewer(), "head111", 1)
            .expect("zero-blocker summary allows Approve");
    assert_eq!(clean_parsed.verdict, Verdict::Approve);
}

#[test]
fn cli_manifest_and_judge_end_to_end_on_temp_git_repo() {
    let repo = TempRepo::new("cli-e2e");
    repo.write_file("src/lib.rs", "pub fn val() -> i32 {\n    1\n}\n");
    let base_sha = repo.commit_all("initial commit");

    repo.write_file(
        "src/lib.rs",
        "pub fn val() -> i32 {\n    let x = 2;\n    x\n}\n",
    );
    let head_sha = repo.commit_all("update val");

    let work = TempRepo::new("cli-e2e-artifacts");
    let bin = env!("CARGO_BIN_EXE_af-review-gate");

    let diff_file_flag_run = Command::new(bin)
        .args(["manifest", "--base", &base_sha, "--diff-file", "some.diff"])
        .output()
        .expect("run manifest with removed --diff-file");
    assert_eq!(diff_file_flag_run.status.code(), Some(2));

    let manifest_out = work.path.join("manifest.json");
    let manifest_run = Command::new(bin)
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &head_sha,
            "--round",
            "1",
            "--out",
            manifest_out.to_str().expect("manifest str"),
        ])
        .output()
        .expect("run af-review-gate manifest");
    assert_eq!(
        manifest_run.status.code(),
        Some(0),
        "manifest stderr: {}",
        String::from_utf8_lossy(&manifest_run.stderr)
    );

    let manifest_json = fs::read_to_string(&manifest_out).expect("read manifest json");
    let manifest: ReviewManifest =
        serde_json::from_str(&manifest_json).expect("deserialize manifest");
    assert_eq!(manifest.head_sha, head_sha);
    assert_eq!(manifest.integrity, DiffIntegrity::Complete);
    assert_eq!(manifest.reviewable_paths(), vec!["src/lib.rs"]);

    let good_sub_path = work.path.join("sub_good.json");
    let good_sub = reviewed_submission(&head_sha, 1, &["src/lib.rs"]);
    fs::write(
        &good_sub_path,
        serde_json::to_string_pretty(&good_sub).expect("serialize good sub"),
    )
    .expect("write good sub");

    let accept_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            manifest_out.to_str().expect("manifest str"),
            "--submission",
            good_sub_path.to_str().expect("good sub str"),
        ])
        .output()
        .expect("run judge accept");
    assert_eq!(accept_run.status.code(), Some(0));

    let bad_sub_path = work.path.join("sub_bad.json");
    let bad_sub = reviewed_submission(&head_sha, 1, &[]);
    fs::write(
        &bad_sub_path,
        serde_json::to_string_pretty(&bad_sub).expect("serialize bad sub"),
    )
    .expect("write bad sub");

    let reject_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            manifest_out.to_str().expect("manifest str"),
            "--submission",
            bad_sub_path.to_str().expect("bad sub str"),
        ])
        .output()
        .expect("run judge reject");
    assert_eq!(reject_run.status.code(), Some(1));

    let guard_flag_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            manifest_out.to_str().expect("manifest str"),
            "--submission",
            bad_sub_path.to_str().expect("bad sub str"),
            "--disable-coverage",
        ])
        .output()
        .expect("run judge with forbidden guard flag");
    assert_eq!(guard_flag_run.status.code(), Some(2));

    let r2_manifest_out = work.path.join("r2_manifest.json");
    let r2_manifest_run = Command::new(bin)
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &head_sha,
            "--round",
            "2",
            "--out",
            r2_manifest_out.to_str().expect("r2 manifest str"),
        ])
        .output()
        .expect("run r2 manifest");
    assert_eq!(r2_manifest_run.status.code(), Some(0));

    let missing_round_state_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            r2_manifest_out.to_str().expect("r2 manifest str"),
            "--submission",
            good_sub_path.to_str().expect("good sub str"),
        ])
        .output()
        .expect("run judge round 2 without round-state");
    assert_eq!(missing_round_state_run.status.code(), Some(2));

    let blank_rs_path = work.path.join("blank_round_state.json");
    fs::write(
        &blank_rs_path,
        serde_json::to_string_pretty(&RoundState::default()).expect("serialize blank round state"),
    )
    .expect("write blank round state");
    let blank_round_state_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            r2_manifest_out.to_str().expect("r2 manifest str"),
            "--submission",
            good_sub_path.to_str().expect("good sub str"),
            "--round-state",
            blank_rs_path.to_str().expect("blank rs str"),
        ])
        .output()
        .expect("run judge round 2 with blank round-state");
    assert_eq!(blank_round_state_run.status.code(), Some(2));

    let wrong_head_rs_path = work.path.join("wrong_head_round_state.json");
    let wrong_head_rs = RoundState {
        stage: RoundStage::Reviewing,
        round: 2,
        opened_rounds: 2,
        current_head_sha: Some("other_sha".to_string()),
        manifest_head_sha: Some("other_sha".to_string()),
        ..RoundState::default()
    };
    fs::write(
        &wrong_head_rs_path,
        serde_json::to_string_pretty(&wrong_head_rs).expect("serialize wrong head rs"),
    )
    .expect("write wrong head rs");
    let wrong_head_rs_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            r2_manifest_out.to_str().expect("r2 manifest str"),
            "--submission",
            good_sub_path.to_str().expect("good sub str"),
            "--round-state",
            wrong_head_rs_path.to_str().expect("wrong head rs str"),
        ])
        .output()
        .expect("run judge round 2 with mismatched head round-state");
    assert_eq!(wrong_head_rs_run.status.code(), Some(2));

    let closed_r2_rs_path = work.path.join("closed_r2_round_state.json");
    let closed_r2_rs = RoundState {
        stage: RoundStage::Closed,
        round: 2,
        opened_rounds: 2,
        current_head_sha: Some(head_sha.clone()),
        manifest_head_sha: Some(head_sha.clone()),
        terminal: Some(RoundTerminal::Closed),
        ..RoundState::default()
    };
    fs::write(
        &closed_r2_rs_path,
        serde_json::to_string_pretty(&closed_r2_rs).expect("serialize closed r2 rs"),
    )
    .expect("write closed r2 rs");
    let closed_r2_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            r2_manifest_out.to_str().expect("r2 manifest str"),
            "--submission",
            good_sub_path.to_str().expect("good sub str"),
            "--round-state",
            closed_r2_rs_path.to_str().expect("closed r2 rs str"),
        ])
        .output()
        .expect("run judge round 2 with terminal closed round-state");
    assert_eq!(closed_r2_run.status.code(), Some(2));

    let valid_r2_rs_path = work.path.join("valid_r2_round_state.json");
    let valid_r2_rs = RoundState {
        stage: RoundStage::Reviewing,
        round: 2,
        opened_rounds: 2,
        current_head_sha: Some(head_sha.clone()),
        manifest_head_sha: Some(head_sha.clone()),
        ..RoundState::default()
    };
    fs::write(
        &valid_r2_rs_path,
        serde_json::to_string_pretty(&valid_r2_rs).expect("serialize valid r2 rs"),
    )
    .expect("write valid r2 rs");
    let r2_sub_path = work.path.join("sub_r2_good.json");
    let r2_sub = reviewed_submission(&head_sha, 2, &["src/lib.rs"]);
    fs::write(
        &r2_sub_path,
        serde_json::to_string_pretty(&r2_sub).expect("serialize r2 sub"),
    )
    .expect("write r2 sub");
    let valid_r2_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            r2_manifest_out.to_str().expect("r2 manifest str"),
            "--submission",
            r2_sub_path.to_str().expect("r2 sub str"),
            "--round-state",
            valid_r2_rs_path.to_str().expect("valid r2 rs str"),
        ])
        .output()
        .expect("run judge round 2 with valid round-state");
    assert_eq!(valid_r2_run.status.code(), Some(0));

    repo.write_file("REVIEW.md", "# Policy\nupdated\n");
    let policy_head_sha = repo.commit_all("touch REVIEW.md");
    let policy_manifest_out = work.path.join("policy_manifest.json");
    let policy_manifest_run = Command::new(bin)
        .args([
            "manifest",
            "--repo-root",
            repo.path.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &policy_head_sha,
            "--out",
            policy_manifest_out.to_str().expect("policy manifest str"),
        ])
        .output()
        .expect("run policy manifest");
    assert_eq!(policy_manifest_run.status.code(), Some(0));

    let policy_sub_path = work.path.join("sub_policy.json");
    let policy_sub = reviewed_submission(&policy_head_sha, 1, &["src/lib.rs", "REVIEW.md"]);
    fs::write(
        &policy_sub_path,
        serde_json::to_string_pretty(&policy_sub).expect("serialize policy sub"),
    )
    .expect("write policy sub");

    let needs_human_run = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            policy_manifest_out.to_str().expect("policy manifest str"),
            "--submission",
            policy_sub_path.to_str().expect("policy sub str"),
        ])
        .output()
        .expect("run judge needs human");
    assert_eq!(needs_human_run.status.code(), Some(3));
}

#[test]
fn t12_repeat_finding_suppressed_and_fixed_reopened_disable_to_fail() {
    let r2_diff = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "index 2222222..3333333 100644\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn alpha() -> i32 {\n",
        "+    let checked = 1;\n",
        "     1\n",
    );
    let r3_diff = concat!(
        "diff --git a/src/b.rs b/src/b.rs\n",
        "index 3333333..4444444 100644\n",
        "--- a/src/b.rs\n",
        "+++ b/src/b.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn beta() -> i32 {\n",
        "+    let value = 2;\n",
        "     2\n",
    );
    let policy = GatePolicy::default();
    let manifest_r2 = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head222",
        range_base_sha: "head111",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let manifest_r3 = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head333",
        range_base_sha: "head222",
        round: 3,
        diff_text: r3_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });

    let repeated_finding = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("let checked = 1;".to_string()),
        class: Some("design-choice".to_string()),
        message: "re-raised intentional finding".to_string(),
    };
    let repeated_id = compute_finding_id(&repeated_finding);

    let initial_r2_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("head222".to_string()),
        manifest_head_sha: Some("head222".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["head111".to_string()],
        closed_findings: vec![FindingRecord {
            finding_id: repeated_id.clone(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::Intentional),
            closed_by: Some(FindingCloser::ReviewerAccepted { round: 1 }),
            reason_sha256: Some("sha256-intentional".to_string()),
            repeats: 0,
        }],
        ..RoundState::default()
    };

    let mut sub_r2 = reviewed_submission("head222", 2, &["src/a.rs"]);
    sub_r2.verdict = Verdict::RequestChanges;
    sub_r2.findings.push(repeated_finding.clone());
    let sub_r3 = reviewed_submission("head333", 3, &["src/b.rs"]);

    let r2_enabled = judge(
        &manifest_r2,
        &sub_r2,
        &initial_r2_state,
        &GateGuards::default(),
    );
    assert_eq!(r2_enabled.decision, GateDecision::Accept);
    assert_eq!(r2_enabled.repeat_findings, vec![0usize]);
    assert!(
        r2_enabled
            .findings
            .iter()
            .all(|f| f.state == FindingState::Closed)
    );
    let r2_closed_rec = r2_enabled
        .findings
        .iter()
        .find(|f| f.finding_id == repeated_id)
        .expect("closed finding with incremented repeat count");
    assert_eq!(r2_closed_rec.repeats, 1);

    let after_r2_enabled = apply_round_event(
        &initial_r2_state,
        &GateEvent::SubmissionJudged {
            head_sha: "head222".to_string(),
            verdict: Verdict::RequestChanges,
            decision: r2_enabled.decision,
            coverage_terminal: r2_enabled.coverage.terminal,
            findings: r2_enabled.findings.clone(),
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("fold enabled r2");
    assert!(after_r2_enabled.open_findings.is_empty());
    assert_eq!(after_r2_enabled.closed_findings.len(), 1);
    assert_eq!(after_r2_enabled.closed_findings[0].repeats, 1);

    let after_r2_push = apply_round_event(
        &after_r2_enabled,
        &GateEvent::HeadUpdated {
            new_head_sha: "head333".to_string(),
            touched_paths: vec!["src/b.rs".to_string()],
        },
    )
    .expect("head updated for r3");
    let r3_state_enabled = apply_round_event(
        &after_r2_push,
        &GateEvent::ManifestBuilt {
            head_sha: "head333".to_string(),
            round: 3,
            reviewable_paths: vec!["src/b.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
    )
    .expect("manifest built for r3");

    let r3_enabled = judge(
        &manifest_r3,
        &sub_r3,
        &r3_state_enabled,
        &GateGuards::default(),
    );
    assert_eq!(r3_enabled.decision, GateDecision::Accept);
    assert!(
        r3_enabled
            .findings
            .iter()
            .all(|f| f.state == FindingState::Closed)
    );

    let disabled_guards = GateGuards {
        check_repeat_findings: false,
        ..GateGuards::default()
    };
    let r2_disabled = judge(&manifest_r2, &sub_r2, &initial_r2_state, &disabled_guards);
    assert_eq!(r2_disabled.decision, GateDecision::Accept);
    assert!(r2_disabled.repeat_findings.is_empty());
    assert_eq!(
        r2_disabled
            .findings
            .iter()
            .filter(|f| f.state == FindingState::Open)
            .count(),
        1
    );

    let after_r2_disabled = apply_round_event(
        &initial_r2_state,
        &GateEvent::SubmissionJudged {
            head_sha: "head222".to_string(),
            verdict: Verdict::RequestChanges,
            decision: r2_disabled.decision,
            coverage_terminal: r2_disabled.coverage.terminal,
            findings: r2_disabled.findings.clone(),
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("fold disabled r2");
    assert_eq!(after_r2_disabled.open_findings.len(), 1);

    let after_r2_disabled_push = apply_round_event(
        &after_r2_disabled,
        &GateEvent::HeadUpdated {
            new_head_sha: "head333".to_string(),
            touched_paths: vec!["src/b.rs".to_string()],
        },
    )
    .expect("disabled head updated for r3");
    let r3_state_disabled = apply_round_event(
        &after_r2_disabled_push,
        &GateEvent::ManifestBuilt {
            head_sha: "head333".to_string(),
            round: 3,
            reviewable_paths: vec!["src/b.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
    )
    .expect("disabled manifest built for r3");

    let r3_disabled = judge(&manifest_r3, &sub_r3, &r3_state_disabled, &disabled_guards);
    assert_eq!(r3_disabled.decision, GateDecision::Reject);
    assert!(r3_disabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::UnresolvedFinding { finding_ids } if finding_ids == &vec![repeated_id.clone()]
        )
    }));

    let fixed_r2_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("head222".to_string()),
        manifest_head_sha: Some("head222".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["head111".to_string()],
        closed_findings: vec![FindingRecord {
            finding_id: repeated_id.clone(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::Fixed),
            closed_by: Some(FindingCloser::Diff {
                head: "head111".to_string(),
            }),
            reason_sha256: None,
            repeats: 0,
        }],
        ..RoundState::default()
    };
    let reopen_report = judge(
        &manifest_r2,
        &sub_r2,
        &fixed_r2_state,
        &GateGuards::default(),
    );
    assert_eq!(reopen_report.decision, GateDecision::Accept);
    assert!(reopen_report.repeat_findings.is_empty());
    assert_eq!(reopen_report.reopened_findings, vec![repeated_id.clone()]);
    let reopened = reopen_report
        .findings
        .iter()
        .find(|f| f.finding_id == repeated_id)
        .expect("reopened fixed finding");
    assert_eq!(reopened.state, FindingState::Open);
    assert_eq!(reopened.first_round, 1);
    assert_eq!(reopened.outcome, None);
    assert_eq!(reopened.closed_by, None);
    assert_eq!(reopened.repeats, 1);
}

#[test]
fn t13_non_defect_blocking_finding_disable_to_fail() {
    let manifest = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let mut sub = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
    sub.verdict = Verdict::RequestChanges;
    sub.findings.push(Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Style,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("let checked = 1;".to_string()),
        class: Some("naming".to_string()),
        message: "prefer snake_case formatting".to_string(),
    });
    assert!(is_non_defect_blocking(&sub.findings[0]));

    let r1_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("head111".to_string()),
        manifest_head_sha: Some("head111".to_string()),
        round: 1,
        opened_rounds: 1,
        ..RoundState::default()
    };

    let enabled = judge(&manifest, &sub, &r1_state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(r, GateReason::NonDefectBlocking { indices } if indices == &vec![0usize])
    }));

    let disabled_guards = GateGuards {
        check_non_defect_blocking: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &sub, &r1_state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);

    let after_disabled = apply_round_event(
        &r1_state,
        &GateEvent::SubmissionJudged {
            head_sha: "head111".to_string(),
            verdict: Verdict::RequestChanges,
            decision: disabled.decision,
            coverage_terminal: disabled.coverage.terminal,
            findings: disabled.findings.clone(),
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("disabled R14 opens revising round");
    assert_eq!(after_disabled.stage, RoundStage::Revising);

    for (kind, severity, should_reject) in [
        (FindingKind::Diagnostic, Severity::Major, true),
        (FindingKind::Cleanup, Severity::Blocking, true),
        (FindingKind::Style, Severity::Minor, false),
        (FindingKind::Defect, Severity::Blocking, false),
    ] {
        let mut variant_sub = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
        variant_sub.verdict = Verdict::RequestChanges;
        variant_sub.findings.push(Finding {
            severity,
            kind,
            lens: Lens::Bug,
            path: Some("src/a.rs".to_string()),
            line: Some(2),
            side: Side::New,
            snippet: Some("let checked = 1;".to_string()),
            class: None,
            message: "kind severity matrix check".to_string(),
        });
        let report = judge(&manifest, &variant_sub, &r1_state, &GateGuards::default());
        if should_reject {
            assert_eq!(report.decision, GateDecision::Reject);
            assert!(
                report
                    .reasons
                    .iter()
                    .any(|r| matches!(r, GateReason::NonDefectBlocking { .. }))
            );
        } else {
            assert_eq!(report.decision, GateDecision::Accept);
        }
    }
}

#[test]
fn t14_author_self_close_non_fixed_blocking_disable_to_fail() {
    let r2_diff = concat!(
        "diff --git a/src/b.rs b/src/b.rs\n",
        "index 3333333..5555555 100644\n",
        "--- a/src/b.rs\n",
        "+++ b/src/b.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn beta() -> i32 {\n",
        "+    let untouched_a = 9;\n",
        "     2\n",
    );
    let policy = GatePolicy::default();
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head222",
        range_base_sha: "head111",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });

    let state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("head222".to_string()),
        manifest_head_sha: Some("head222".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["head111".to_string()],
        open_findings: vec![FindingRecord {
            finding_id: "f-blocking-r1".to_string(),
            path: Some("src/a.rs".to_string()),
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
        }],
        ..RoundState::default()
    };

    let mut sub = reviewed_submission("head222", 2, &["src/b.rs"]);
    sub.verdict = Verdict::Approve;
    sub.responses.push(FindingResponse {
        finding_id: "f-blocking-r1".to_string(),
        accepted: false,
        outcome: Some(FindingOutcome::NotWorthFixing),
        reason_sha256: Some("sha256-author-only".to_string()),
    });

    let enabled = judge(&manifest, &sub, &state, &GateGuards::default());
    assert_eq!(enabled.decision, GateDecision::Reject);
    assert_eq!(
        enabled.author_self_close_blocked,
        vec!["f-blocking-r1".to_string()]
    );
    let enabled_rec = enabled
        .findings
        .iter()
        .find(|f| f.finding_id == "f-blocking-r1")
        .expect("blocking finding record");
    assert_eq!(enabled_rec.state, FindingState::Open);
    assert_eq!(enabled_rec.closed_by, None);
    assert!(enabled.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::UnresolvedFinding { finding_ids }
                if finding_ids == &vec!["f-blocking-r1".to_string()]
        )
    }));

    let disabled_guards = GateGuards {
        check_author_self_close: false,
        ..GateGuards::default()
    };
    let disabled = judge(&manifest, &sub, &state, &disabled_guards);
    assert_eq!(disabled.decision, GateDecision::Accept);
    let disabled_rec = disabled
        .findings
        .iter()
        .find(|f| f.finding_id == "f-blocking-r1")
        .expect("closed blocking finding when R15 disabled");
    assert_eq!(disabled_rec.state, FindingState::Closed);
    assert_eq!(disabled_rec.outcome, Some(FindingOutcome::NotWorthFixing));
    assert_eq!(disabled_rec.closed_by, Some(FindingCloser::Author));

    let forged_closed_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("head222".to_string()),
        manifest_head_sha: Some("head222".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["head111".to_string()],
        closed_findings: vec![FindingRecord {
            finding_id: "f-forged-closed".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Major,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::NotWorthFixing),
            closed_by: Some(FindingCloser::Author),
            reason_sha256: Some("sha256-forged".to_string()),
            repeats: 0,
        }],
        ..RoundState::default()
    };
    let clean_approve = reviewed_submission("head222", 2, &["src/b.rs"]);
    let forged_enabled = judge(
        &manifest,
        &clean_approve,
        &forged_closed_state,
        &GateGuards::default(),
    );
    assert_eq!(forged_enabled.decision, GateDecision::Reject);
    assert_eq!(forged_enabled.findings[0].state, FindingState::Open);
    let forged_disabled = judge(
        &manifest,
        &clean_approve,
        &forged_closed_state,
        &disabled_guards,
    );
    assert_eq!(forged_disabled.decision, GateDecision::Accept);
    assert_eq!(forged_disabled.findings[0].state, FindingState::Closed);

    let minor_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("head222".to_string()),
        manifest_head_sha: Some("head222".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["head111".to_string()],
        open_findings: vec![
            FindingRecord {
                finding_id: "f-minor-bug".to_string(),
                path: Some("src/a.rs".to_string()),
                severity: Severity::Minor,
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
            },
            FindingRecord {
                finding_id: "f-minor-sec".to_string(),
                path: Some("src/a.rs".to_string()),
                severity: Severity::Minor,
                kind: FindingKind::Defect,
                lens: Lens::Security,
                first_round: 1,
                age: FindingAge::NewSinceLastReview,
                corroborated_by: 0,
                state: FindingState::Open,
                outcome: None,
                closed_by: None,
                reason_sha256: None,
                repeats: 0,
            },
        ],
        ..RoundState::default()
    };
    let mut minor_sub = reviewed_submission("head222", 2, &["src/b.rs"]);
    minor_sub.responses.push(FindingResponse {
        finding_id: "f-minor-bug".to_string(),
        accepted: false,
        outcome: Some(FindingOutcome::NotWorthFixing),
        reason_sha256: Some("sha256-minor-ok".to_string()),
    });
    minor_sub.responses.push(FindingResponse {
        finding_id: "f-minor-sec".to_string(),
        accepted: false,
        outcome: Some(FindingOutcome::NotWorthFixing),
        reason_sha256: Some("sha256-sec-blocked".to_string()),
    });
    let minor_report = judge(&manifest, &minor_sub, &minor_state, &GateGuards::default());
    assert_eq!(minor_report.decision, GateDecision::Reject);
    let minor_bug = minor_report
        .findings
        .iter()
        .find(|f| f.finding_id == "f-minor-bug")
        .expect("minor bug record");
    assert_eq!(minor_bug.state, FindingState::Closed);
    assert_eq!(minor_bug.closed_by, Some(FindingCloser::Author));
    let minor_sec = minor_report
        .findings
        .iter()
        .find(|f| f.finding_id == "f-minor-sec")
        .expect("minor security record");
    assert_eq!(minor_sec.state, FindingState::Open);
}

#[test]
fn position_rename_from_secret_path_rejected_in_file_diff() {
    let rename_secret_diff = concat!(
        "diff --git a/.env b/config/settings.txt\n",
        "similarity index 80%\n",
        "rename from .env\n",
        "rename to config/settings.txt\n",
        "--- a/.env\n",
        "+++ b/config/settings.txt\n",
        "@@ -1 +1,2 @@\n",
        " APP_MODE=prod\n",
        "+EXTRA_SETTING=1\n",
    );
    let parsed = parse_unified_diff(rename_secret_diff);
    assert_eq!(parsed.len(), 1);
    let file_diff = &parsed[0];
    assert_eq!(file_diff.old_path.as_deref(), Some(".env"));
    assert_eq!(file_diff.new_path.as_deref(), Some("config/settings.txt"));

    let finding = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Security,
        path: Some("config/settings.txt".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("EXTRA_SETTING=1".to_string()),
        class: Some("secret-rename".to_string()),
        message: "finding targeting renamed secret file".to_string(),
    };
    assert_eq!(
        verify_finding_in_file_diff(file_diff, &finding),
        PositionOutcome::Ungrounded {
            reason: "secret_path".to_string(),
        }
    );

    let manifest = build_sample_manifest(rename_secret_diff, "head111", 1);
    assert_eq!(
        verify_finding_position(&manifest, &finding),
        PositionOutcome::Ungrounded {
            reason: "secret_path".to_string(),
        }
    );
}

#[test]
fn corroborated_by_dual_reviewer_overlap_and_non_overlap() {
    let reviewer_a = ReviewerRef {
        provider: "provider-a".to_string(),
        model: "model-a".to_string(),
        session: "sess-a".to_string(),
    };
    let reviewer_b = ReviewerRef {
        provider: "provider-b".to_string(),
        model: "model-b".to_string(),
        session: "sess-b".to_string(),
    };

    let f_a_overlap = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("./src//a.rs".to_string()),
        line: Some(10),
        side: Side::New,
        snippet: Some("let x = foo();\nlet y = bar(x);\nlet z = baz(y);".to_string()),
        class: Some("null-check".to_string()),
        message: "unchecked return in multiline block".to_string(),
    };
    assert_eq!(finding_line_span(&f_a_overlap), Some(LineSpan::new(10, 12)));

    let f_a_solo = Finding {
        severity: Severity::Major,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/b.rs".to_string()),
        line: Some(40),
        side: Side::New,
        snippet: Some("let solo = 1;".to_string()),
        class: Some("bounds".to_string()),
        message: "single reviewer finding".to_string(),
    };

    let f_a_old_side = Finding {
        severity: Severity::Major,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(10),
        side: Side::Old,
        snippet: Some("removed_guard();".to_string()),
        class: Some("removed-guard".to_string()),
        message: "old side finding must not match new side".to_string(),
    };

    let f_b_overlap = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(12),
        side: Side::New,
        snippet: Some("let z = baz(y);".to_string()),
        class: Some("null-check".to_string()),
        message: "same bug spotted by reviewer B".to_string(),
    };

    let f_b_non_overlap = Finding {
        severity: Severity::Major,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(14),
        side: Side::New,
        snippet: Some("let far = 2;".to_string()),
        class: Some("other".to_string()),
        message: "non-overlapping line on same file".to_string(),
    };

    let sub_a = ReviewSubmission {
        reviewer: reviewer_a.clone(),
        head_sha: "head111".to_string(),
        round: 1,
        verdict: Verdict::RequestChanges,
        coverage: Vec::new(),
        findings: vec![f_a_overlap.clone(), f_a_solo.clone(), f_a_old_side.clone()],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-a".to_string(),
    };
    let sub_b = ReviewSubmission {
        reviewer: reviewer_b.clone(),
        head_sha: "head111".to_string(),
        round: 1,
        verdict: Verdict::RequestChanges,
        coverage: Vec::new(),
        findings: vec![f_b_overlap.clone(), f_b_non_overlap.clone()],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-b".to_string(),
    };

    let strict = corroborate_dual_submissions(&sub_a, &sub_b, 0);
    assert_eq!(
        strict.per_submission_counts,
        vec![vec![1, 0, 0], vec![1, 0]]
    );
    assert_eq!(strict.dual_agreed_findings, 2);
    assert_eq!(strict.single_reviewer_findings, 3);

    let tolerant = corroborate_dual_submissions(&sub_a, &sub_b, 2);
    assert_eq!(
        tolerant.per_submission_counts,
        vec![vec![1, 0, 0], vec![1, 1]]
    );

    let mut records = vec![
        FindingRecord {
            finding_id: compute_finding_id(&f_a_overlap),
            path: Some("src/a.rs".to_string()),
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
        },
        FindingRecord {
            finding_id: compute_finding_id(&f_a_solo),
            path: Some("src/b.rs".to_string()),
            severity: Severity::Major,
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
        },
    ];
    apply_corroboration(&mut records, &strict);
    assert_eq!(records[0].corroborated_by, 1);
    assert_eq!(records[1].corroborated_by, 0);

    let same_reviewer_dup = corroborate_dual_submissions(&sub_a, &sub_a, 0);
    assert_eq!(
        same_reviewer_dup.per_submission_counts,
        vec![vec![0, 0, 0], vec![0, 0, 0]]
    );

    let mut sub_b_other_round = sub_b.clone();
    sub_b_other_round.round = 2;
    let cross_round = corroborate_submissions(&[&sub_a, &sub_b_other_round], 0);
    assert_eq!(
        cross_round.per_submission_counts,
        vec![vec![0, 0, 0], vec![0, 0]]
    );
}

#[test]
fn rounds_fold_enforces_i9_and_reopen_transitions() {
    let base_reviewing = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h2".to_string()),
        manifest_head_sha: Some("h2".to_string()),
        round: 2,
        opened_rounds: 2,
        open_findings: vec![FindingRecord {
            finding_id: "f-block".to_string(),
            path: Some("src/a.rs".to_string()),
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
        }],
        ..RoundState::default()
    };

    for invalid_closed in [
        FindingRecord {
            finding_id: "f-block".to_string(),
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
            reason_sha256: Some("sha-author".to_string()),
            repeats: 0,
        },
        FindingRecord {
            finding_id: "f-block".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::Intentional),
            closed_by: Some(FindingCloser::Diff {
                head: "h2".to_string(),
            }),
            reason_sha256: None,
            repeats: 0,
        },
        FindingRecord {
            finding_id: "f-block".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Minor,
            kind: FindingKind::Defect,
            lens: Lens::Security,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::ReviewerWrong),
            closed_by: None,
            reason_sha256: None,
            repeats: 0,
        },
        FindingRecord {
            finding_id: "f-block".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::Fixed),
            closed_by: Some(FindingCloser::ReviewerAccepted { round: 2 }),
            reason_sha256: None,
            repeats: 0,
        },
    ] {
        assert!(violates_i9(&invalid_closed));
        let err = apply_round_event(
            &base_reviewing,
            &GateEvent::SubmissionJudged {
                head_sha: "h2".to_string(),
                verdict: Verdict::Approve,
                decision: GateDecision::Accept,
                coverage_terminal: CoverageTerminal::Complete,
                findings: vec![invalid_closed],
                resolved_finding_ids: Vec::new(),
            },
        );
        assert!(matches!(err, Err(RoundFoldError::InvariantViolation(_))));
    }

    let valid_closed = FindingRecord {
        finding_id: "f-block".to_string(),
        path: Some("src/a.rs".to_string()),
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        first_round: 1,
        age: FindingAge::NewSinceLastReview,
        corroborated_by: 0,
        state: FindingState::Closed,
        outcome: Some(FindingOutcome::Intentional),
        closed_by: Some(FindingCloser::ReviewerAccepted { round: 2 }),
        reason_sha256: Some("sha-ok".to_string()),
        repeats: 0,
    };
    assert!(!violates_i9(&valid_closed));
    let accepted = apply_round_event(
        &base_reviewing,
        &GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![valid_closed],
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("valid reviewer-accepted closure succeeds");
    assert_eq!(accepted.stage, RoundStage::Accepted);
    assert!(accepted.open_findings.is_empty());
    assert_eq!(accepted.closed_findings.len(), 1);
    assert!(accepted.check_invariants().is_empty());

    let closed_fixed_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h3".to_string()),
        manifest_head_sha: Some("h3".to_string()),
        round: 3,
        opened_rounds: 3,
        closed_findings: vec![FindingRecord {
            finding_id: "f-fixed".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::Fixed),
            closed_by: Some(FindingCloser::Diff {
                head: "h2".to_string(),
            }),
            reason_sha256: None,
            repeats: 0,
        }],
        ..RoundState::default()
    };
    let reopened_state = apply_round_event(
        &closed_fixed_state,
        &GateEvent::SubmissionJudged {
            head_sha: "h3".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![FindingRecord {
                finding_id: "f-fixed".to_string(),
                path: Some("src/a.rs".to_string()),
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
                repeats: 1,
            }],
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("reopening fixed finding moves it back to open_findings");
    assert_eq!(reopened_state.open_findings.len(), 1);
    assert!(reopened_state.closed_findings.is_empty());
    assert_eq!(reopened_state.open_findings[0].repeats, 1);
}

#[test]
fn finding_age_classification_across_rounds() {
    let manifest_r1 = build_sample_manifest(sample_two_file_diff(), "head111", 1);
    let r1_hunks: BTreeMap<String, Vec<HunkRange>> = manifest_r1
        .items
        .iter()
        .map(|item| (item.path.clone(), item.hunks.clone()))
        .collect();
    let r1_state = apply_round_event(
        &RoundState::default(),
        &GateEvent::ManifestBuilt {
            head_sha: "head111".to_string(),
            round: 1,
            reviewable_paths: manifest_r1
                .reviewable_paths()
                .into_iter()
                .map(ToString::to_string)
                .collect(),
            hunks_by_path: r1_hunks,
            auto_rereview: false,
        },
    )
    .expect("fold round 1 manifest");

    let mut sub_r1 = reviewed_submission("head111", 1, &["src/a.rs", "src/b.rs"]);
    sub_r1.verdict = Verdict::RequestChanges;
    sub_r1.findings.push(Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("let checked = 1;".to_string()),
        class: Some("added-line".to_string()),
        message: "bug on added line".to_string(),
    });
    sub_r1.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(1),
        side: Side::New,
        snippet: Some("pub fn alpha() -> i32 {".to_string()),
        class: Some("context-line".to_string()),
        message: "note on unchanged context line".to_string(),
    });
    sub_r1.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("nonexistent_snippet_text();".to_string()),
        class: Some("ungrounded-r1".to_string()),
        message: "ungrounded minor in round 1 must remain PreExisting".to_string(),
    });

    let report_r1 = judge(&manifest_r1, &sub_r1, &r1_state, &GateGuards::default());
    assert_eq!(report_r1.decision, GateDecision::Accept);
    assert_eq!(report_r1.findings.len(), 3);
    assert_eq!(report_r1.findings[0].age, FindingAge::NewSinceLastReview);
    assert_eq!(report_r1.findings[1].age, FindingAge::PreExisting);
    assert_eq!(report_r1.findings[2].age, FindingAge::PreExisting);

    let after_r1_judged = apply_round_event(
        &r1_state,
        &GateEvent::SubmissionJudged {
            head_sha: "head111".to_string(),
            verdict: Verdict::RequestChanges,
            decision: report_r1.decision,
            coverage_terminal: report_r1.coverage.terminal,
            findings: report_r1.findings.clone(),
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("fold round 1 submission");
    let after_r1_push = apply_round_event(
        &after_r1_judged,
        &GateEvent::HeadUpdated {
            new_head_sha: "head222".to_string(),
            touched_paths: vec!["src/a.rs".to_string(), "src/new_r2.rs".to_string()],
        },
    )
    .expect("head updated for round 2");

    let r2_diff = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "index 2222222..3333333 100644\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1,3 +1,4 @@\n",
        " pub fn alpha() -> i32 {\n",
        "     let checked = 1;\n",
        "+    let r2_added = checked + 1;\n",
        "     1\n",
        "diff --git a/src/new_r2.rs b/src/new_r2.rs\n",
        "index 4444444..5555555 100644\n",
        "--- a/src/new_r2.rs\n",
        "+++ b/src/new_r2.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn gamma() -> i32 {\n",
        "+    let fresh_r2 = 3;\n",
        "     3\n",
    );
    let policy = GatePolicy::default();
    let manifest_r2 = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head222",
        range_base_sha: "head111",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let r2_hunks: BTreeMap<String, Vec<HunkRange>> = manifest_r2
        .items
        .iter()
        .map(|item| (item.path.clone(), item.hunks.clone()))
        .collect();
    let r2_state = apply_round_event(
        &after_r1_push,
        &GateEvent::ManifestBuilt {
            head_sha: "head222".to_string(),
            round: 2,
            reviewable_paths: manifest_r2
                .reviewable_paths()
                .into_iter()
                .map(ToString::to_string)
                .collect(),
            hunks_by_path: r2_hunks,
            auto_rereview: false,
        },
    )
    .expect("fold round 2 manifest");

    let mut sub_r2 = reviewed_submission("head222", 2, &["src/a.rs", "src/new_r2.rs"]);
    sub_r2.verdict = Verdict::RequestChanges;
    sub_r2.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(3),
        side: Side::New,
        snippet: Some("let r2_added = checked + 1;".to_string()),
        class: Some("r2-new".to_string()),
        message: "newly added in round 2".to_string(),
    });
    sub_r2.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("let checked = 1;".to_string()),
        class: Some("r1-present".to_string()),
        message: "added in round 1 and unchanged in round 2".to_string(),
    });
    sub_r2.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(1),
        side: Side::New,
        snippet: Some("pub fn alpha() -> i32 {".to_string()),
        class: Some("r2-context-a".to_string()),
        message: "unchanged pre-existing context in src/a.rs".to_string(),
    });
    sub_r2.findings.push(Finding {
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/new_r2.rs".to_string()),
        line: Some(1),
        side: Side::New,
        snippet: Some("pub fn gamma() -> i32 {".to_string()),
        class: Some("r2-context-new".to_string()),
        message: "unchanged context in file never touched in round 1".to_string(),
    });

    let report_r2 = judge(&manifest_r2, &sub_r2, &r2_state, &GateGuards::default());
    assert_eq!(report_r2.decision, GateDecision::Accept);

    let find_age = |finding: &Finding| {
        let id = compute_finding_id(finding);
        report_r2
            .findings
            .iter()
            .find(|f| f.finding_id == id)
            .expect("finding in r2 report")
            .age
    };
    assert_eq!(
        find_age(&sub_r2.findings[0]),
        FindingAge::NewSinceLastReview
    );
    assert_eq!(
        find_age(&sub_r2.findings[1]),
        FindingAge::PresentAtFirstReview
    );
    assert_eq!(find_age(&sub_r2.findings[2]), FindingAge::PreExisting);
    assert_eq!(find_age(&sub_r2.findings[3]), FindingAge::PreExisting);
}

#[test]
fn round2_hardening_i9_downgrade_tampered_closed_dedup_and_fail_closed_responses() {
    let base_reviewing = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h2".to_string()),
        manifest_head_sha: Some("h2".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["h1".to_string()],
        open_findings: vec![FindingRecord {
            finding_id: "f-block-sec".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Security,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Open,
            outcome: None,
            closed_by: None,
            reason_sha256: None,
            repeats: 0,
        }],
        ..RoundState::default()
    };

    let downgraded_close = FindingRecord {
        finding_id: "f-block-sec".to_string(),
        path: Some("src/a.rs".to_string()),
        severity: Severity::Minor,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        first_round: 1,
        age: FindingAge::NewSinceLastReview,
        corroborated_by: 0,
        state: FindingState::Closed,
        outcome: Some(FindingOutcome::NotWorthFixing),
        closed_by: Some(FindingCloser::Author),
        reason_sha256: Some("sha-downgrade".to_string()),
        repeats: 0,
    };
    let downgrade_err = apply_round_event(
        &base_reviewing,
        &GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![downgraded_close],
            resolved_finding_ids: Vec::new(),
        },
    );
    assert!(matches!(
        downgrade_err,
        Err(RoundFoldError::InvariantViolation(_))
    ));

    for empty_meta_closer in [
        FindingCloser::Diff {
            head: "   ".to_string(),
        },
        FindingCloser::Human {
            record_ref: "".to_string(),
        },
        FindingCloser::ReviewerAccepted { round: 0 },
    ] {
        let outcome = match empty_meta_closer {
            FindingCloser::Diff { .. } => FindingOutcome::Fixed,
            _ => FindingOutcome::Intentional,
        };
        let bad_meta = FindingRecord {
            finding_id: "f-block-sec".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(outcome),
            closed_by: Some(empty_meta_closer),
            reason_sha256: None,
            repeats: 0,
        };
        assert!(violates_i9(&bad_meta));
        let err = apply_round_event(
            &base_reviewing,
            &GateEvent::SubmissionJudged {
                head_sha: "h2".to_string(),
                verdict: Verdict::Approve,
                decision: GateDecision::Accept,
                coverage_terminal: CoverageTerminal::Complete,
                findings: vec![bad_meta],
                resolved_finding_ids: Vec::new(),
            },
        );
        assert!(matches!(err, Err(RoundFoldError::InvariantViolation(_))));
    }

    let tampered_closed_bucket = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h2".to_string()),
        manifest_head_sha: Some("h2".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["h1".to_string()],
        closed_findings: vec![FindingRecord {
            finding_id: "f-tampered-open".to_string(),
            path: Some("src/a.rs".to_string()),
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
        }],
        ..RoundState::default()
    };
    assert!(
        tampered_closed_bucket
            .check_invariants()
            .iter()
            .any(|v| v.contains("non-Closed"))
    );

    let policy = GatePolicy::default();
    let r2_diff = concat!(
        "diff --git a/src/b.rs b/src/b.rs\n",
        "index 3333333..5555555 100644\n",
        "--- a/src/b.rs\n",
        "+++ b/src/b.rs\n",
        "@@ -1,2 +1,3 @@\n",
        " pub fn beta() -> i32 {\n",
        "+    let untouched = 9;\n",
        "     2\n",
    );
    let manifest_r2 = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "h2",
        range_base_sha: "h1",
        round: 2,
        diff_text: r2_diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let approve_sub = reviewed_submission("h2", 2, &["src/b.rs"]);
    let tampered_report = judge(
        &manifest_r2,
        &approve_sub,
        &tampered_closed_bucket,
        &GateGuards::default(),
    );
    assert_eq!(tampered_report.decision, GateDecision::Reject);
    assert!(tampered_report.reasons.iter().any(|r| {
        matches!(
            r,
            GateReason::UnresolvedFinding { finding_ids }
                if finding_ids == &vec!["f-tampered-open".to_string()]
        )
    }));

    let mut dup_resp_sub = reviewed_submission("h2", 2, &["src/b.rs"]);
    dup_resp_sub.responses.push(FindingResponse {
        finding_id: "f-block-sec".to_string(),
        accepted: false,
        outcome: Some(FindingOutcome::NotWorthFixing),
        reason_sha256: Some("sha-author".to_string()),
    });
    dup_resp_sub.responses.push(FindingResponse {
        finding_id: "f-block-sec".to_string(),
        accepted: true,
        outcome: Some(FindingOutcome::Intentional),
        reason_sha256: Some("sha-overwrite-attempt".to_string()),
    });
    let dup_resp_report = judge(
        &manifest_r2,
        &dup_resp_sub,
        &base_reviewing,
        &GateGuards::default(),
    );
    assert_eq!(dup_resp_report.decision, GateDecision::Reject);
    assert_eq!(
        dup_resp_report.author_self_close_blocked,
        vec!["f-block-sec".to_string()]
    );
    assert_eq!(dup_resp_report.findings[0].state, FindingState::Open);

    let repeated_fixed = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/b.rs".to_string()),
        line: Some(2),
        side: Side::New,
        snippet: Some("let untouched = 9;".to_string()),
        class: Some("fixed-history".to_string()),
        message: "reopened even when R13 repeat guard disabled".to_string(),
    };
    let repeated_fixed_id = compute_finding_id(&repeated_fixed);
    let fixed_history_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h2".to_string()),
        manifest_head_sha: Some("h2".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["h1".to_string()],
        closed_findings: vec![FindingRecord {
            finding_id: repeated_fixed_id.clone(),
            path: Some("src/b.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::Fixed),
            closed_by: Some(FindingCloser::Diff {
                head: "h1".to_string(),
            }),
            reason_sha256: None,
            repeats: 1,
        }],
        ..RoundState::default()
    };
    let mut fixed_sub = reviewed_submission("h2", 2, &["src/b.rs"]);
    fixed_sub.verdict = Verdict::RequestChanges;
    fixed_sub.findings.push(repeated_fixed);
    let fixed_r13_off = judge(
        &manifest_r2,
        &fixed_sub,
        &fixed_history_state,
        &GateGuards {
            check_repeat_findings: false,
            ..GateGuards::default()
        },
    );
    assert_eq!(
        fixed_r13_off.reopened_findings,
        vec![repeated_fixed_id.clone()]
    );
    assert_eq!(fixed_r13_off.findings[0].first_round, 1);
    assert_eq!(fixed_r13_off.findings[0].repeats, 2);

    let rev_a = ReviewerRef {
        provider: "p-a".to_string(),
        model: "m-a".to_string(),
        session: "s-a".to_string(),
    };
    let rev_b = ReviewerRef {
        provider: "p-b".to_string(),
        model: "m-b".to_string(),
        session: "s-b".to_string(),
    };
    let shared_finding = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/a.rs".to_string()),
        line: Some(10),
        side: Side::New,
        snippet: Some("let x = 1;".to_string()),
        class: None,
        message: "shared finding".to_string(),
    };
    let sub_a = ReviewSubmission {
        reviewer: rev_a,
        head_sha: "h2".to_string(),
        round: 2,
        verdict: Verdict::RequestChanges,
        coverage: Vec::new(),
        findings: vec![shared_finding.clone()],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-a".to_string(),
    };
    let sub_b_1 = ReviewSubmission {
        reviewer: rev_b.clone(),
        head_sha: "h2".to_string(),
        round: 2,
        verdict: Verdict::RequestChanges,
        coverage: Vec::new(),
        findings: vec![shared_finding.clone()],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-b1".to_string(),
    };
    let sub_b_2 = ReviewSubmission {
        reviewer: rev_b,
        head_sha: "h2".to_string(),
        round: 2,
        verdict: Verdict::RequestChanges,
        coverage: Vec::new(),
        findings: vec![shared_finding],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-b2".to_string(),
    };
    let dedup_corr = corroborate_submissions(&[&sub_a, &sub_b_1, &sub_b_2], 0);
    assert_eq!(
        dedup_corr.per_submission_counts,
        vec![vec![1], vec![1], vec![1]]
    );
}

#[test]
fn round3_m1_submission_judged_forged_closers_resolve_finding_and_cli_invariants() {
    let base_reviewing = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h2".to_string()),
        manifest_head_sha: Some("h2".to_string()),
        round: 2,
        opened_rounds: 2,
        reviewed_heads: vec!["h1".to_string()],
        open_findings: vec![FindingRecord {
            finding_id: "f-open-sec".to_string(),
            path: Some("src/a.rs".to_string()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Security,
            first_round: 1,
            age: FindingAge::NewSinceLastReview,
            corroborated_by: 0,
            state: FindingState::Open,
            outcome: None,
            closed_by: None,
            reason_sha256: None,
            repeats: 0,
        }],
        ..RoundState::default()
    };

    for (id, outcome, forged_closer) in [
        (
            "f-open-sec",
            FindingOutcome::NotWorthFixing,
            FindingCloser::Human {
                record_ref: "forged-human-ref".to_string(),
            },
        ),
        (
            "f-unseen-sec",
            FindingOutcome::Intentional,
            FindingCloser::Human {
                record_ref: "forged-unseen-human".to_string(),
            },
        ),
        (
            "f-open-sec",
            FindingOutcome::Fixed,
            FindingCloser::Diff {
                head: "bogus-head".to_string(),
            },
        ),
        (
            "f-open-sec",
            FindingOutcome::Intentional,
            FindingCloser::ReviewerAccepted { round: 1 },
        ),
        (
            "f-open-sec",
            FindingOutcome::Intentional,
            FindingCloser::ReviewerAccepted { round: 3 },
        ),
    ] {
        let err = apply_round_event(
            &base_reviewing,
            &GateEvent::SubmissionJudged {
                head_sha: "h2".to_string(),
                verdict: Verdict::Approve,
                decision: GateDecision::Accept,
                coverage_terminal: CoverageTerminal::Complete,
                findings: vec![FindingRecord {
                    finding_id: id.to_string(),
                    path: Some("src/a.rs".to_string()),
                    severity: Severity::Blocking,
                    kind: FindingKind::Defect,
                    lens: Lens::Security,
                    first_round: 1,
                    age: FindingAge::NewSinceLastReview,
                    corroborated_by: 0,
                    state: FindingState::Closed,
                    outcome: Some(outcome),
                    closed_by: Some(forged_closer),
                    reason_sha256: Some("sha-forged".to_string()),
                    repeats: 0,
                }],
                resolved_finding_ids: Vec::new(),
            },
        );
        assert!(matches!(err, Err(RoundFoldError::InvariantViolation(_))));
    }

    let preserved_stricter = apply_round_event(
        &base_reviewing,
        &GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![FindingRecord {
                finding_id: "f-open-sec".to_string(),
                path: Some("src/a.rs".to_string()),
                severity: Severity::Major,
                kind: FindingKind::Defect,
                lens: Lens::Bug,
                first_round: 1,
                age: FindingAge::NewSinceLastReview,
                corroborated_by: 0,
                state: FindingState::Closed,
                outcome: Some(FindingOutcome::Intentional),
                closed_by: Some(FindingCloser::ReviewerAccepted { round: 2 }),
                reason_sha256: Some("sha-ok".to_string()),
                repeats: 0,
            }],
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("valid current-round ReviewerAccepted succeeds");
    assert_eq!(preserved_stricter.stage, RoundStage::Accepted);
    assert_eq!(preserved_stricter.closed_findings.len(), 1);
    assert_eq!(
        preserved_stricter.closed_findings[0].severity,
        Severity::Blocking
    );
    assert_eq!(preserved_stricter.closed_findings[0].lens, Lens::Security);

    let valid_diff_close = apply_round_event(
        &base_reviewing,
        &GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![FindingRecord {
                finding_id: "f-open-sec".to_string(),
                path: Some("src/a.rs".to_string()),
                severity: Severity::Blocking,
                kind: FindingKind::Defect,
                lens: Lens::Security,
                first_round: 1,
                age: FindingAge::NewSinceLastReview,
                corroborated_by: 0,
                state: FindingState::Closed,
                outcome: Some(FindingOutcome::Fixed),
                closed_by: Some(FindingCloser::Diff {
                    head: "h2".to_string(),
                }),
                reason_sha256: None,
                repeats: 0,
            }],
            resolved_finding_ids: Vec::new(),
        },
    )
    .expect("valid current-head Diff closer succeeds");
    assert_eq!(valid_diff_close.stage, RoundStage::Accepted);

    let blank_ref_err = apply_round_event(
        &base_reviewing,
        &GateEvent::HumanDecision {
            actor: "human".to_string(),
            record_ref: "   ".to_string(),
            action: HumanAction::ResolveFinding {
                outcome: FindingOutcome::Intentional,
            },
            target_finding_id: Some("f-open-sec".to_string()),
        },
    );
    assert!(matches!(
        blank_ref_err,
        Err(RoundFoldError::InvalidTransition {
            event: "human_resolve_finding_blank_record_ref",
            ..
        })
    ));

    let missing_target_err = apply_round_event(
        &base_reviewing,
        &GateEvent::HumanDecision {
            actor: "human".to_string(),
            record_ref: "dec-1".to_string(),
            action: HumanAction::ResolveFinding {
                outcome: FindingOutcome::Intentional,
            },
            target_finding_id: None,
        },
    );
    assert!(matches!(
        missing_target_err,
        Err(RoundFoldError::InvalidTransition {
            event: "human_resolve_finding_missing_target",
            ..
        })
    ));

    let unknown_target_err = apply_round_event(
        &base_reviewing,
        &GateEvent::HumanDecision {
            actor: "human".to_string(),
            record_ref: "dec-1".to_string(),
            action: HumanAction::ResolveFinding {
                outcome: FindingOutcome::Intentional,
            },
            target_finding_id: Some("nonexistent-id".to_string()),
        },
    );
    assert!(matches!(
        unknown_target_err,
        Err(RoundFoldError::InvalidTransition {
            event: "human_resolve_finding_unknown_target",
            ..
        })
    ));

    let needs_human_state = RoundState {
        stage: RoundStage::NeedsHuman,
        terminal: Some(RoundTerminal::NeedsHuman),
        ..base_reviewing.clone()
    };
    let nh_blank_ref = apply_round_event(
        &needs_human_state,
        &GateEvent::HumanDecision {
            actor: "human".to_string(),
            record_ref: "".to_string(),
            action: HumanAction::ResolveFinding {
                outcome: FindingOutcome::NotWorthFixing,
            },
            target_finding_id: Some("f-open-sec".to_string()),
        },
    );
    assert!(matches!(
        nh_blank_ref,
        Err(RoundFoldError::InvalidTransition {
            event: "human_resolve_finding_blank_record_ref",
            ..
        })
    ));

    let human_resolved = apply_round_event(
        &base_reviewing,
        &GateEvent::HumanDecision {
            actor: "human".to_string(),
            record_ref: "dec-valid-42".to_string(),
            action: HumanAction::ResolveFinding {
                outcome: FindingOutcome::NotWorthFixing,
            },
            target_finding_id: Some("f-open-sec".to_string()),
        },
    )
    .expect("valid HumanDecision ResolveFinding succeeds");
    assert!(human_resolved.open_findings.is_empty());
    assert_eq!(human_resolved.closed_findings.len(), 1);
    assert_eq!(
        human_resolved.closed_findings[0].closed_by,
        Some(FindingCloser::Human {
            record_ref: "dec-valid-42".to_string()
        })
    );
    assert!(human_resolved.check_invariants().is_empty());

    let tampered_open_bucket = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h2".to_string()),
        manifest_head_sha: Some("h2".to_string()),
        round: 2,
        opened_rounds: 2,
        open_findings: vec![FindingRecord {
            finding_id: "f-tampered-closed-in-open".to_string(),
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
            reason_sha256: None,
            repeats: 0,
        }],
        ..RoundState::default()
    };
    assert!(
        tampered_open_bucket
            .check_invariants()
            .iter()
            .any(|v| v.contains("non-Open"))
    );
    let tampered_fold_err = apply_round_event(
        &tampered_open_bucket,
        &GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::Approve,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: Vec::new(),
            resolved_finding_ids: Vec::new(),
        },
    );
    assert!(matches!(
        tampered_fold_err,
        Err(RoundFoldError::InvariantViolation(_))
    ));

    let work = TempRepo::new("r3-cli-invariants");
    let bin = env!("CARGO_BIN_EXE_af-review-gate");
    let manifest = build_sample_manifest(sample_two_file_diff(), "h2", 2);
    let manifest_path = work.path.join("manifest.json");
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).expect("serialize manifest"),
    )
    .expect("write manifest");
    let sub_path = work.path.join("sub.json");
    let sub = reviewed_submission("h2", 2, &["src/a.rs", "src/b.rs"]);
    fs::write(
        &sub_path,
        serde_json::to_string_pretty(&sub).expect("serialize sub"),
    )
    .expect("write sub");
    let bad_rs_path = work.path.join("tampered_rs.json");
    fs::write(
        &bad_rs_path,
        serde_json::to_string_pretty(&tampered_open_bucket).expect("serialize tampered rs"),
    )
    .expect("write tampered rs");

    let cli_tampered = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--round-state",
            bad_rs_path.to_str().expect("bad rs str"),
        ])
        .output()
        .expect("run judge with invariant-violating round-state");
    assert_eq!(cli_tampered.status.code(), Some(2));
}

#[test]
fn corroborated_by_ignores_session_and_same_model_family_variants() {
    let shared_finding = Finding {
        severity: Severity::Blocking,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some("src/lib.rs".to_string()),
        line: Some(10),
        side: Side::New,
        snippet: Some("let x = unsafe_call();".to_string()),
        class: Some("security".to_string()),
        message: "unchecked call".to_string(),
    };

    let make_sub = |provider: &str, model: &str, session: &str| ReviewSubmission {
        reviewer: ReviewerRef {
            provider: provider.to_string(),
            model: model.to_string(),
            session: session.to_string(),
        },
        head_sha: "head-same-family".to_string(),
        round: 1,
        verdict: Verdict::RequestChanges,
        coverage: Vec::new(),
        findings: vec![shared_finding.clone()],
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: format!("raw-{provider}-{model}-{session}"),
    };

    let same_model_diff_session = corroborate_dual_submissions(
        &make_sub("anthropic", "claude-opus-4-6", "session-1"),
        &make_sub("anthropic", "claude-opus-4-6", "session-2"),
        0,
    );
    assert_eq!(same_model_diff_session.dual_agreed_findings, 0);
    assert_eq!(
        same_model_diff_session.per_submission_counts,
        vec![vec![0], vec![0]]
    );

    let opus_low_vs_high = corroborate_dual_submissions(
        &make_sub("claude", "opus low", "s1"),
        &make_sub("claude", "opus-high", "s2"),
        0,
    );
    assert_eq!(opus_low_vs_high.dual_agreed_findings, 0);

    let same_family_tier_and_date = corroborate_dual_submissions(
        &make_sub("anthropic", "claude-opus-4-6-20260101", "s1"),
        &make_sub("anthropic", "claude-sonnet-4-6", "s2"),
        0,
    );
    assert_eq!(same_family_tier_and_date.dual_agreed_findings, 0);

    let same_generic_version_effort = corroborate_dual_submissions(
        &make_sub("custom", "acme-v1-low", "s1"),
        &make_sub("custom", "acme-v2-high", "s2"),
        0,
    );
    assert_eq!(same_generic_version_effort.dual_agreed_findings, 0);

    let compact_family_alias = corroborate_dual_submissions(
        &make_sub("claude-code", "claude35-sonnet", "s1"),
        &make_sub("anthropic", "opus-4-6", "s2"),
        0,
    );
    assert_eq!(compact_family_alias.dual_agreed_findings, 0);

    let compact_gemini_alias = corroborate_dual_submissions(
        &make_sub("agy", "gemini25-pro", "s1"),
        &make_sub("google", "gemini-2.5-flash", "s2"),
        0,
    );
    assert_eq!(compact_gemini_alias.dual_agreed_findings, 0);

    let distinct_families = corroborate_dual_submissions(
        &make_sub("anthropic", "claude-opus-4-6", "s1"),
        &make_sub("openai", "gpt-5.4", "s2"),
        0,
    );
    assert_eq!(distinct_families.dual_agreed_findings, 1);
    assert_eq!(
        distinct_families.per_submission_counts,
        vec![vec![1], vec![1]]
    );

    let three_with_dup_family = corroborate_submissions(
        &[
            &make_sub("anthropic", "claude-opus-4-6", "s1"),
            &make_sub("openai", "gpt-5.4", "s2"),
            &make_sub("openai", "gpt-5.4-xhigh", "s3"),
        ],
        0,
    );
    assert_eq!(
        three_with_dup_family.per_submission_counts,
        vec![vec![1], vec![1], vec![1]]
    );
}

#[test]
fn configurable_max_rounds_one_and_two_transition_to_needs_human_at_cap() {
    use af_review_gate::conform::{
        ConformGuards, TraceEntry, check_trace_conformance_with_policy_rounds,
    };
    use af_review_gate::rounds::{fold_rounds_with_max_rounds, next_review_round_within};

    assert_eq!(next_review_round_within(0, 1), Some(1));
    assert_eq!(next_review_round_within(1, 1), None);
    assert_eq!(next_review_round_within(1, 2), Some(2));
    assert_eq!(next_review_round_within(2, 2), None);

    let r1_cap = fold_rounds_with_max_rounds(
        &[
            GateEvent::ManifestBuilt {
                head_sha: "h1".to_string(),
                round: 1,
                reviewable_paths: vec!["src/a.rs".to_string()],
                hunks_by_path: BTreeMap::new(),
                auto_rereview: false,
            },
            GateEvent::SubmissionJudged {
                head_sha: "h1".to_string(),
                verdict: Verdict::RequestChanges,
                decision: GateDecision::Accept,
                coverage_terminal: CoverageTerminal::Complete,
                findings: vec![],
                resolved_finding_ids: vec![],
            },
        ],
        1,
    )
    .expect("round 1 cap");
    assert_eq!(r1_cap.stage, RoundStage::NeedsHuman);
    assert_eq!(r1_cap.terminal, Some(RoundTerminal::NeedsHuman));
    assert!(r1_cap.cap_reached_needs_human);
    assert!(r1_cap.check_invariants().is_empty());

    let r2_events = vec![
        GateEvent::ManifestBuilt {
            head_sha: "h1".to_string(),
            round: 1,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        },
        GateEvent::SubmissionJudged {
            head_sha: "h1".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![],
            resolved_finding_ids: vec![],
        },
        GateEvent::HeadUpdated {
            new_head_sha: "h2".to_string(),
            touched_paths: vec!["src/a.rs".to_string()],
        },
        GateEvent::ManifestBuilt {
            head_sha: "h2".to_string(),
            round: 2,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: true,
        },
        GateEvent::SubmissionJudged {
            head_sha: "h2".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![],
            resolved_finding_ids: vec![],
        },
    ];
    let r2_cap = fold_rounds_with_max_rounds(&r2_events, 2).expect("round 2 cap");
    assert_eq!(r2_cap.stage, RoundStage::NeedsHuman);
    assert_eq!(r2_cap.opened_rounds, 2);
    assert!(r2_cap.cap_reached_needs_human);
    assert!(r2_cap.check_invariants().is_empty());

    let jsonl = r2_events
        .iter()
        .map(|ev| serde_json::to_string(&TraceEntry::Round(ev.clone())).expect("encode"))
        .collect::<Vec<_>>()
        .join("\n");
    let conform = check_trace_conformance_with_policy_rounds(
        &jsonl,
        None,
        None,
        &ConformGuards::default(),
        2,
    );
    assert!(conform.valid, "violations: {:?}", conform.violations);
    assert_eq!(
        conform.final_round_state.as_ref().map(|s| s.stage),
        Some(RoundStage::NeedsHuman)
    );
}

#[test]
fn invalid_max_rounds_and_round_over_configured_cap_fail_closed() {
    assert!(RoundState::with_max_rounds(0).is_err());
    assert!(RoundState::with_max_rounds(4).is_err());

    let tampered = RoundState {
        max_rounds: 4,
        ..RoundState::default()
    };
    assert!(!tampered.check_invariants().is_empty());
    assert!(matches!(
        apply_round_event(
            &tampered,
            &GateEvent::HeadUpdated {
                new_head_sha: "h1".to_string(),
                touched_paths: vec![],
            }
        ),
        Err(RoundFoldError::InvariantViolation(_))
    ));

    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,2 @@\n fn a() {}\n+fn b() {}\n";
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base",
        head_sha: "h2",
        range_base_sha: "base",
        round: 2,
        diff_text: diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &GatePolicy::default(),
        policy_sha256: None,
    });
    let submission = ReviewSubmission {
        reviewer: ReviewerRef {
            provider: "claude".to_string(),
            model: "claude-opus-5-5".to_string(),
            session: "sess-1".to_string(),
        },
        head_sha: "h2".to_string(),
        round: 2,
        verdict: Verdict::Approve,
        coverage: vec![CoverageClaim {
            path: "src/a.rs".to_string(),
            state: ClaimState::Reviewed,
        }],
        findings: vec![],
        responses: vec![],
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: String::new(),
    };
    let round_state = RoundState::with_max_rounds(1).expect("max rounds 1");
    let report = judge(&manifest, &submission, &round_state, &GateGuards::default());
    assert_eq!(report.decision, GateDecision::NeedsHuman);
    assert!(report.reasons.contains(&GateReason::RoundCapExceeded {
        round: 2,
        max_rounds: 1,
    }));
}

#[test]
fn cli_conform_and_judge_enforce_configured_max_rounds_one() {
    use af_review_gate::conform::{ConformReport, TraceEntry};

    let work = TempRepo::new("r2-cli-max-rounds-1");
    let bin = env!("CARGO_BIN_EXE_af-review-gate");

    let one_round_trace = [
        TraceEntry::Round(GateEvent::ManifestBuilt {
            head_sha: "h1".to_string(),
            round: 1,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: false,
        }),
        TraceEntry::Round(GateEvent::SubmissionJudged {
            head_sha: "h1".to_string(),
            verdict: Verdict::RequestChanges,
            decision: GateDecision::Accept,
            coverage_terminal: CoverageTerminal::Complete,
            findings: vec![],
            resolved_finding_ids: vec![],
        }),
    ];
    let one_round_jsonl = one_round_trace
        .iter()
        .map(|ev| serde_json::to_string(ev).expect("encode"))
        .collect::<Vec<_>>()
        .join("\n");
    let one_round_path = work.path.join("trace_r1.jsonl");
    fs::write(&one_round_path, &one_round_jsonl).expect("write r1 trace");

    let conform_r1 = Command::new(bin)
        .args([
            "conform",
            "--trace",
            one_round_path.to_str().expect("trace path"),
            "--max-rounds",
            "1",
        ])
        .output()
        .expect("run conform r1");
    assert_eq!(conform_r1.status.code(), Some(0));
    let report_r1: ConformReport =
        serde_json::from_slice(&conform_r1.stdout).expect("parse r1 conform");
    assert!(report_r1.valid);
    assert_eq!(
        report_r1.final_round_state.as_ref().map(|s| s.stage),
        Some(RoundStage::NeedsHuman)
    );

    let two_round_trace = [
        one_round_trace[0].clone(),
        one_round_trace[1].clone(),
        TraceEntry::Round(GateEvent::HeadUpdated {
            new_head_sha: "h2".to_string(),
            touched_paths: vec!["src/a.rs".to_string()],
        }),
        TraceEntry::Round(GateEvent::ManifestBuilt {
            head_sha: "h2".to_string(),
            round: 2,
            reviewable_paths: vec!["src/a.rs".to_string()],
            hunks_by_path: BTreeMap::new(),
            auto_rereview: true,
        }),
    ];
    let two_round_jsonl = two_round_trace
        .iter()
        .map(|ev| serde_json::to_string(ev).expect("encode"))
        .collect::<Vec<_>>()
        .join("\n");
    let two_round_path = work.path.join("trace_r2.jsonl");
    fs::write(&two_round_path, &two_round_jsonl).expect("write r2 trace");

    let conform_r2_rejected = Command::new(bin)
        .args([
            "conform",
            "--trace",
            two_round_path.to_str().expect("trace path"),
            "--max-rounds",
            "1",
        ])
        .output()
        .expect("run conform r2 with cap 1");
    assert_eq!(conform_r2_rejected.status.code(), Some(1));
    let report_r2: ConformReport =
        serde_json::from_slice(&conform_r2_rejected.stdout).expect("parse r2 conform");
    assert!(!report_r2.valid);

    let manifest_r2 = build_sample_manifest(sample_two_file_diff(), "h2", 2);
    let manifest_r2_path = work.path.join("manifest_r2.json");
    fs::write(
        &manifest_r2_path,
        serde_json::to_string_pretty(&manifest_r2).expect("serialize manifest"),
    )
    .expect("write manifest");
    let sub_r2 = reviewed_submission("h2", 2, &["src/a.rs", "src/b.rs"]);
    let sub_r2_path = work.path.join("sub_r2.json");
    fs::write(
        &sub_r2_path,
        serde_json::to_string_pretty(&sub_r2).expect("serialize sub"),
    )
    .expect("write sub");
    let default_cap_r2_state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some("h2".to_string()),
        manifest_head_sha: Some("h2".to_string()),
        round: 2,
        opened_rounds: 2,
        max_rounds: 3,
        ..RoundState::default()
    };
    let rs_path = work.path.join("rs_cap3.json");
    fs::write(
        &rs_path,
        serde_json::to_string_pretty(&default_cap_r2_state).expect("serialize rs"),
    )
    .expect("write rs");

    let judge_mismatch = Command::new(bin)
        .args([
            "judge",
            "--manifest",
            manifest_r2_path.to_str().expect("manifest"),
            "--submission",
            sub_r2_path.to_str().expect("sub"),
            "--round-state",
            rs_path.to_str().expect("rs"),
            "--max-rounds",
            "1",
        ])
        .output()
        .expect("run judge cap mismatch");
    assert_eq!(judge_mismatch.status.code(), Some(2));
}

#[test]
fn location_agreement_does_not_decide_reproduction() {
    #[derive(Debug, PartialEq)]
    enum Outcome {
        Reproduced,
        NotObserved,
        Inconclusive,
        NotApplicable,
    }

    #[derive(Clone, Copy)]
    struct Observation<'a> {
        environment: &'a str,
        control_passed: bool,
        failure: Option<(&'a str, &'a str)>,
    }

    let submission = |model: &str, session: &str, line: u32, message: &str| {
        let mut sub = reviewed_submission("tested-head", 1, &["src/inbox.rs"]);
        sub.reviewer.model = model.into();
        sub.reviewer.session = session.into();
        sub.verdict = Verdict::RequestChanges;
        sub.findings.push(Finding {
            severity: Severity::Major,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            path: Some("src/inbox.rs".into()),
            line: Some(line),
            side: Side::New,
            snippet: None,
            class: Some("approval".into()),
            message: message.into(),
        });
        sub
    };
    let first = submission("alpha", "one", 12, "stale card");
    let baseline = Observation {
        environment: "two windows, approve X",
        control_passed: true,
        failure: Some(("after-decision", "stale card")),
    };
    let evaluate = |other: &ReviewSubmission, run: Option<Observation<'_>>| {
        let evidence = corroborate_dual_submissions(&first, other, 0);
        let agreement = evidence.dual_agreed_findings > 0;
        let votes = if agreement { 1 } else { 0 };
        assert_eq!(
            evidence.per_submission_counts,
            vec![vec![votes], vec![votes]]
        );
        assert_eq!(first.verdict, Verdict::RequestChanges);
        let result = match run {
            _ if other.findings[0].kind != FindingKind::Defect => Outcome::NotApplicable,
            None => Outcome::Inconclusive,
            Some(r)
                if !r.control_passed
                    || r.environment != baseline.environment
                    || first.head_sha != other.head_sha =>
            {
                Outcome::Inconclusive
            }
            Some(r) if r.failure == baseline.failure => Outcome::Reproduced,
            Some(_) => Outcome::NotObserved,
        };
        eprintln!(
            "finding={} location_agreement={agreement} replay={result:?}",
            compute_finding_id(&first.findings[0])
        );
        (agreement, result)
    };
    let same_line = submission("beta", "two", 12, "badge did not decrease");
    let different_line = submission("beta", "two", 21, "stale card");
    let same_family = submission("test/alpha", "three", 12, "stale card");
    assert_eq!(
        evaluate(
            &same_line,
            Some(Observation {
                failure: Some(("after-decision", "stale badge")),
                ..baseline
            })
        ),
        (true, Outcome::NotObserved)
    );
    assert_eq!(
        evaluate(&different_line, Some(baseline)),
        (false, Outcome::Reproduced)
    );
    assert_eq!(
        evaluate(&same_family, Some(baseline)),
        (false, Outcome::Reproduced)
    );
    for changed in [
        Observation {
            control_passed: false,
            ..baseline
        },
        Observation {
            environment: "one window",
            ..baseline
        },
    ] {
        assert_eq!(
            evaluate(&same_line, Some(changed)),
            (true, Outcome::Inconclusive)
        );
    }
    assert_eq!(
        evaluate(
            &same_line,
            Some(Observation {
                failure: None,
                ..baseline
            })
        ),
        (true, Outcome::NotObserved)
    );
    assert_eq!(evaluate(&same_line, None), (true, Outcome::Inconclusive));
    let mut advice = submission("beta", "four", 12, "style preference");
    advice.findings[0].kind = FindingKind::Style;
    advice.findings[0].severity = Severity::Minor;
    assert_eq!(evaluate(&advice, Some(baseline)).1, Outcome::NotApplicable);
    let mut newer = different_line;
    newer.head_sha = "different-head".into();
    assert_eq!(
        evaluate(&newer, Some(baseline)),
        (false, Outcome::Inconclusive)
    );
}

#[test]
fn a_short_alias_is_the_same_reviewer_family_as_the_full_model_name() {
    use af_review_gate::submission::normalize_model_family;
    for alias in ["fable", "opus", "sonnet", "haiku"] {
        assert_eq!(
            normalize_model_family(alias),
            normalize_model_family("claude-opus-5-5"),
            "{alias}"
        );
    }
}
