#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_review_gate::attribute::{AttributeReport, AttributeSummary, StratumSummary};
use af_review_gate::calibrate::{
    CALIBRATE_SCHEMA, CalibrateOptions, CalibrationVerdict, StratifiedBreakerStatus,
    calibrate_from_attribute_report, calibrate_repo, evaluate_stratified_followup_b3,
};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn new_temp_repo(label: &str) -> TempRepo {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-rg-cal-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    run_git_at(&dir, &["init", "-b", "main"], None);
    run_git_at(&dir, &["config", "user.name", "Test"], None);
    run_git_at(&dir, &["config", "user.email", "test@example.com"], None);
    TempRepo(dir)
}

fn run_git_at(dir: &Path, args: &[&str], date_secs: Option<i64>) -> String {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_PREFIX")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .args(args);
    if let Some(ts) = date_secs {
        let val = format!("{ts} +0000");
        cmd.env("GIT_AUTHOR_DATE", &val)
            .env("GIT_COMMITTER_DATE", &val);
    }
    let out = cmd.output().expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_file(dir: &Path, rel: &str, content: &str, msg: &str, ts: i64) {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(&path, content).expect("write file");
    run_git_at(dir, &["add", rel], Some(ts));
    run_git_at(dir, &["commit", "-m", msg], Some(ts));
}

fn synthetic_report(
    small_n: usize,
    small_fixes: usize,
    large_n: usize,
    large_fixes: usize,
    skipped_errors: Vec<String>,
) -> AttributeReport {
    AttributeReport {
        schema: "af-review-gate.attribute.v2".to_string(),
        head_sha: "deadbeef".to_string(),
        disabled: false,
        window_days: 14,
        null_window_days: 7,
        seed: 691,
        skipped_errors,
        commits: Vec::new(),
        pairs: Vec::new(),
        summary: AttributeSummary {
            total_commits: small_n + large_n,
            logic_commits: small_n + large_n,
            title_fix_commits: small_fixes + large_fixes,
            inner_merge_fix_commits: 0,
            title_pair_count: small_fixes + large_fixes,
            upper_bound_pair_count: small_fixes + large_fixes,
            title_attributed_commits: small_fixes + large_fixes,
            upper_bound_attributed_commits: small_fixes + large_fixes,
            upper_bound_null_window_attributed_commits: small_fixes + large_fixes,
            null_sampled_pair_count: small_fixes + large_fixes,
            p50_lag_days: None,
            p90_lag_days: None,
            within_7d_ratio: 1.0,
            null_expected_attributed_commits: 0.0,
            small_stratum: StratumSummary {
                total_logic_commits: small_n,
                title_attributed_commits: small_fixes,
                title_attributed_rate: 0.0,
                upper_bound_attributed_commits: small_fixes,
                upper_bound_attributed_rate: 0.0,
                upper_bound_null_window_attributed_commits: small_fixes,
                upper_bound_null_window_rate: 0.0,
                null_expected_rate: 0.0,
            },
            large_stratum: StratumSummary {
                total_logic_commits: large_n,
                title_attributed_commits: large_fixes,
                title_attributed_rate: 0.0,
                upper_bound_attributed_commits: large_fixes,
                upper_bound_attributed_rate: 0.0,
                upper_bound_null_window_attributed_commits: large_fixes,
                upper_bound_null_window_rate: 0.0,
                null_expected_rate: 0.0,
            },
        },
    }
}

#[test]
fn calibrate_requires_both_strata_min_samples_and_zero_skipped_errors() {
    let split_insufficient = synthetic_report(70, 10, 30, 5, Vec::new());
    let rep_split =
        calibrate_from_attribute_report(&split_insufficient, &CalibrateOptions::default());
    assert_eq!(rep_split.schema, CALIBRATE_SCHEMA);
    assert_eq!(rep_split.observed_logic_commits, 100);
    assert_eq!(rep_split.verdict, CalibrationVerdict::Inconclusive);
    assert_eq!(
        rep_split.small_stratum_breaker.status,
        StratifiedBreakerStatus::InsufficientSamples
    );
    assert_eq!(
        rep_split.large_stratum_breaker.status,
        StratifiedBreakerStatus::InsufficientSamples
    );
    assert!(!rep_split.relaxation_recommended);

    let with_errors = synthetic_report(100, 10, 100, 10, vec!["blame error".to_string()]);
    let rep_err = calibrate_from_attribute_report(&with_errors, &CalibrateOptions::default());
    assert_eq!(rep_err.verdict, CalibrationVerdict::Inconclusive);
    assert_eq!(rep_err.skipped_errors_count, 1);

    let sufficient = synthetic_report(100, 20, 100, 30, Vec::new());
    let rep_ok = calibrate_from_attribute_report(&sufficient, &CalibrateOptions::default());
    assert_eq!(rep_ok.verdict, CalibrationVerdict::Calibrated);
    assert_eq!(
        rep_ok.small_stratum_breaker.status,
        StratifiedBreakerStatus::BaselineUnconfigured
    );
    assert!(!rep_ok.relaxation_recommended);
}

#[test]
fn stratified_b3_uses_exact_cross_multiplication_and_fails_closed_on_invalid_counts() {
    let edge_breach =
        evaluate_stratified_followup_b3("small", 2_941, 1_000, Some(2_400), Some(1_000), 100);
    assert_eq!(edge_breach.observed_bps, Some(3_400));
    assert_eq!(edge_breach.threshold_bps, Some(3_400));
    assert_eq!(
        edge_breach.status,
        StratifiedBreakerStatus::Breached,
        "1000/2941 = 34.0020% strictly exceeds 34.00% threshold and must trip"
    );

    let exact_boundary =
        evaluate_stratified_followup_b3("small", 100, 34, Some(2_400), Some(1_000), 100);
    assert_eq!(exact_boundary.status, StratifiedBreakerStatus::Healthy);

    let invalid = evaluate_stratified_followup_b3("small", 10, 11, Some(2_400), Some(1_000), 5);
    assert_eq!(invalid.status, StratifiedBreakerStatus::InvalidCounts);
    assert_eq!(invalid.observed_bps, None);
}

#[test]
fn cli_calibrate_isolates_git_prefix_respects_class_b_off_and_rejects_zero_bounds() {
    let repo = new_temp_repo("cli-cal");
    let t0 = 1_761_100_000;
    commit_file(
        &repo.0,
        "src/lib.rs",
        "pub fn x() -> i32 { 1 }\n",
        "feat: x",
        t0,
    );
    commit_file(
        &repo.0,
        "src/lib.rs",
        "pub fn x() -> i32 { 2 }\n",
        "fix: x",
        t0 + 86_400,
    );

    let rep = calibrate_repo(&repo.0, &CalibrateOptions::default()).expect("repo cal");
    assert_eq!(rep.verdict, CalibrationVerdict::Inconclusive);
    assert_eq!(rep.window_days, 14);
    assert_eq!(rep.null_window_days, 7);

    let bin = env!("CARGO_BIN_EXE_af-review-gate");

    let with_prefix = Command::new(bin)
        .env("GIT_PREFIX", "nonexistent/subdir/")
        .args(["calibrate", "--repo-root"])
        .arg(&repo.0)
        .output()
        .expect("run with GIT_PREFIX");
    assert!(
        with_prefix.status.success(),
        "GIT_PREFIX must be isolated: {}",
        String::from_utf8_lossy(&with_prefix.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&with_prefix.stdout).expect("parse json");
    assert_eq!(parsed["verdict"], "inconclusive");
    assert_eq!(parsed["observed_logic_commits"], 2);
    assert_eq!(parsed["skipped_errors_count"], 0);

    for flag in ["--min-samples", "--max-commits"] {
        let bad = Command::new(bin)
            .args(["calibrate", "--repo-root"])
            .arg(&repo.0)
            .args([flag, "0"])
            .output()
            .expect("run bad");
        assert_eq!(bad.status.code(), Some(2), "{flag} 0 must exit 2");
    }

    for env_key in ["AFDESK_B_OFF", "AF_B_OFF"] {
        let off = Command::new(bin)
            .env(env_key, "1")
            .args(["calibrate", "--repo-root"])
            .arg(&repo.0)
            .output()
            .expect("run off");
        assert!(off.status.success());
        let val: serde_json::Value = serde_json::from_slice(&off.stdout).expect("parse json");
        assert_eq!(val["disabled"], true);
        assert_eq!(val["verdict"], "disabled");
        assert_eq!(val["relaxation_recommended"], false);
    }
}

#[test]
fn class_a_modules_never_import_class_b_calibrate() {
    let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "tier.rs",
        "judge.rs",
        "eligibility.rs",
        "rounds.rs",
        "policy.rs",
        "submission.rs",
        "manifest.rs",
        "breaker.rs",
        "disposition.rs",
        "position.rs",
        "conform.rs",
        "metrics.rs",
        "git_io.rs",
    ] {
        let body = fs::read_to_string(src_dir.join(file)).expect("read class A module");
        assert!(
            !body.contains("crate::calibrate") && !body.contains("af_review_gate::calibrate"),
            "Class A module {file} must not import Class B calibrate"
        );
    }
}
