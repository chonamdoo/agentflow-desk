#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_review_gate::breaker::{
    BreakerCause, BreakerEvent, BreakerGuards, BreakerMetricsSnapshot, BreakerState,
    BreakerThresholds, SizeStratum, StratumB3Outcome, StratumFollowupThreshold,
    apply_breaker_to_eligibility_input, evaluate_breaker, snapshot_from_metrics_input,
};
use af_review_gate::eligibility::{
    EligibilityGuards, EligibilityInput, EligibilityReport, MergeEligibility, Principal,
    evaluate_eligibility,
};
use af_review_gate::judge::{CoverageTerminal, GateGuards, judge};
use af_review_gate::manifest::{ManifestBuildInput, ReviewManifest, build_manifest};
use af_review_gate::metrics::{MetricUnit, MetricsInput, UnitMetricsRecord};
use af_review_gate::policy::{DEFAULT_POLICY_REL_PATH, GateMode, GatePolicy, parse_policy_json};
use af_review_gate::rounds::RoundState;
use af_review_gate::shadow::{
    SHADOW_LINK_SCHEMA, SHADOW_RECORD_SCHEMA, ShadowEvalRecord, ShadowLinkResult,
    ShadowRecordResult, append_shadow_record, breaker_events_from_units,
    detect_same_provider_duplicate, normalize_provider_name, parse_metric_units_jsonl,
    parse_shadow_ledger_jsonl,
};
use af_review_gate::submission::{
    ClaimState, CoverageClaim, ReviewSubmission, ReviewerRef, Verdict,
};
use af_review_gate::tier::{RiskTier, classify_tier};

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
        "af-rg-shadow-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir temp repo");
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
    let out = cmd.output().expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_file(dir: &Path, rel: &str, content: &str, msg: &str, ts: i64) -> String {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(&path, content).expect("write file");
    run_git_at(dir, &["add", rel], Some(ts));
    run_git_at(dir, &["commit", "-m", msg], Some(ts));
    run_git_at(dir, &["rev-parse", "HEAD"], None)
}

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_af-review-gate")
}

fn clean_auto_unit_with_loc(id: &str, diff_loc: usize, followup_fix: bool) -> MetricUnit {
    UnitMetricsRecord {
        unit_id: id.to_string(),
        tier: RiskTier::Low,
        eligibility: Some(MergeEligibility::Auto),
        auto_merged: true,
        main_ci_red: Some(false),
        followup_fix_within_14d: followup_fix,
        review_evaluated: true,
        coverage_terminal: Some(CoverageTerminal::Complete),
        first_pass_approved: true,
        diff_loc: Some(diff_loc),
        outcome_resolved: Some(true),
        ..UnitMetricsRecord::default()
    }
}

#[test]
fn shadow_record_pins_base_blob_evaluates_would_be_auto_aligns_loc_and_respects_class_b_off() {
    let repo = new_temp_repo("record");
    let t0 = 1_762_000_000i64;
    let base_sha = commit_file(
        &repo.0,
        DEFAULT_POLICY_REL_PATH,
        r#"{"schema":1,"trusted_requesters":["human:alice"],"mode":"shadow"}"#,
        "chore: base shadow policy",
        t0,
    );
    let docs_sha = commit_file(
        &repo.0,
        "docs/readme.md",
        "# Guide\nline 1\nline 2\n",
        "docs: guide",
        t0 + 30,
    );
    let small_sha = commit_file(
        &repo.0,
        "src/small.rs",
        "pub fn small() -> i32 {\n    42\n}\n",
        "feat: small change",
        t0 + 60,
    );

    let mut large_body = String::new();
    for idx in 0..960 {
        large_body.push_str(&format!("pub fn f_{idx}() -> usize {{ {idx} }}\n"));
    }
    let large_sha = commit_file(
        &repo.0,
        "src/large.rs",
        &large_body,
        "feat: large change",
        t0 + 120,
    );
    let delete_only_sha = commit_file(
        &repo.0,
        "src/large.rs",
        "pub fn f_0() -> usize { 0 }\n",
        "refactor: trim large file",
        t0 + 180,
    );

    fs::write(
        repo.0.join(DEFAULT_POLICY_REL_PATH),
        r#"{"schema":1,"mode":"enforce"}"#,
    )
    .expect("tamper working tree policy");

    let ledger_path = repo.0.join("shadow-ledger.jsonl");

    let out_docs = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &docs_sha,
            "--policy",
            DEFAULT_POLICY_REL_PATH,
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--requested-by",
            "human:alice",
            "--reviewers",
            "claude:opus,codex:gpt",
            "--gate-decision",
            "accept",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-record docs");
    assert!(
        out_docs.status.success(),
        "shadow-record docs failed: {}",
        String::from_utf8_lossy(&out_docs.stderr)
    );
    let res_docs: ShadowRecordResult =
        serde_json::from_slice(&out_docs.stdout).expect("parse docs result");
    assert_eq!(res_docs.schema, SHADOW_RECORD_SCHEMA);
    assert!(!res_docs.disabled);
    assert_eq!(res_docs.mode, Some(GateMode::Shadow));
    assert!(!res_docs.merge_behavior_altered);
    let rec_docs = res_docs.record.expect("docs record");
    assert_eq!(rec_docs.mode, GateMode::Shadow);
    assert_eq!(rec_docs.tier, RiskTier::Low);
    assert_eq!(rec_docs.diff_loc, 0);
    assert_eq!(rec_docs.size_stratum, "small");
    assert_eq!(rec_docs.eligibility, MergeEligibility::Auto);
    assert!(rec_docs.would_be_auto);
    assert!(rec_docs.review_evaluated);
    assert_eq!(rec_docs.reviewer_pair_kind, "cross_provider");
    assert!(!rec_docs.same_provider_duplicate);
    assert_eq!(rec_docs.recorded_at_epoch_sec, t0 + 30);

    let default_decision_ledger = repo.0.join("default-decision.jsonl");
    let out_docs_default = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &docs_sha,
            "--policy",
            DEFAULT_POLICY_REL_PATH,
            "--ledger",
            default_decision_ledger
                .to_str()
                .expect("default ledger str"),
            "--requested-by",
            "human:alice",
            "--reviewers",
            "claude:opus,codex:gpt",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-record docs default gate decision");
    assert!(out_docs_default.status.success());
    let res_docs_default: ShadowRecordResult =
        serde_json::from_slice(&out_docs_default.stdout).expect("parse default decision result");
    let rec_docs_default = res_docs_default.record.expect("default decision record");
    assert_eq!(rec_docs_default.eligibility, MergeEligibility::HumanOnly);
    assert!(!rec_docs_default.would_be_auto);

    let out_small = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &docs_sha,
            "--head",
            &small_sha,
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--reviewers",
            "Claude:opus:s1,anthropic:sonnet:s2",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-record small");
    assert!(
        out_small.status.success(),
        "shadow-record small failed: {}",
        String::from_utf8_lossy(&out_small.stderr)
    );
    let res_small: ShadowRecordResult =
        serde_json::from_slice(&out_small.stdout).expect("parse shadow-record result");
    let rec_small = res_small.record.expect("small record");
    assert_eq!(rec_small.tier, RiskTier::Standard);
    assert_eq!(rec_small.size_stratum, "small");
    assert_eq!(rec_small.diff_loc, 3);
    assert_eq!(rec_small.mode, GateMode::Shadow);
    assert_eq!(rec_small.eligibility, MergeEligibility::HumanOnly);
    assert!(!rec_small.would_be_auto);
    assert!(rec_small.same_provider_duplicate);
    assert_eq!(rec_small.reviewer_pair_kind, "same_provider");
    assert_eq!(
        rec_small.normalized_providers,
        vec!["anthropic", "anthropic"]
    );
    assert!(!rec_small.merge_behavior_altered);

    let out_large = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &small_sha,
            "--head",
            &large_sha,
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--reviewers",
            "claude:opus,codex:gpt",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-record large");
    assert!(out_large.status.success());
    let res_large: ShadowRecordResult =
        serde_json::from_slice(&out_large.stdout).expect("parse large result");
    let rec_large = res_large.record.expect("large record");
    assert_eq!(rec_large.size_stratum, "large");
    assert_eq!(rec_large.diff_loc, 960);
    assert!(!rec_large.same_provider_duplicate);
    assert_eq!(rec_large.normalized_providers, vec!["anthropic", "openai"]);

    let out_del = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &large_sha,
            "--head",
            &delete_only_sha,
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-record delete-only");
    assert!(out_del.status.success());
    let res_del: ShadowRecordResult =
        serde_json::from_slice(&out_del.stdout).expect("parse delete-only result");
    let rec_del = res_del.record.expect("delete-only record");
    assert_eq!(rec_del.diff_loc, 0);
    assert_eq!(rec_del.size_stratum, "small");
    assert!(!rec_del.review_evaluated);
    assert_eq!(rec_del.reviewer_pair_kind, "none");

    let disk_policy = repo.0.join("external-policy.json");
    fs::write(&disk_policy, r#"{"schema":1,"mode":"enforce"}"#).expect("write disk policy");
    let out_abs = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &small_sha,
            "--policy",
            disk_policy.to_str().expect("disk policy str"),
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-record absolute policy");
    assert_eq!(out_abs.status.code(), Some(2));

    let ledger_records: Vec<ShadowEvalRecord> =
        parse_shadow_ledger_jsonl(&fs::read_to_string(&ledger_path).expect("read shadow ledger"))
            .expect("parse ledger jsonl");
    assert_eq!(ledger_records.len(), 4);

    let disabled_ledger = repo.0.join("disabled-ledger.jsonl");
    for env_key in ["AFDESK_B_OFF", "AF_B_OFF"] {
        let out_off = Command::new(bin_path())
            .args([
                "shadow-record",
                "--repo-root",
                repo.0.to_str().expect("repo str"),
                "--base",
                &base_sha,
                "--head",
                &small_sha,
                "--ledger",
                disabled_ledger.to_str().expect("disabled ledger str"),
                "--reviewers",
                "claude,claude",
            ])
            .env_remove("AFDESK_B_OFF")
            .env_remove("AF_B_OFF")
            .env(env_key, "1")
            .output()
            .expect("run shadow-record disabled");
        assert!(out_off.status.success());
        let res_off: ShadowRecordResult =
            serde_json::from_slice(&out_off.stdout).expect("parse disabled result");
        assert!(res_off.disabled);
        assert!(res_off.record.is_none());
        assert!(!disabled_ledger.exists());
    }
}

#[test]
fn eligibility_consumes_gate_mode_shadow_non_fatally_without_changing_merge_decision() {
    let repo = new_temp_repo("elig-mode");
    let t0 = 1_762_100_000i64;
    let base_sha = commit_file(
        &repo.0,
        DEFAULT_POLICY_REL_PATH,
        r#"{"schema":1,"trusted_requesters":["human:alice"],"mode":"shadow"}"#,
        "chore: shadow policy",
        t0,
    );
    let head_sha = commit_file(
        &repo.0,
        "docs/guide.md",
        "# Guide\nupdated\n",
        "docs: guide",
        t0 + 60,
    );

    let manifest_path = repo.0.join("manifest.json");
    let m_out = Command::new(bin_path())
        .args([
            "manifest",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &head_sha,
            "--out",
            manifest_path.to_str().expect("manifest str"),
        ])
        .output()
        .expect("run manifest");
    assert!(m_out.status.success());
    let manifest: ReviewManifest =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
            .expect("parse manifest");

    let sub = ReviewSubmission {
        reviewer: ReviewerRef {
            provider: "claude".to_string(),
            model: "test-model".to_string(),
            session: "sess-1".to_string(),
        },
        head_sha: head_sha.clone(),
        round: 1,
        verdict: Verdict::Approve,
        coverage: manifest
            .reviewable_paths()
            .into_iter()
            .map(|p| CoverageClaim {
                path: p.to_string(),
                state: ClaimState::Reviewed,
            })
            .collect(),
        findings: Vec::new(),
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "raw-sha".to_string(),
    };
    let sub_path = repo.0.join("sub.json");
    fs::write(
        &sub_path,
        serde_json::to_string_pretty(&sub).expect("serialize sub"),
    )
    .expect("write sub");

    let breaker_path = repo.0.join("breaker.json");
    fs::write(
        &breaker_path,
        serde_json::to_string(&vec![BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: BreakerMetricsSnapshot::healthy_default(),
        }])
        .expect("serialize breaker"),
    )
    .expect("write breaker");

    let baseline = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--current-head",
            &head_sha,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            breaker_path.to_str().expect("breaker str"),
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run eligibility baseline");
    assert_eq!(baseline.status.code(), Some(0));
    let baseline_report: EligibilityReport =
        serde_json::from_slice(&baseline.stdout).expect("parse baseline report");
    assert_eq!(baseline_report.eligibility, MergeEligibility::Auto);

    let ledger_path = repo.0.join("elig-shadow.jsonl");
    let with_shadow = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--current-head",
            &head_sha,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            breaker_path.to_str().expect("breaker str"),
            "--shadow-ledger",
            ledger_path.to_str().expect("ledger str"),
            "--reviewers",
            "claude:a,codex:b",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run eligibility with shadow");
    assert_eq!(with_shadow.status.code(), baseline.status.code());
    let shadow_report: EligibilityReport =
        serde_json::from_slice(&with_shadow.stdout).expect("parse shadow report");
    assert_eq!(shadow_report, baseline_report);

    let recorded =
        parse_shadow_ledger_jsonl(&fs::read_to_string(&ledger_path).expect("read ledger"))
            .expect("parse ledger");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].mode, GateMode::Shadow);
    assert_eq!(recorded[0].eligibility, MergeEligibility::Auto);
    assert!(recorded[0].would_be_auto);
    assert!(!recorded[0].same_provider_duplicate);
    assert!(!recorded[0].merge_behavior_altered);

    let unwritable_dir_ledger = repo.0.join("dir-not-file");
    fs::create_dir_all(&unwritable_dir_ledger).expect("create dir");
    let with_broken_shadow = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--current-head",
            &head_sha,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            breaker_path.to_str().expect("breaker str"),
            "--shadow-ledger",
            unwritable_dir_ledger.to_str().expect("dir ledger str"),
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run eligibility with failing shadow ledger");
    assert_eq!(with_broken_shadow.status.code(), Some(0));
    let non_fatal_report: EligibilityReport =
        serde_json::from_slice(&with_broken_shadow.stdout).expect("parse non-fatal report");
    assert_eq!(non_fatal_report, baseline_report);
    assert!(
        String::from_utf8_lossy(&with_broken_shadow.stderr).contains("non-fatal"),
        "expected non-fatal warning on stderr"
    );

    let off_ledger = repo.0.join("elig-shadow-off.jsonl");
    let with_off = Command::new(bin_path())
        .args([
            "eligibility",
            "--manifest",
            manifest_path.to_str().expect("manifest str"),
            "--submission",
            sub_path.to_str().expect("sub str"),
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--current-head",
            &head_sha,
            "--requested-by",
            "human:alice",
            "--breaker-events",
            breaker_path.to_str().expect("breaker str"),
            "--shadow-ledger",
            off_ledger.to_str().expect("off ledger str"),
        ])
        .env("AFDESK_B_OFF", "1")
        .output()
        .expect("run eligibility with AFDESK_B_OFF=1");
    assert_eq!(with_off.status.code(), Some(0));
    assert!(!off_ledger.exists());
}

#[test]
fn shadow_link_excludes_unmatched_and_immature_and_feeds_nonzero_shadow_breaker_window() {
    let repo = new_temp_repo("link");
    let t0 = 1_762_200_000i64;

    let base_sha = commit_file(
        &repo.0,
        DEFAULT_POLICY_REL_PATH,
        r#"{"schema":1,"trusted_requesters":["human:alice"],"tier":{"docs_only_globs":["src/calc.rs","**/*.md"]},"mode":"shadow"}"#,
        "chore: shadow policy",
        t0,
    );
    let buggy_sha = commit_file(
        &repo.0,
        "src/calc.rs",
        "pub fn calc(x: i32) -> i32 {\n    x + 1\n}\n",
        "feat(calc): add calc",
        t0 + 600,
    );
    let clean_sha = commit_file(
        &repo.0,
        "src/clean.rs",
        "pub fn clean() -> i32 {\n    7\n}\n",
        "feat(clean): add clean helper",
        t0 + 1_200,
    );

    let ledger_path = repo.0.join("ledger.jsonl");

    let out_buggy = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &base_sha,
            "--head",
            &buggy_sha,
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--requested-by",
            "human:alice",
            "--reviewers",
            "claude:a,codex:b",
            "--gate-decision",
            "accept",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("record shadow eligible commit");
    assert!(out_buggy.status.success());

    let out_clean = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &buggy_sha,
            "--head",
            &clean_sha,
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--reviewers",
            "claude:a,anthropic:b",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("record shadow human-only commit");
    assert!(out_clean.status.success());
    let _fix_sha = commit_file(
        &repo.0,
        "src/calc.rs",
        "pub fn calc(x: i32) -> i32 {\n    x.saturating_add(2)\n}\n",
        "fix(calc): handle overflow and offset",
        t0 + 86_400,
    );

    let immature_sha = commit_file(
        &repo.0,
        "src/recent.rs",
        "pub fn recent() -> i32 { 9 }\n",
        "feat(recent): immature window commit",
        t0 + 10 * 86_400,
    );
    let out_immature = Command::new(bin_path())
        .args([
            "shadow-record",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--base",
            &clean_sha,
            "--head",
            &immature_sha,
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("record immature commit");
    assert!(out_immature.status.success());

    let _tip_sha = commit_file(
        &repo.0,
        "src/later.rs",
        "pub fn later() -> i32 { 15 }\n",
        "feat(later): advance tip past 14d for early commits",
        t0 + 15 * 86_400,
    );

    append_shadow_record(
        &ledger_path,
        &ShadowEvalRecord {
            schema: SHADOW_RECORD_SCHEMA.to_string(),
            unit_id: "unmatched-unit".to_string(),
            base_sha: base_sha.clone(),
            head_sha: "0000000000000000000000000000000000000001".to_string(),
            policy_sha256: "abc".to_string(),
            mode: GateMode::Shadow,
            tier: RiskTier::Standard,
            diff_loc: 10,
            size_stratum: "small".to_string(),
            eligibility: MergeEligibility::HumanOnly,
            would_be_auto: false,
            eligibility_reasons: Vec::new(),
            reviewers: Vec::new(),
            normalized_providers: Vec::new(),
            reviewer_pair_kind: "none".to_string(),
            same_provider_duplicate: false,
            review_evaluated: false,
            recorded_at_epoch_sec: t0,
            merge_behavior_altered: false,
        },
    )
    .expect("append unmatched record");

    let units_path = repo.0.join("units.jsonl");
    let link_out1 = Command::new(bin_path())
        .args([
            "shadow-link",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--out-units",
            units_path.to_str().expect("units str"),
            "--base-ref",
            "main",
            "--max-commits",
            "50",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-link 1");
    assert!(
        link_out1.status.success(),
        "shadow-link failed: {}",
        String::from_utf8_lossy(&link_out1.stderr)
    );
    let link_res1: ShadowLinkResult =
        serde_json::from_slice(&link_out1.stdout).expect("parse shadow-link result");
    assert_eq!(link_res1.schema, SHADOW_LINK_SCHEMA);
    assert!(!link_res1.disabled);
    assert_eq!(link_res1.ledger_records, 4);
    assert_eq!(link_res1.linked_units, 2);
    assert_eq!(link_res1.followup_fix_true_count, 1);
    assert_eq!(link_res1.followup_fix_false_count, 1);
    assert_eq!(link_res1.unmatched_records, 1);
    assert_eq!(link_res1.pending_window_records, 1);
    assert_eq!(link_res1.skipped_attribution_errors, 0);

    let units_raw1 = fs::read_to_string(&units_path).expect("read units jsonl");
    let units = parse_metric_units_jsonl(&units_raw1).expect("parse units jsonl");
    assert_eq!(units.len(), 2);

    let buggy_unit = units
        .iter()
        .find(|u| u.unit_id == buggy_sha)
        .expect("buggy unit");
    assert!(buggy_unit.followup_fix_within_14d);
    assert!(buggy_unit.shadow_observation);
    assert!(buggy_unit.would_be_auto);
    assert_eq!(buggy_unit.outcome_resolved, Some(true));
    assert!(buggy_unit.review_evaluated);
    assert_eq!(
        buggy_unit.reviewer_pair_kind.as_deref(),
        Some("cross_provider")
    );
    assert!(!buggy_unit.same_provider_duplicate);
    assert_eq!(buggy_unit.merged_at_epoch_sec, Some(t0 + 600));
    assert_eq!(buggy_unit.diff_loc, Some(3));
    assert!(!buggy_unit.auto_merged);

    let clean_unit = units
        .iter()
        .find(|u| u.unit_id == clean_sha)
        .expect("clean unit");
    assert!(!clean_unit.followup_fix_within_14d);
    assert!(clean_unit.shadow_observation);
    assert!(!clean_unit.would_be_auto);
    assert_eq!(clean_unit.outcome_resolved, Some(true));
    assert!(clean_unit.review_evaluated);
    assert_eq!(
        clean_unit.reviewer_pair_kind.as_deref(),
        Some("same_provider")
    );
    assert!(clean_unit.same_provider_duplicate);
    assert_eq!(clean_unit.merged_at_epoch_sec, Some(t0 + 1_200));
    assert_eq!(clean_unit.diff_loc, Some(3));
    assert!(!clean_unit.auto_merged);
    let link_out2 = Command::new(bin_path())
        .args([
            "shadow-link",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--out-units",
            units_path.to_str().expect("units str"),
            "--base-ref",
            "main",
            "--max-commits",
            "50",
        ])
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .output()
        .expect("run shadow-link 2");
    assert!(link_out2.status.success());
    assert_eq!(
        units_raw1,
        fs::read_to_string(&units_path).expect("read units jsonl 2")
    );

    let default_thresholds = BreakerThresholds::default();
    let breaker_events = breaker_events_from_units(units.clone(), &default_thresholds, 1);
    let default_report = evaluate_breaker(
        &breaker_events,
        &default_thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(default_report.state, BreakerState::Closed);
    assert!(!default_report.stratified_b3_ready);
    assert_eq!(default_report.shadow_small_stratum_b3.window_total, 1);
    assert_eq!(default_report.shadow_small_stratum_b3.fixes, 1);
    assert_eq!(
        default_report.shadow_small_stratum_b3.outcome,
        StratumB3Outcome::InsufficientSamples
    );

    let unconfigured_min1 = BreakerThresholds {
        small_followup: StratumFollowupThreshold {
            baseline_bps: None,
            min_samples: 1,
            delta_bps: 1_000,
        },
        ..BreakerThresholds::default()
    };
    let unconfigured_report = evaluate_breaker(
        &breaker_events,
        &unconfigured_min1,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(unconfigured_report.state, BreakerState::Closed);
    assert_eq!(unconfigured_report.shadow_small_stratum_b3.window_total, 1);
    assert_eq!(
        unconfigured_report.shadow_small_stratum_b3.outcome,
        StratumB3Outcome::BaselineUnconfigured
    );

    let configured_min1 = BreakerThresholds {
        small_followup: StratumFollowupThreshold {
            baseline_bps: Some(2_400),
            min_samples: 1,
            delta_bps: 1_000,
        },
        ..BreakerThresholds::default()
    };
    let shadow_breached_report = evaluate_breaker(
        &breaker_events,
        &configured_min1,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(shadow_breached_report.state, BreakerState::Closed);
    assert!(shadow_breached_report.causes.is_empty());
    assert_eq!(
        shadow_breached_report.shadow_small_stratum_b3.window_total,
        1
    );
    assert_eq!(shadow_breached_report.shadow_small_stratum_b3.fixes, 1);
    assert_eq!(
        shadow_breached_report.shadow_small_stratum_b3.outcome,
        StratumB3Outcome::Breached
    );
    let disabled_units = repo.0.join("disabled-units.jsonl");
    let link_off = Command::new(bin_path())
        .args([
            "shadow-link",
            "--repo-root",
            repo.0.to_str().expect("repo str"),
            "--ledger",
            ledger_path.to_str().expect("ledger str"),
            "--out-units",
            disabled_units.to_str().expect("disabled units str"),
        ])
        .env("AFDESK_B_OFF", "1")
        .output()
        .expect("run shadow-link disabled");
    assert!(link_off.status.success());
    let off_res: ShadowLinkResult =
        serde_json::from_slice(&link_off.stdout).expect("parse disabled link result");
    assert!(off_res.disabled);
    assert!(!disabled_units.exists());
}

#[test]
fn stratified_b3_supports_unconfigured_and_configured_baselines_and_excludes_unresolved() {
    let default_thresholds = BreakerThresholds::default();
    assert_eq!(default_thresholds.small_followup.baseline_bps, None);
    assert_eq!(default_thresholds.large_followup.baseline_bps, None);

    let large_only_units: Vec<MetricUnit> = (0..100)
        .map(|idx| clean_auto_unit_with_loc(&format!("lg-unconf-{idx}"), 1_500, idx < 50))
        .collect();
    let snap_unconf = snapshot_from_metrics_input(
        &MetricsInput {
            units: large_only_units,
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &default_thresholds,
    );
    let rep_unconf = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: snap_unconf,
        }],
        &default_thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_unconf.state, BreakerState::Closed);
    assert!(!rep_unconf.stratified_b3_ready);
    assert_eq!(
        rep_unconf.large_stratum_b3.outcome,
        StratumB3Outcome::BaselineUnconfigured
    );

    let configured_thresholds = BreakerThresholds {
        small_followup: StratumFollowupThreshold {
            baseline_bps: Some(2_400),
            min_samples: 100,
            delta_bps: 1_000,
        },
        large_followup: StratumFollowupThreshold {
            baseline_bps: Some(4_600),
            min_samples: 100,
            delta_bps: 1_000,
        },
        ..BreakerThresholds::default()
    };

    let mut small_regressed_units: Vec<MetricUnit> = (0..100)
        .map(|idx| clean_auto_unit_with_loc(&format!("small-{idx}"), 120, idx < 35))
        .collect();
    let mut unresolved_unit = clean_auto_unit_with_loc("small-unresolved", 120, false);
    unresolved_unit.outcome_resolved = Some(false);
    small_regressed_units.push(unresolved_unit);
    small_regressed_units.push(clean_auto_unit_with_loc("large-only-1", 1_500, true));

    let snap_small = snapshot_from_metrics_input(
        &MetricsInput {
            units: small_regressed_units,
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &configured_thresholds,
    );
    assert_eq!(snap_small.small_followup_window, 100);
    assert_eq!(snap_small.small_followup_fixes, 35);
    assert_eq!(snap_small.large_followup_window, 1);
    assert_eq!(snap_small.large_followup_fixes, 1);

    let rep_small = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: snap_small,
        }],
        &configured_thresholds,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_small.state, BreakerState::Open);
    assert!(!rep_small.stratified_b3_ready);
    assert_eq!(
        rep_small.small_stratum_b3.outcome,
        StratumB3Outcome::Breached
    );
    assert_eq!(
        rep_small.large_stratum_b3.outcome,
        StratumB3Outcome::InsufficientSamples
    );
    assert_eq!(
        rep_small.causes,
        vec![BreakerCause::StratifiedFollowupFixRateExceeded {
            stratum: SizeStratum::Small,
            fixes: 35,
            window_total: 100,
            baseline_bps: 2_400,
            max_delta_bps: 1_000,
        }]
    );

    let policy = GatePolicy {
        trusted_requesters: vec!["human:alice".to_string()],
        mode: GateMode::Shadow,
        ..GatePolicy::default()
    };
    let diff = "diff --git a/docs/guide.md b/docs/guide.md\nindex 1111111..2222222 100644\n--- a/docs/guide.md\n+++ b/docs/guide.md\n@@ -1,2 +1,3 @@\n first\n+updated\n last\n";
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: "base000",
        head_sha: "head000",
        range_base_sha: "base000",
        round: 1,
        diff_text: diff,
        expected_paths: None,
        diff_truncated: false,
        policy: &policy,
        policy_sha256: None,
    });
    let sub = ReviewSubmission {
        reviewer: ReviewerRef {
            provider: "claude".to_string(),
            model: "test-model".to_string(),
            session: "sess-1".to_string(),
        },
        head_sha: "head000".to_string(),
        round: 1,
        verdict: Verdict::Approve,
        coverage: manifest
            .reviewable_paths()
            .into_iter()
            .map(|p| CoverageClaim {
                path: p.to_string(),
                state: ClaimState::Reviewed,
            })
            .collect(),
        findings: Vec::new(),
        responses: Vec::new(),
        escalate: None,
        requested_at: None,
        submitted_at: None,
        raw_sha256: "sub-sha".to_string(),
    };
    let gate_report = judge(
        &manifest,
        &sub,
        &RoundState::default(),
        &GateGuards::default(),
    );
    let mut elig_input = EligibilityInput {
        manifest_sha256: manifest.canonical_sha256(),
        manifest_policy_sha256: manifest.policy_sha256.clone(),
        manifest_head_sha: manifest.head_sha.clone(),
        current_head_sha: "head000".to_string(),
        tier_outcome: classify_tier(&manifest, &policy),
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
        trusted_requesters: policy.trusted_requesters.clone(),
    };
    apply_breaker_to_eligibility_input(&mut elig_input, &rep_small);
    let elig_rep = evaluate_eligibility(&elig_input, &EligibilityGuards::default());
    assert_eq!(elig_rep.eligibility, MergeEligibility::HumanOnly);
    assert_eq!(policy.mode, GateMode::Shadow);

    let custom = BreakerThresholds {
        small_followup: StratumFollowupThreshold {
            baseline_bps: Some(2_000),
            min_samples: 25,
            delta_bps: 500,
        },
        large_followup: StratumFollowupThreshold {
            baseline_bps: Some(4_000),
            min_samples: 25,
            delta_bps: 500,
        },
        ..BreakerThresholds::default()
    };
    assert!(custom.validate().is_ok());

    let under_min_units: Vec<MetricUnit> = (0..10)
        .map(|idx| clean_auto_unit_with_loc(&format!("u-{idx}"), 949, true))
        .collect();
    let snap_under = snapshot_from_metrics_input(
        &MetricsInput {
            units: under_min_units,
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &custom,
    );
    let rep_under = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: snap_under,
        }],
        &custom,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_under.state, BreakerState::Closed);
    assert!(!rep_under.stratified_b3_ready);
    assert_eq!(
        rep_under.small_stratum_b3.outcome,
        StratumB3Outcome::InsufficientSamples
    );
    assert_eq!(
        rep_under.large_stratum_b3.outcome,
        StratumB3Outcome::InsufficientSamples
    );

    let mut large_regressed_units: Vec<MetricUnit> = (0..25)
        .map(|idx| clean_auto_unit_with_loc(&format!("sm-{idx}"), 949, idx < 5))
        .collect();
    for idx in 0..25 {
        large_regressed_units.push(clean_auto_unit_with_loc(
            &format!("lg-{idx}"),
            950,
            idx < 12,
        ));
    }
    let snap_large = snapshot_from_metrics_input(
        &MetricsInput {
            units: large_regressed_units,
            extra_findings: Vec::new(),
            clean_change_samples: None,
        },
        &custom,
    );
    let rep_large = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: snap_large,
        }],
        &custom,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_large.state, BreakerState::Open);
    assert_eq!(
        rep_large.small_stratum_b3.outcome,
        StratumB3Outcome::Healthy
    );
    assert_eq!(
        rep_large.large_stratum_b3.outcome,
        StratumB3Outcome::Breached
    );
    assert!(!rep_large.stratified_b3_ready);
    assert_eq!(
        rep_large.causes,
        vec![BreakerCause::StratifiedFollowupFixRateExceeded {
            stratum: SizeStratum::Large,
            fixes: 12,
            window_total: 25,
            baseline_bps: 4_000,
            max_delta_bps: 500,
        }]
    );

    let mut invalid_snap = BreakerMetricsSnapshot::healthy_default();
    invalid_snap.small_followup_window = 5;
    invalid_snap.small_followup_fixes = 6;
    let rep_invalid = evaluate_breaker(
        &[BreakerEvent::InputObserved {
            generation: 1,
            metrics_snapshot: invalid_snap,
        }],
        &custom,
        None,
        &BreakerGuards::default(),
    );
    assert_eq!(rep_invalid.state, BreakerState::Open);
    assert_eq!(
        rep_invalid.small_stratum_b3.outcome,
        StratumB3Outcome::InvalidCounts
    );
    assert!(rep_invalid.causes.iter().any(|c| {
        matches!(
            c,
            BreakerCause::InvalidSnapshotCounts { field, .. } if field == "small_followup_fixes"
        )
    }));

    let legacy_unit: MetricUnit = serde_json::from_str(r#"{"unit_id":"legacy-1"}"#)
        .expect("legacy unit without diff_loc must deserialize");
    assert_eq!(legacy_unit.diff_loc, None);
    assert!(!legacy_unit.shadow_observation);
    assert_eq!(legacy_unit.outcome_resolved, None);

    let legacy_policy = parse_policy_json(r#"{"schema":1}"#).expect("legacy policy parses");
    assert_eq!(legacy_policy.mode, GateMode::Shadow);
    assert_eq!(legacy_policy.breaker.small_followup.baseline_bps, None);
    assert_eq!(legacy_policy.breaker.large_followup.baseline_bps, None);
}

#[test]
fn provider_normalization_and_same_provider_duplicate_detection_cover_aliases() {
    assert_eq!(normalize_provider_name(" Claude:opus-4 "), "anthropic");
    assert_eq!(normalize_provider_name("anthropic/sonnet"), "anthropic");
    assert_eq!(normalize_provider_name("CODEX/gpt-5"), "openai");
    assert_eq!(normalize_provider_name("openai:o3"), "openai");
    assert_eq!(normalize_provider_name("agy:pro"), "google");
    assert_eq!(normalize_provider_name("gemini/2.5"), "google");
    assert_eq!(normalize_provider_name("   "), "");

    let (provs_claude_alias, dup_claude) =
        detect_same_provider_duplicate(&["Claude:r1".to_string(), "anthropic/r2".to_string()]);
    assert!(dup_claude);
    assert_eq!(provs_claude_alias, vec!["anthropic", "anthropic"]);

    let (provs_openai_alias, dup_openai) =
        detect_same_provider_duplicate(&["codex:r1".to_string(), "openai/r2".to_string()]);
    assert!(dup_openai);
    assert_eq!(provs_openai_alias, vec!["openai", "openai"]);

    let (provs_google_alias, dup_google) =
        detect_same_provider_duplicate(&["agy:r1".to_string(), "gemini:r2".to_string()]);
    assert!(dup_google);
    assert_eq!(provs_google_alias, vec!["google", "google"]);

    let (provs_cross, cross_dup) =
        detect_same_provider_duplicate(&["claude:r1".to_string(), "codex:r2".to_string()]);
    assert!(!cross_dup);
    assert_eq!(provs_cross, vec!["anthropic", "openai"]);

    let (provs_single, single_dup) = detect_same_provider_duplicate(&["claude".to_string()]);
    assert!(!single_dup);
    assert_eq!(provs_single, vec!["anthropic"]);
}

#[test]
fn class_a_modules_never_import_class_b_shadow_attribute_or_calibrate() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let class_a_files = [
        "src/tier.rs",
        "src/judge.rs",
        "src/rounds.rs",
        "src/eligibility.rs",
        "src/disposition.rs",
        "src/position.rs",
        "src/conform.rs",
        "src/breaker.rs",
        "src/policy.rs",
        "src/manifest.rs",
        "src/metrics.rs",
    ];
    let forbidden_tokens = [
        "crate::shadow",
        "super::shadow",
        "mod shadow",
        "crate::attribute",
        "super::attribute",
        "crate::calibrate",
        "super::calibrate",
    ];
    for rel in class_a_files {
        let content = fs::read_to_string(manifest_dir.join(rel))
            .unwrap_or_else(|err| panic!("failed to read {rel}: {err}"));
        for token in forbidden_tokens {
            assert!(
                !content.contains(token),
                "Class A module {rel} must not import Class B token '{token}'"
            );
        }
    }
}
