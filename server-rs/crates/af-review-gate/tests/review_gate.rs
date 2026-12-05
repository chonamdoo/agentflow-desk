use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::diff::parse_unified_diff;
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
    ClaimState, CoverageClaim, Finding, FindingCloser, FindingKind, FindingOutcome, FindingRecord,
    FindingResponse, FindingState, Lens, ReviewSubmission, ReviewerRef, Severity, Side,
    SubmissionParseError, Verdict, compute_finding_id, parse_submission_json, text_fallback,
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
            lens: Lens::Bug,
            first_round: 1,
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
                lens: Lens::Bug,
                first_round: 1,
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
                lens: Lens::Bug,
                first_round: 1,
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
                lens: Lens::Security,
                first_round: 1,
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
        lens: Lens::Bug,
        first_round: 2,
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
            lens: Lens::Bug,
            first_round: 1,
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
