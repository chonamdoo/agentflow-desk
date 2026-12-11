#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_review_gate::calibrate::{
    CALIBRATE_SCHEMA, CalibrateOptions, CalibrationVerdict, DEFAULT_LARGE_STRATUM_BASELINE_BPS,
    DEFAULT_SMALL_STRATUM_BASELINE_BPS, DEFAULT_STRATUM_MAX_DELTA_BPS, SHADOW_OBSERVATION_SCHEMA,
    StratifiedBreakerStatus, build_shadow_observation, calibrate_repo, distinct_provider_families,
    evaluate_stratified_followup_b3,
};
use af_review_gate::eligibility::{EligibilityReport, MergeEligibility};
use af_review_gate::policy::GateMode;
use af_review_gate::tier::RiskTier;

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

#[test]
fn calibrate_returns_inconclusive_below_min_samples_and_calibrated_above_never_recommending_relaxation()
 {
    let repo = new_temp_repo("cal");
    let t0 = 1_761_000_000i64;
    commit_file(
        &repo.0,
        "src/a.rs",
        "pub fn a() -> i32 { 1 }\n",
        "feat: a",
        t0,
    );
    commit_file(
        &repo.0,
        "src/a.rs",
        "pub fn a() -> i32 { 2 }\n",
        "fix: a",
        t0 + 86_400,
    );

    let default_rep = calibrate_repo(&repo.0, &CalibrateOptions::default()).expect("default cal");
    assert_eq!(default_rep.schema, CALIBRATE_SCHEMA);
    assert_eq!(default_rep.verdict, CalibrationVerdict::Inconclusive);
    assert!(!default_rep.relaxation_recommended);
    assert_eq!(
        default_rep.small_stratum_breaker.status,
        StratifiedBreakerStatus::InsufficientSamples
    );

    let small_opts = CalibrateOptions {
        min_samples: 2,
        ..CalibrateOptions::default()
    };
    let cal_rep = calibrate_repo(&repo.0, &small_opts).expect("calibrated");
    assert_eq!(cal_rep.verdict, CalibrationVerdict::Calibrated);
    assert!(!cal_rep.relaxation_recommended);
    assert!(cal_rep.small_stratum_breaker.tightens_qualification_only);
}

#[test]
fn shadow_observation_consumes_gate_mode_and_flags_same_provider_duplicate_reviews() {
    let report = EligibilityReport {
        eligibility: MergeEligibility::Auto,
        reasons: Vec::new(),
        head_sha: "abc1234".to_string(),
        tier: RiskTier::Low,
        breaker_inputs_sha256: None,
        breaker_trip_id: None,
    };

    let same_provider = build_shadow_observation(
        GateMode::Shadow,
        &report,
        120,
        &[
            "claude-opus-5-5".to_string(),
            "claude-sonnet-5-5".to_string(),
        ],
    );
    assert_eq!(same_provider.schema, SHADOW_OBSERVATION_SCHEMA);
    assert_eq!(same_provider.effective_action, "record_only_shadow");
    assert_eq!(same_provider.size_stratum, "small");
    assert_eq!(same_provider.distinct_provider_families, vec!["claude"]);
    assert!(!same_provider.provider_independence_ok);
    assert!(!same_provider.relaxation_applied);

    let enforced_same = build_shadow_observation(
        GateMode::Enforce,
        &report,
        1_200,
        &[
            "claude-opus-5-5".to_string(),
            "anthropic/claude-fable".to_string(),
        ],
    );
    assert_eq!(enforced_same.size_stratum, "large");
    assert_eq!(enforced_same.effective_action, "enforce_human_only");
    assert!(!enforced_same.provider_independence_ok);

    let enforced_cross = build_shadow_observation(
        GateMode::Enforce,
        &report,
        80,
        &["claude-opus-5-5".to_string(), "gemini-4-neon".to_string()],
    );
    assert_eq!(
        enforced_cross.distinct_provider_families,
        vec!["claude", "gemini"]
    );
    assert!(enforced_cross.provider_independence_ok);
    assert_eq!(enforced_cross.effective_action, "enforce_auto_eligible");
    assert_eq!(
        distinct_provider_families(&["gpt-6.2-astra".to_string(), "codex-cli".to_string()]),
        vec!["codex"]
    );
}

#[test]
fn stratified_b3_evaluates_small_and_large_strata_against_separate_baselines() {
    let small_ok = evaluate_stratified_followup_b3(
        "small",
        100,
        30,
        DEFAULT_SMALL_STRATUM_BASELINE_BPS,
        DEFAULT_STRATUM_MAX_DELTA_BPS,
        100,
    );
    assert_eq!(small_ok.status, StratifiedBreakerStatus::Healthy);
    assert_eq!(small_ok.threshold_bps, 3_400);

    let small_breach = evaluate_stratified_followup_b3(
        "small",
        100,
        35,
        DEFAULT_SMALL_STRATUM_BASELINE_BPS,
        DEFAULT_STRATUM_MAX_DELTA_BPS,
        100,
    );
    assert_eq!(small_breach.status, StratifiedBreakerStatus::Breached);

    let large_ok = evaluate_stratified_followup_b3(
        "large",
        100,
        50,
        DEFAULT_LARGE_STRATUM_BASELINE_BPS,
        DEFAULT_STRATUM_MAX_DELTA_BPS,
        100,
    );
    assert_eq!(large_ok.status, StratifiedBreakerStatus::Healthy);
    assert_eq!(large_ok.threshold_bps, 5_600);
}

#[test]
fn cli_calibrate_respects_class_b_off_and_rejects_zero_min_samples() {
    let repo = new_temp_repo("cli-cal");
    commit_file(
        &repo.0,
        "src/lib.rs",
        "pub fn x() {}\n",
        "feat: x",
        1_761_100_000,
    );

    let bin = env!("CARGO_BIN_EXE_af-review-gate");
    let bad = Command::new(bin)
        .args(["calibrate", "--repo-root"])
        .arg(&repo.0)
        .args(["--min-samples", "0"])
        .output()
        .expect("run bad");
    assert_eq!(bad.status.code(), Some(2));

    let off = Command::new(bin)
        .env("AFDESK_B_OFF", "1")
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
    ] {
        let body = fs::read_to_string(src_dir.join(file)).expect("read class A module");
        assert!(
            !body.contains("crate::calibrate") && !body.contains("af_review_gate::calibrate"),
            "Class A module {file} must not import Class B calibrate"
        );
    }
}
