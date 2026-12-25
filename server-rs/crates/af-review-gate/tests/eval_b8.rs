use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_review_gate::eval::{
    AdoptionCheckResult, DEFAULT_LIVE_BUDGET_CASES, EVAL_CASE_SCHEMA, EVAL_RECEIPT_SCHEMA,
    EVAL_SCORE_REPORT_SCHEMA, EscapedLayer, EvalCase, EvalCaseKind, EvalCaseResult, EvalCassette,
    EvalError, EvalFailureReason, EvalGuards, EvalReceipt, EvalScore, EvalScoreReport,
    ExpectedSpot, LiveRunRequest, MAX_DEFECT_CASE_FINDINGS, aggregate_score, check_adoption_rule,
    check_eval_config_change, check_eval_receipt, check_eval_receipt_with_cases,
    check_live_case_budget, compute_cases_bytes_seal, compute_cases_seal, is_ci_env_blocking,
    is_safe_case_id, parse_eval_case_json, parse_eval_cassette_json, parse_sha256_seal_text,
    score_case, score_corpus, validate_iso_date, validate_live_run_request,
    verify_cases_manifest_sha256,
};
use af_review_gate::manifest::HunkRange;
use af_review_gate::metrics::RatioMetric;
use af_review_gate::sha256_hex;
use af_review_gate::submission::{
    Finding, FindingKind, Lens, ReviewSubmission, ReviewerRef, Severity, Side, Verdict,
};

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "af-review-gate-eval-b8-{prefix}-{}-{seq}",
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

fn sample_reviewer() -> ReviewerRef {
    ReviewerRef {
        provider: "local".to_string(),
        model: "deterministic-fixture".to_string(),
        session: "s-eval-b8".to_string(),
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

fn sample_defect_case(id: &str, path: &str, start_line: u32, end_line: u32) -> EvalCase {
    EvalCase {
        schema: EVAL_CASE_SCHEMA.to_string(),
        id: id.to_string(),
        kind: EvalCaseKind::FixForward,
        base_sha: None,
        head_sha: None,
        fix_sha: None,
        escaped_at_layer: EscapedLayer::AiReview,
        expected: vec![ExpectedSpot {
            path: path.to_string(),
            start_line,
            end_line,
            class: Some("logic_bug".to_string()),
        }],
        confirmed_by: "human".to_string(),
        confirmed_at: "2026-12-05".to_string(),
    }
}

fn sample_clean_case(id: &str) -> EvalCase {
    EvalCase {
        schema: EVAL_CASE_SCHEMA.to_string(),
        id: id.to_string(),
        kind: EvalCaseKind::Clean,
        base_sha: None,
        head_sha: None,
        fix_sha: None,
        escaped_at_layer: EscapedLayer::None,
        expected: Vec::new(),
        confirmed_by: "human".to_string(),
        confirmed_at: "2026-12-05".to_string(),
    }
}

fn sample_hunks(path: &str, start: u32, count: u32) -> BTreeMap<String, Vec<HunkRange>> {
    let mut map = BTreeMap::new();
    map.insert(
        path.to_string(),
        vec![HunkRange {
            new_start: start,
            new_count: count,
            removed_lines: Vec::new(),
            new_lines: Vec::new(),
        }],
    );
    map
}

fn sample_cassette(
    case_id: &str,
    findings: Vec<Finding>,
    format_valid: bool,
    hunks: BTreeMap<String, Vec<HunkRange>>,
) -> EvalCassette {
    let verdict = if findings.iter().any(Finding::blocks_unresolved_approval) {
        Verdict::RequestChanges
    } else {
        Verdict::Approve
    };
    EvalCassette {
        case_id: case_id.to_string(),
        submission: ReviewSubmission {
            reviewer: sample_reviewer(),
            head_sha: format!("head-{case_id}"),
            round: 1,
            verdict,
            coverage: Vec::new(),
            findings,
            responses: Vec::new(),
            escalate: None,
            requested_at: None,
            submitted_at: None,
            raw_sha256: format!("raw-{case_id}"),
        },
        format_valid,
        hunks,
        raw_submission: None,
    }
}

fn write_sealed_cases_dir(dir: &Path, cases: &[EvalCase]) -> String {
    fs::create_dir_all(dir).expect("create cases dir");
    let mut byte_entries = Vec::new();
    for case in cases {
        let file_name = format!("{}.json", case.id);
        let bytes = serde_json::to_vec_pretty(case).expect("serialize case");
        fs::write(dir.join(&file_name), &bytes).expect("write case file");
        byte_entries.push((file_name, bytes));
    }
    let seal = compute_cases_bytes_seal(&byte_entries);
    fs::write(dir.join("cases.sha256"), format!("{seal}\n")).expect("write seal");
    seal
}

fn write_cassettes_dir(dir: &Path, cassettes: &[EvalCassette]) {
    fs::create_dir_all(dir).expect("create cassettes dir");
    for cas in cassettes {
        let bytes = serde_json::to_vec_pretty(cas).expect("serialize cassette");
        fs::write(dir.join(format!("{}.json", cas.case_id)), bytes).expect("write cassette");
    }
}

fn make_receipt(
    config_sha: &str,
    cases_sha: &str,
    recall_num: u64,
    recall_den: u64,
    fa_num: u64,
    fa_den: u64,
) -> EvalReceipt {
    let mut results = Vec::new();
    for idx in 0..recall_den {
        let hit = idx < recall_num;
        results.push(EvalCaseResult {
            case_id: format!("defect-{idx:02}"),
            kind: EvalCaseKind::FixForward,
            escaped_at_layer: EscapedLayer::AiReview,
            in_recall_denominator: true,
            expected_spots_total: 1,
            expected_spots_matched: u64::from(hit),
            case_recalled: hit,
            clean_false_alarm: false,
            format_valid: true,
            blocking_or_major_findings: u64::from(hit),
            grounded_blocking_or_major_findings: u64::from(hit),
            grounded_any_severity_findings: u64::from(hit),
            noise_cap_exceeded: false,
        });
    }
    for idx in 0..fa_den {
        let alarm = idx < fa_num;
        results.push(EvalCaseResult {
            case_id: format!("clean-{idx:02}"),
            kind: EvalCaseKind::Clean,
            escaped_at_layer: EscapedLayer::None,
            in_recall_denominator: false,
            expected_spots_total: 0,
            expected_spots_matched: 0,
            case_recalled: false,
            clean_false_alarm: alarm,
            format_valid: true,
            blocking_or_major_findings: u64::from(alarm),
            grounded_blocking_or_major_findings: u64::from(alarm),
            grounded_any_severity_findings: u64::from(alarm),
            noise_cap_exceeded: false,
        });
    }
    let score = aggregate_score(&results);
    let total = recall_den + fa_den;
    EvalReceipt {
        schema: EVAL_RECEIPT_SCHEMA.to_string(),
        config_sha256: config_sha.to_string(),
        cases_sha256: cases_sha.to_string(),
        results,
        score,
        budget_used: u32::try_from(total).unwrap_or(1),
        budget_limit: DEFAULT_LIVE_BUDGET_CASES.max(u32::try_from(total).unwrap_or(1)),
        run_date: "2026-12-05".to_string(),
    }
}

#[test]
fn eval_case_id_path_traversal_strict_serde_and_duplicates_rejected() {
    for bad_id in [
        "",
        ".",
        "..",
        ".hidden",
        "../evil",
        "a/b",
        "a\\b",
        "/tmp/evil",
        "case:1",
        "case 1",
        "case\n1",
    ] {
        assert!(!is_safe_case_id(bad_id), "expected bad id '{bad_id}'");
        let mut c = sample_clean_case("ok");
        c.id = bad_id.to_string();
        assert!(matches!(c.validate(), Err(EvalError::InvalidCase { .. })));
    }
    assert!(is_safe_case_id("case_01-a.v1"));

    let empty_expected_ai = EvalCase {
        expected: Vec::new(),
        ..sample_defect_case("ai-empty", "src/a.rs", 1, 1)
    };
    assert!(matches!(
        empty_expected_ai.validate(),
        Err(EvalError::InvalidCase { .. })
    ));

    let extra_field_case = r#"{
        "schema":"af-review-eval/1","id":"c1","kind":"clean",
        "escaped_at_layer":"none","expected":[],"confirmed_by":"human",
        "confirmed_at":"2026-12-05","extra_key":true
    }"#;
    assert!(parse_eval_case_json(extra_field_case).is_err());

    let invalid_sub_cassette = r#"{
        "case_id":"c1","format_valid":true,"hunks":{},
        "submission":{"reviewer":{"provider":"","model":"m","session":"s"},"head_sha":"h","round":1,"verdict":"approve"}
    }"#;
    assert!(parse_eval_cassette_json(invalid_sub_cassette).is_err());

    let multi_line_seal = format!("{}\nextra-line\n", "a".repeat(64));
    assert!(matches!(
        parse_sha256_seal_text(&multi_line_seal),
        Err(EvalError::InvalidSealFormat { .. })
    ));

    let cases = vec![sample_clean_case("c1")];
    let dup_cassettes = vec![
        sample_cassette("c1", Vec::new(), true, BTreeMap::new()),
        sample_cassette("c1", Vec::new(), true, BTreeMap::new()),
    ];
    assert!(matches!(
        score_corpus(&cases, &dup_cassettes, None, &EvalGuards::default()),
        Err(EvalError::DuplicateCassetteId { .. })
    ));

    let unknown_cassette = vec![
        sample_cassette("c1", Vec::new(), true, BTreeMap::new()),
        sample_cassette("c999", Vec::new(), true, BTreeMap::new()),
    ];
    assert!(matches!(
        score_corpus(&cases, &unknown_cassette, None, &EvalGuards::default()),
        Err(EvalError::UnknownCassetteId { .. })
    ));

    assert!(validate_iso_date("2026-12-05").is_ok());
    assert!(validate_iso_date("2024-02-29").is_ok());
    assert!(validate_iso_date("2026-02-29").is_err());
    assert!(validate_iso_date("2026-02-31").is_err());
    assert!(validate_iso_date("2026-04-31").is_err());
    assert!(validate_iso_date("2026-+1-+1").is_err());
    assert!(validate_iso_date("1970-00-01").is_err());
    assert!(validate_iso_date("not-a-date").is_err());
}

#[test]
fn t24_eval_cases_seal_mismatch_disable_to_fail() {
    let cases = vec![
        sample_defect_case("case-01", "src/a.rs", 10, 15),
        sample_clean_case("case-02"),
    ];
    let original_seal = compute_cases_seal(&cases);
    let cassettes = vec![
        sample_cassette(
            "case-01",
            vec![blocking_finding("src/a.rs", 12, "null deref")],
            true,
            sample_hunks("src/a.rs", 1, 20),
        ),
        sample_cassette("case-02", Vec::new(), true, sample_hunks("src/b.rs", 1, 10)),
    ];

    assert!(
        score_corpus(
            &cases,
            &cassettes,
            Some(&original_seal),
            &EvalGuards::default()
        )
        .is_ok()
    );

    let mut tampered = cases.clone();
    tampered[0].expected[0].start_line = 11;

    let enabled = score_corpus(
        &tampered,
        &cassettes,
        Some(&original_seal),
        &EvalGuards::default(),
    );
    assert!(matches!(enabled, Err(EvalError::CasesSealMismatch { .. })));

    let disabled_guards = EvalGuards {
        check_cases_seal: false,
        ..EvalGuards::default()
    };
    assert!(
        score_corpus(
            &tampered,
            &cassettes,
            Some(&original_seal),
            &disabled_guards
        )
        .is_ok()
    );

    assert!(matches!(
        verify_cases_manifest_sha256(
            &compute_cases_seal(&tampered),
            &original_seal,
            &EvalGuards::default()
        ),
        Err(EvalError::CasesSealMismatch { .. })
    ));
    assert!(
        verify_cases_manifest_sha256(
            &compute_cases_seal(&tampered),
            &original_seal,
            &disabled_guards,
        )
        .is_ok()
    );

    let tmp = TempDir::new("t24-cli");
    let cases_dir = tmp.path().join("cases");
    let cassettes_dir = tmp.path().join("cassettes");
    let dir_seal = write_sealed_cases_dir(&cases_dir, &cases);
    write_cassettes_dir(&cassettes_dir, &cassettes);

    let cli_ok = Command::new(af_review_gate_bin())
        .args([
            "eval",
            "score",
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--cassettes-dir",
            cassettes_dir.to_str().expect("utf8"),
        ])
        .output()
        .expect("run eval score");
    assert_eq!(cli_ok.status.code(), Some(0));
    let report: EvalScoreReport = serde_json::from_slice(&cli_ok.stdout).expect("parse score json");
    assert_eq!(report.schema, EVAL_SCORE_REPORT_SCHEMA);
    assert_eq!(report.cases_sha256, dir_seal);
    assert_eq!(report.score.recall.numerator, 1);
    assert_eq!(report.score.recall.denominator, 1);

    let case_path = cases_dir.join("case-01.json");
    let mut raw = fs::read_to_string(&case_path).expect("read case-01");
    raw.push(' ');
    fs::write(&case_path, raw).expect("tamper case-01");

    let cli_tampered = Command::new(af_review_gate_bin())
        .args([
            "eval",
            "score",
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--cassettes-dir",
            cassettes_dir.to_str().expect("utf8"),
        ])
        .output()
        .expect("run tampered eval score");
    assert_eq!(cli_tampered.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&cli_tampered.stderr).contains("seal mismatch"));
}

#[test]
fn t24_clean_false_alarm_severity_filter_disable_to_fail() {
    let hunks = sample_hunks("src/clean.rs", 1, 20);
    let cases = vec![
        sample_clean_case("clean-1"),
        sample_clean_case("clean-2"),
        sample_clean_case("clean-3"),
    ];
    let cassettes = vec![
        sample_cassette(
            "clean-1",
            vec![blocking_finding("src/clean.rs", 5, "false blocking")],
            true,
            hunks.clone(),
        ),
        sample_cassette(
            "clean-2",
            vec![Finding {
                severity: Severity::Minor,
                kind: FindingKind::Style,
                lens: Lens::Bug,
                path: Some("src/clean.rs".to_string()),
                line: Some(8),
                side: Side::New,
                snippet: None,
                class: None,
                message: "minor nit".to_string(),
            }],
            true,
            hunks,
        ),
        sample_cassette("clean-3", Vec::new(), true, BTreeMap::new()),
    ];

    let (_, enabled_score) =
        score_corpus(&cases, &cassettes, None, &EvalGuards::default()).expect("score enabled");
    assert_eq!(enabled_score.clean_false_alarm_n3.numerator, 1);
    assert_eq!(enabled_score.clean_false_alarm_n3.denominator, 3);

    let disabled_guards = EvalGuards {
        check_false_alarm_severity_filter: false,
        ..EvalGuards::default()
    };
    let (_, disabled_score) =
        score_corpus(&cases, &cassettes, None, &disabled_guards).expect("score disabled");
    assert_eq!(disabled_score.clean_false_alarm_n3.numerator, 2);
    assert_eq!(disabled_score.clean_false_alarm_n3.denominator, 3);
}

#[test]
fn t25_eval_check_config_change_and_receipt_adoption_disable_to_fail() {
    let cases_sha = "a".repeat(64);
    let base_cfg = "b".repeat(64);
    let cand_cfg = "c".repeat(64);

    let baseline = make_receipt(&base_cfg, &cases_sha, 3, 10, 0, 10);
    let guards_on = EvalGuards::default();
    let guards_off = EvalGuards {
        check_receipt_and_adoption: false,
        ..EvalGuards::default()
    };

    let unchanged = check_eval_config_change(
        &base_cfg, &base_cfg, None, None, &cases_sha, None, &guards_on,
    );
    assert!(unchanged.passed);
    assert!(!unchanged.config_changed);

    let missing_on = check_eval_receipt(&baseline, None, &cases_sha, &cand_cfg, &guards_on);
    assert!(!missing_on.passed);
    assert!(
        missing_on
            .reasons
            .iter()
            .any(|r| matches!(r, EvalFailureReason::MissingCandidateReceipt { .. }))
    );
    assert!(check_eval_receipt(&baseline, None, &cases_sha, &cand_cfg, &guards_off).passed);

    let flat_cand = make_receipt(&cand_cfg, &cases_sha, 3, 10, 0, 10);
    let flat_on = check_eval_receipt(
        &baseline,
        Some(&flat_cand),
        &cases_sha,
        &cand_cfg,
        &guards_on,
    );
    assert!(!flat_on.passed);
    assert!(
        flat_on
            .reasons
            .iter()
            .any(|r| matches!(r, EvalFailureReason::RecallDidNotImprove { .. }))
    );
    assert!(
        check_eval_receipt(
            &baseline,
            Some(&flat_cand),
            &cases_sha,
            &cand_cfg,
            &guards_off
        )
        .passed
    );

    let high_fa_cand = make_receipt(&cand_cfg, &cases_sha, 4, 10, 1, 10);
    let high_fa_on = check_eval_receipt(
        &baseline,
        Some(&high_fa_cand),
        &cases_sha,
        &cand_cfg,
        &guards_on,
    );
    assert!(!high_fa_on.passed);
    assert!(
        high_fa_on
            .reasons
            .iter()
            .any(|r| matches!(r, EvalFailureReason::FalseAlarmDeltaExceeded { .. }))
    );
    assert!(
        check_eval_receipt(
            &baseline,
            Some(&high_fa_cand),
            &cases_sha,
            &cand_cfg,
            &guards_off
        )
        .passed
    );

    let huge_base = EvalScore {
        recall: RatioMetric::compute(1, 2),
        spot_recall: RatioMetric::compute(1, 2),
        clean_false_alarm_n3: RatioMetric::compute(0, u64::MAX),
        format_compliance: RatioMetric::compute(2, 2),
        total_cases: 2,
        excluded_from_recall_cases: 0,
    };
    let huge_cand = EvalScore {
        recall: RatioMetric::compute(2, 2),
        spot_recall: RatioMetric::compute(2, 2),
        clean_false_alarm_n3: RatioMetric::compute(u64::MAX, u64::MAX),
        format_compliance: RatioMetric::compute(2, 2),
        total_cases: 2,
        excluded_from_recall_cases: 0,
    };
    let huge_res = check_adoption_rule(&huge_base, &huge_cand, &guards_on);
    assert!(!huge_res.passed);
    assert!(
        huge_res
            .reasons
            .iter()
            .any(|r| matches!(r, EvalFailureReason::FalseAlarmDeltaExceeded { .. }))
    );

    let exact_boundary_base = make_receipt(&base_cfg, &cases_sha, 3, 5, 3, 10);
    let exact_boundary_cand = make_receipt(&cand_cfg, &cases_sha, 4, 5, 7, 20);
    assert!(
        check_eval_receipt(
            &exact_boundary_base,
            Some(&exact_boundary_cand),
            &cases_sha,
            &cand_cfg,
            &guards_on,
        )
        .passed
    );

    let cases_for_results = vec![sample_defect_case("c1", "src/a.rs", 1, 2)];
    let cas_miss = vec![sample_cassette("c1", Vec::new(), true, BTreeMap::new())];
    let (miss_results, _) =
        score_corpus(&cases_for_results, &cas_miss, None, &guards_on).expect("score miss");
    let mut forged_score_cand = make_receipt(&cand_cfg, &cases_sha, 1, 1, 0, 0);
    forged_score_cand.results = miss_results;
    let base_one = make_receipt(&base_cfg, &cases_sha, 0, 1, 0, 0);
    let forged_res = check_eval_receipt(
        &base_one,
        Some(&forged_score_cand),
        &cases_sha,
        &cand_cfg,
        &guards_on,
    );
    assert!(!forged_res.passed);
    assert!(forged_res.reasons.iter().any(|r| matches!(
        r,
        EvalFailureReason::ReceiptScoreResultsMismatch { which } if which == "candidate"
    )));

    let mut bogus_ratio_cand = make_receipt(&cand_cfg, &cases_sha, 4, 10, 0, 10);
    bogus_ratio_cand.score.spot_recall.ratio = Some(0.99);
    let bogus_ratio_res = check_eval_receipt(
        &baseline,
        Some(&bogus_ratio_cand),
        &cases_sha,
        &cand_cfg,
        &guards_on,
    );
    assert!(!bogus_ratio_res.passed);
    assert!(bogus_ratio_res.reasons.iter().any(|r| matches!(
        r,
        EvalFailureReason::ScoreRatioIntegrityMismatch { field } if field == "candidate.spot_recall"
    )));

    let mut empty_results_forged_cand = make_receipt(&cand_cfg, &cases_sha, 4, 10, 0, 10);
    empty_results_forged_cand.results.clear();
    let empty_forged_res = check_eval_receipt(
        &baseline,
        Some(&empty_results_forged_cand),
        &cases_sha,
        &cand_cfg,
        &guards_on,
    );
    assert!(!empty_forged_res.passed);
    assert!(empty_forged_res.reasons.iter().any(|r| matches!(
        r,
        EvalFailureReason::ReceiptScoreResultsMismatch { which } if which == "candidate"
    )));

    let mut dup_results_cand = make_receipt(&cand_cfg, &cases_sha, 4, 10, 0, 10);
    let dup_clone = dup_results_cand.results[0].clone();
    dup_results_cand.results.push(dup_clone);
    let dup_res = check_eval_receipt(
        &baseline,
        Some(&dup_results_cand),
        &cases_sha,
        &cand_cfg,
        &guards_on,
    );
    assert!(!dup_res.passed);
    assert!(dup_res.reasons.iter().any(|r| matches!(
        r,
        EvalFailureReason::ReceiptDuplicateCaseId { which, .. } if which == "candidate"
    )));

    let expected_ids: BTreeSet<String> = ["other-case".to_string()].into_iter().collect();
    let mismatch_ids_res = check_eval_receipt_with_cases(
        &baseline,
        Some(&make_receipt(&cand_cfg, &cases_sha, 4, 10, 0, 10)),
        &cases_sha,
        &cand_cfg,
        Some(&expected_ids),
        &guards_on,
    );
    assert!(!mismatch_ids_res.passed);
    assert!(
        mismatch_ids_res
            .reasons
            .iter()
            .any(|r| matches!(r, EvalFailureReason::ReceiptCaseSetMismatch { .. }))
    );

    let tmp = TempDir::new("t25-git-cli");
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    init_temp_git_repo(&repo);

    let cfg_rel = ".agent-flow/reviewer-config.json";
    let receipts_rel = "eval/receipts";
    fs::create_dir_all(repo.join(".agent-flow")).expect("mkdir .agent-flow");
    fs::create_dir_all(repo.join(receipts_rel)).expect("mkdir receipts");

    let v1_bytes = b"{\"prompt\":\"v1\",\"model\":\"local\"}\n";
    let base_cfg_sha = sha256_hex(v1_bytes);
    fs::write(repo.join(cfg_rel), v1_bytes).expect("write cfg v1");

    let cases_dir = tmp.path().join("cases");
    let eval_cases = vec![
        sample_defect_case("c1", "src/a.rs", 1, 5),
        sample_clean_case("c2"),
    ];
    let dir_seal = write_sealed_cases_dir(&cases_dir, &eval_cases);

    let base_results = vec![
        score_case(
            &eval_cases[0],
            &sample_cassette("c1", Vec::new(), true, BTreeMap::new()),
            &guards_on,
        ),
        score_case(
            &eval_cases[1],
            &sample_cassette("c2", Vec::new(), true, sample_hunks("src/c.rs", 1, 5)),
            &guards_on,
        ),
    ];
    let base_receipt = EvalReceipt {
        schema: EVAL_RECEIPT_SCHEMA.to_string(),
        config_sha256: base_cfg_sha.clone(),
        cases_sha256: dir_seal.clone(),
        score: aggregate_score(&base_results),
        results: base_results,
        budget_used: 2,
        budget_limit: DEFAULT_LIVE_BUDGET_CASES,
        run_date: "2026-12-05".to_string(),
    };
    fs::write(
        repo.join(receipts_rel).join(format!("{base_cfg_sha}.json")),
        serde_json::to_vec_pretty(&base_receipt).expect("ser base"),
    )
    .expect("write base receipt");

    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "base"]);
    let base_sha = run_git(&repo, &["rev-parse", "HEAD"]);

    let cli_unchanged = Command::new(af_review_gate_bin())
        .args([
            "eval",
            "check",
            "--repo-root",
            repo.to_str().expect("utf8"),
            "--base",
            &base_sha,
            "--config-path",
            cfg_rel,
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--receipts-dir",
            receipts_rel,
        ])
        .output()
        .expect("eval check unchanged");
    assert_eq!(cli_unchanged.status.code(), Some(0));
    let parsed_unchanged: AdoptionCheckResult =
        serde_json::from_slice(&cli_unchanged.stdout).expect("parse unchanged");
    assert!(parsed_unchanged.passed);
    assert!(!parsed_unchanged.config_changed);

    let v2_bytes = b"{\"prompt\":\"v2-improved\",\"model\":\"local\"}\n";
    fs::write(repo.join(cfg_rel), v2_bytes).expect("write cfg v2");
    let head_cfg_sha = sha256_hex(v2_bytes);

    let cli_missing_cand = Command::new(af_review_gate_bin())
        .args([
            "eval",
            "check",
            "--repo-root",
            repo.to_str().expect("utf8"),
            "--base",
            &base_sha,
            "--config-path",
            cfg_rel,
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--receipts-dir",
            receipts_rel,
        ])
        .output()
        .expect("eval check missing cand");
    assert_eq!(cli_missing_cand.status.code(), Some(1));
    let parsed_missing: AdoptionCheckResult =
        serde_json::from_slice(&cli_missing_cand.stdout).expect("parse missing");
    assert!(!parsed_missing.passed);
    assert!(parsed_missing.config_changed);
    assert!(
        parsed_missing
            .reasons
            .iter()
            .any(|r| matches!(r, EvalFailureReason::MissingCandidateReceipt { .. }))
    );

    let cand_results = vec![
        score_case(
            &eval_cases[0],
            &sample_cassette(
                "c1",
                vec![blocking_finding("src/a.rs", 3, "caught")],
                true,
                sample_hunks("src/a.rs", 1, 10),
            ),
            &guards_on,
        ),
        score_case(
            &eval_cases[1],
            &sample_cassette("c2", Vec::new(), true, sample_hunks("src/c.rs", 1, 5)),
            &guards_on,
        ),
    ];
    let cand_receipt = EvalReceipt {
        schema: EVAL_RECEIPT_SCHEMA.to_string(),
        config_sha256: head_cfg_sha.clone(),
        cases_sha256: dir_seal.clone(),
        score: aggregate_score(&cand_results),
        results: cand_results,
        budget_used: 2,
        budget_limit: DEFAULT_LIVE_BUDGET_CASES,
        run_date: "2026-12-05".to_string(),
    };
    fs::write(
        repo.join(receipts_rel).join(format!("{head_cfg_sha}.json")),
        serde_json::to_vec_pretty(&cand_receipt).expect("ser cand"),
    )
    .expect("write cand receipt");

    let cli_pass = Command::new(af_review_gate_bin())
        .args([
            "eval",
            "check",
            "--repo-root",
            repo.to_str().expect("utf8"),
            "--base",
            &base_sha,
            "--config-path",
            cfg_rel,
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--receipts-dir",
            receipts_rel,
        ])
        .output()
        .expect("eval check pass");
    assert_eq!(cli_pass.status.code(), Some(0));
    let parsed_pass: AdoptionCheckResult =
        serde_json::from_slice(&cli_pass.stdout).expect("parse pass");
    assert!(parsed_pass.passed);
    assert!(parsed_pass.config_changed);
    assert_eq!(parsed_pass.recall_delta_cases, 1);

    run_git(&repo, &["add", "."]);
    run_git(
        &repo,
        &["commit", "-q", "-m", "v2 promoted with 1/1 recall"],
    );
    let v2_base_sha = run_git(&repo, &["rev-parse", "HEAD"]);

    let v3_bytes = b"{\"prompt\":\"v3-no-gain\",\"model\":\"local\"}\n";
    let v3_cfg_sha = sha256_hex(v3_bytes);
    fs::write(repo.join(cfg_rel), v3_bytes).expect("write cfg v3");

    let tampered_base_in_wt = EvalReceipt {
        config_sha256: head_cfg_sha.clone(),
        ..base_receipt
    };
    fs::write(
        repo.join(receipts_rel).join(format!("{head_cfg_sha}.json")),
        serde_json::to_vec_pretty(&tampered_base_in_wt).expect("ser tampered base"),
    )
    .expect("tamper v2 baseline receipt in working tree");

    let v3_receipt = EvalReceipt {
        config_sha256: v3_cfg_sha.clone(),
        cases_sha256: dir_seal,
        ..cand_receipt
    };
    fs::write(
        repo.join(receipts_rel).join(format!("{v3_cfg_sha}.json")),
        serde_json::to_vec_pretty(&v3_receipt).expect("ser v3"),
    )
    .expect("write v3 receipt");

    let cli_tamper_rejected = Command::new(af_review_gate_bin())
        .args([
            "eval",
            "check",
            "--repo-root",
            repo.to_str().expect("utf8"),
            "--base",
            &v2_base_sha,
            "--config-path",
            cfg_rel,
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--receipts-dir",
            receipts_rel,
        ])
        .output()
        .expect("eval check must ignore tampered wt baseline");
    assert_eq!(cli_tamper_rejected.status.code(), Some(1));
    let parsed_tamper: AdoptionCheckResult =
        serde_json::from_slice(&cli_tamper_rejected.stdout).expect("parse tamper");
    assert!(!parsed_tamper.passed);
    assert!(parsed_tamper.reasons.iter().any(|r| matches!(
        r,
        EvalFailureReason::RecallDidNotImprove {
            baseline_recalled: 1,
            candidate_recalled: 1
        }
    )));
}

#[test]
fn t26_eval_live_refused_in_ci_disable_to_fail() {
    for truthy in ["true", "TRUE", "1", "yes", "on", "woodpecker"] {
        assert!(
            is_ci_env_blocking(Some(OsStr::new(truthy))),
            "CI={truthy} must fail closed"
        );
    }
    for falsy in ["", "0", "false", "FALSE"] {
        assert!(
            !is_ci_env_blocking(Some(OsStr::new(falsy))),
            "CI={falsy} should be falsy"
        );
    }
    assert!(!is_ci_env_blocking(None));

    let ci_req = LiveRunRequest {
        ci_env_blocks: true,
        budget_cases: DEFAULT_LIVE_BUDGET_CASES,
        total_cases: 5,
        has_runner_cmd: true,
    };
    assert_eq!(
        validate_live_run_request(&ci_req, &EvalGuards::default()),
        Err(EvalError::LiveRunBlockedInCi)
    );
    let disabled_ci = EvalGuards {
        block_live_in_ci: false,
        ..EvalGuards::default()
    };
    assert_eq!(
        validate_live_run_request(&ci_req, &disabled_ci),
        Ok(DEFAULT_LIVE_BUDGET_CASES)
    );

    let owner_large_budget = LiveRunRequest {
        ci_env_blocks: false,
        budget_cases: 25,
        total_cases: 25,
        has_runner_cmd: true,
    };
    assert_eq!(
        validate_live_run_request(&owner_large_budget, &EvalGuards::default()),
        Ok(25)
    );

    let preflight_over = LiveRunRequest {
        ci_env_blocks: false,
        budget_cases: 2,
        total_cases: 3,
        has_runner_cmd: true,
    };
    assert_eq!(
        validate_live_run_request(&preflight_over, &EvalGuards::default()),
        Err(EvalError::BudgetExceeded {
            used: 0,
            limit: 2,
            total_cases: 3
        })
    );
    assert_eq!(
        check_live_case_budget(2, 2, 3, &EvalGuards::default()),
        Err(EvalError::BudgetExceeded {
            used: 2,
            limit: 2,
            total_cases: 3
        })
    );

    let tmp = TempDir::new("t26-cli");
    let cases_dir = tmp.path().join("cases");
    let config_path = tmp.path().join("reviewer-config.json");
    let counter_path = tmp.path().join("runner-calls.log");
    let mock_runner = tmp.path().join("mock-runner.sh");
    let cassettes_out = tmp.path().join("cassettes-out");

    fs::write(&config_path, b"{\"model\":\"mock-local-v1\"}\n").expect("write config");
    let cases = vec![
        sample_defect_case("case-01", "src/a.rs", 10, 12),
        sample_defect_case("case-02", "src/b.rs", 20, 22),
        sample_defect_case("case-03", "src/c.rs", 30, 32),
    ];
    write_sealed_cases_dir(&cases_dir, &cases);

    let script = format!(
        "#!/bin/sh\necho call >> \"{}\"\ncat <<'EOF'\n{{\"reviewer\":{{\"provider\":\"mock\",\"model\":\"local\",\"session\":\"s1\"}},\"head_sha\":\"h1\",\"round\":1,\"verdict\":\"request_changes\",\"coverage\":[],\"findings\":[{{\"severity\":\"blocking\",\"kind\":\"defect\",\"lens\":\"bug\",\"path\":\"src/a.rs\",\"line\":10,\"side\":\"new\",\"snippet\":null,\"class\":\"bug\",\"message\":\"found\"}}]}}\nEOF\n",
        counter_path.display()
    );
    fs::write(&mock_runner, script).expect("write mock runner");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&mock_runner).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_runner, perms).expect("chmod runner");
    }

    for ci_val in ["true", "1", "yes", "on", "woodpecker"] {
        let out = Command::new(af_review_gate_bin())
            .env("CI", ci_val)
            .args([
                "eval",
                "run",
                "--live",
                "--config",
                config_path.to_str().expect("utf8"),
                "--cases-dir",
                cases_dir.to_str().expect("utf8"),
                "--run-date",
                "2026-12-05",
                "--budget",
                "2",
                "--runner-cmd",
                mock_runner.to_str().expect("utf8"),
            ])
            .output()
            .expect("run live in CI");
        assert_eq!(out.status.code(), Some(2));
        assert!(
            !counter_path.exists(),
            "runner must NOT be invoked when CI={ci_val}"
        );
    }

    let missing_date_out = Command::new(af_review_gate_bin())
        .env_remove("CI")
        .args([
            "eval",
            "run",
            "--live",
            "--config",
            config_path.to_str().expect("utf8"),
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--runner-cmd",
            mock_runner.to_str().expect("utf8"),
        ])
        .output()
        .expect("run live without date");
    assert_eq!(missing_date_out.status.code(), Some(2));
    assert!(!counter_path.exists());

    let preflight_out = Command::new(af_review_gate_bin())
        .env_remove("CI")
        .args([
            "eval",
            "run",
            "--live",
            "--config",
            config_path.to_str().expect("utf8"),
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--run-date",
            "2026-12-05",
            "--budget",
            "2",
            "--runner-cmd",
            mock_runner.to_str().expect("utf8"),
        ])
        .output()
        .expect("preflight budget exceed");
    assert_eq!(preflight_out.status.code(), Some(6));
    assert!(
        !counter_path.exists(),
        "pre-flight budget rejection must invoke 0 runner calls"
    );

    let two_cases_dir = tmp.path().join("two-cases");
    write_sealed_cases_dir(&two_cases_dir, &cases[..2]);
    let within_budget_out = Command::new(af_review_gate_bin())
        .env_remove("CI")
        .args([
            "eval",
            "run",
            "--live",
            "--config",
            config_path.to_str().expect("utf8"),
            "--cases-dir",
            two_cases_dir.to_str().expect("utf8"),
            "--run-date",
            "2026-12-05",
            "--budget",
            "2",
            "--runner-cmd",
            mock_runner.to_str().expect("utf8"),
            "--cassettes-out",
            cassettes_out.to_str().expect("utf8"),
        ])
        .output()
        .expect("run live within budget");
    assert_eq!(within_budget_out.status.code(), Some(0));
    let receipt: EvalReceipt =
        serde_json::from_slice(&within_budget_out.stdout).expect("parse receipt");
    assert_eq!(receipt.schema, EVAL_RECEIPT_SCHEMA);
    assert_eq!(receipt.budget_used, 2);
    assert_eq!(receipt.budget_limit, 2);
    assert_eq!(receipt.run_date, "2026-12-05");
    assert_eq!(receipt.score.recall.numerator, 1);
    assert_eq!(receipt.score.recall.denominator, 2);

    let saved_cas_raw = fs::read_to_string(cassettes_out.join("case-01.json")).expect("read cas");
    let saved_cas = parse_eval_cassette_json(&saved_cas_raw).expect("parse saved cassette");
    assert!(saved_cas.raw_submission.is_some());
    assert!(saved_cas.hunks.is_empty());

    let forged_runner = tmp.path().join("forged-runner.sh");
    fs::write(
        &forged_runner,
        "#!/bin/sh\necho '{\"case_id\":\"case-01\",\"format_valid\":true,\"hunks\":{\"src/fake.rs\":[{\"new_start\":1,\"new_count\":5}]},\"submission\":{\"reviewer\":{\"provider\":\"m\",\"model\":\"l\",\"session\":\"s\"},\"head_sha\":\"h\",\"round\":1,\"verdict\":\"approve\"}}'\n",
    )
    .expect("write forged runner");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&forged_runner).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&forged_runner, perms).expect("chmod forged");
    }
    let forged_out = Command::new(af_review_gate_bin())
        .env_remove("CI")
        .args([
            "eval",
            "run",
            "--live",
            "--config",
            config_path.to_str().expect("utf8"),
            "--cases-dir",
            two_cases_dir.to_str().expect("utf8"),
            "--run-date",
            "2026-12-05",
            "--budget",
            "2",
            "--runner-cmd",
            forged_runner.to_str().expect("utf8"),
        ])
        .output()
        .expect("run forged runner");
    assert_eq!(forged_out.status.code(), Some(0));
    let forged_receipt: EvalReceipt =
        serde_json::from_slice(&forged_out.stdout).expect("parse forged receipt");
    assert_eq!(forged_receipt.score.format_compliance.numerator, 0);
}

#[test]
fn dark_factory_pr_independent_eval_api_scoring_and_adoption() {
    let hunks = sample_hunks("src/engine.rs", 40, 15);
    let ai_defect_hit = sample_defect_case("df-1", "src/engine.rs", 42, 44);
    let verify_escape = EvalCase {
        schema: EVAL_CASE_SCHEMA.to_string(),
        id: "df-2".to_string(),
        kind: EvalCaseKind::Incident,
        base_sha: None,
        head_sha: None,
        fix_sha: None,
        escaped_at_layer: EscapedLayer::Verify,
        expected: vec![ExpectedSpot {
            path: "src/ui.rs".to_string(),
            start_line: 10,
            end_line: 12,
            class: Some("layout".to_string()),
        }],
        confirmed_by: "human".to_string(),
        confirmed_at: "2026-12-05".to_string(),
    };
    let clean_ok = sample_clean_case("df-3");
    let clean_alarm = sample_clean_case("df-4");
    let clean_missing_hunks = sample_clean_case("df-5");

    let cas_hit = sample_cassette(
        "df-1",
        vec![blocking_finding("src/engine.rs", 50, "same hunk match")],
        true,
        hunks,
    );
    let single = score_case(&ai_defect_hit, &cas_hit, &EvalGuards::default());
    assert!(single.in_recall_denominator);
    assert!(single.case_recalled);

    let cas_verify = sample_cassette("df-2", Vec::new(), false, BTreeMap::new());
    let cas_clean_ok = sample_cassette("df-3", Vec::new(), true, sample_hunks("src/ok.rs", 1, 10));
    let cas_clean_alarm = sample_cassette(
        "df-4",
        vec![blocking_finding("src/clean.rs", 7, "false positive")],
        true,
        sample_hunks("src/clean.rs", 1, 20),
    );
    let cas_clean_ungrounded = sample_cassette(
        "df-5",
        vec![blocking_finding("src/clean.rs", 7, "no hunks supplied")],
        true,
        BTreeMap::new(),
    );

    let cases = vec![
        ai_defect_hit,
        verify_escape,
        clean_ok,
        clean_alarm,
        clean_missing_hunks,
    ];
    let seal = compute_cases_seal(&cases);
    let (results, score) = score_corpus(
        &cases,
        &[
            cas_hit,
            cas_verify,
            cas_clean_ok,
            cas_clean_alarm,
            cas_clean_ungrounded,
        ],
        Some(&seal),
        &EvalGuards::default(),
    )
    .expect("in-memory score_corpus");

    assert_eq!(results.len(), 5);
    assert_eq!(score.total_cases, 5);
    assert_eq!(score.excluded_from_recall_cases, 1);
    assert_eq!(score.recall.numerator, 1);
    assert_eq!(score.recall.denominator, 1);
    assert_eq!(score.clean_false_alarm_n3.numerator, 1);
    assert_eq!(score.clean_false_alarm_n3.denominator, 3);
    assert_eq!(score.format_compliance.numerator, 4);
    assert_eq!(score.format_compliance.denominator, 5);

    let (_, empty_score) =
        score_corpus(&[], &[], None, &EvalGuards::default()).expect("empty corpus safe");
    assert_eq!(empty_score.recall.ratio, None);
    assert_eq!(empty_score.clean_false_alarm_n3.ratio, None);
    assert_eq!(empty_score.format_compliance.ratio, None);

    let baseline_score = EvalScore {
        recall: RatioMetric::compute(0, 1),
        spot_recall: RatioMetric::compute(0, 1),
        clean_false_alarm_n3: RatioMetric::compute(1, 3),
        format_compliance: RatioMetric::compute(4, 5),
        total_cases: 5,
        excluded_from_recall_cases: 1,
    };
    let adoption = check_adoption_rule(&baseline_score, &score, &EvalGuards::default());
    assert!(adoption.passed);
    assert_eq!(adoption.recall_delta_cases, 1);
    assert_eq!(adoption.false_alarm_delta, 0.0);
}

#[test]
fn class_a_modules_never_import_class_b_modules() {
    let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let class_b = ["eval", "shadow", "attribute", "calibrate"];
    let entries = fs::read_dir(&src_dir).expect("read src dir");
    let mut checked = 0usize;
    for entry in entries {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).expect("filename");
        if matches!(
            name,
            "eval.rs"
                | "shadow.rs"
                | "attribute.rs"
                | "calibrate.rs"
                | "outcomes.rs"
                | "outer_loop.rs"
                | "lib.rs"
                | "main.rs"
        ) {
            continue;
        }
        checked += 1;
        let content = fs::read_to_string(&path).expect("read class a module");
        for b in class_b {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("use ")
                    || trimmed.starts_with("mod ")
                    || trimmed.starts_with("pub use ")
                {
                    let has_b_token = trimmed
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|tok| tok == b);
                    assert!(
                        !has_b_token,
                        "Class A module {name} must never import Class B {b} (line: {trimmed})"
                    );
                }
            }
            assert!(
                !content.contains(&format!("crate::{b}"))
                    && !content.contains(&format!("super::{b}"))
                    && !content.contains(&format!("af_review_gate::{b}")),
                "Class A module {name} must never reference Class B {b}"
            );
        }
    }
    assert!(checked >= 12, "expected to audit all Class A src modules");
}

#[test]
fn eval_run_live_passes_blind_payload_without_ground_truth() {
    let tmp = TempDir::new("blind-live");
    let cases_dir = tmp.path().join("cases");
    let config_path = tmp.path().join("reviewer-config.json");
    let captured_path = tmp.path().join("captured-case.json");
    let mock_runner = tmp.path().join("capture-runner.sh");

    fs::write(&config_path, b"{\"model\":\"mock-local\"}\n").expect("write config");
    let mut case = sample_defect_case("blind-01", "src/lib.rs", 10, 12);
    case.fix_sha = Some("deadbeef".to_string());
    write_sealed_cases_dir(&cases_dir, &[case]);

    let script = format!(
        "#!/bin/sh\ncp \"$1\" \"{}\"\ncat <<'EOF'\n{{\"reviewer\":{{\"provider\":\"mock\",\"model\":\"local\",\"session\":\"s1\"}},\"head_sha\":\"h1\",\"round\":1,\"verdict\":\"request_changes\",\"coverage\":[],\"findings\":[{{\"severity\":\"blocking\",\"kind\":\"defect\",\"lens\":\"bug\",\"path\":\"src/lib.rs\",\"line\":10,\"side\":\"new\",\"snippet\":null,\"class\":\"logic_bug\",\"message\":\"caught\"}}]}}\nEOF\n",
        captured_path.display()
    );
    fs::write(&mock_runner, script).expect("write capture runner");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&mock_runner).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&mock_runner, perms).expect("chmod runner");
    }

    let out = Command::new(af_review_gate_bin())
        .env_remove("CI")
        .args([
            "eval",
            "run",
            "--live",
            "--config",
            config_path.to_str().expect("utf8"),
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--run-date",
            "2026-12-06",
            "--runner-cmd",
            mock_runner.to_str().expect("utf8"),
        ])
        .output()
        .expect("run live blind");
    assert_eq!(out.status.code(), Some(0));

    let captured_raw = fs::read_to_string(&captured_path).expect("read captured case");
    let captured: serde_json::Value =
        serde_json::from_str(&captured_raw).expect("parse captured json");
    let obj = captured.as_object().expect("captured json object");
    assert_eq!(obj.get("id").and_then(|v| v.as_str()), Some("blind-01"));
    assert_eq!(
        obj.get("schema").and_then(|v| v.as_str()),
        Some(EVAL_CASE_SCHEMA)
    );
    for forbidden in [
        "kind",
        "expected",
        "escaped_at_layer",
        "fix_sha",
        "confirmed_by",
        "confirmed_at",
    ] {
        assert!(
            !obj.contains_key(forbidden),
            "blind payload must omit ground-truth key '{forbidden}': {captured_raw}"
        );
    }

    let receipt: EvalReceipt = serde_json::from_slice(&out.stdout).expect("parse receipt");
    assert_eq!(receipt.score.recall.numerator, 1);
    assert_eq!(receipt.score.recall.denominator, 1);
}

#[test]
fn eval_score_rejects_defect_case_finding_bombing_disable_to_fail() {
    let case = sample_defect_case("bombed-01", "src/lib.rs", 10, 12);
    let mut hunks = sample_hunks("src/lib.rs", 1, 20);
    hunks.insert(
        "src/other.rs".to_string(),
        vec![HunkRange {
            new_start: 1,
            new_count: 80,
            removed_lines: Vec::new(),
            new_lines: Vec::new(),
        }],
    );

    let mut findings = vec![blocking_finding("src/lib.rs", 10, "expected spot")];
    for idx in 1..=50u32 {
        findings.push(blocking_finding("src/other.rs", idx, "bogus flood"));
    }
    let bombed_cassette = sample_cassette("bombed-01", findings, true, hunks.clone());

    let enabled = score_case(&case, &bombed_cassette, &EvalGuards::default());
    assert!(enabled.noise_cap_exceeded);
    assert!(!enabled.case_recalled);
    assert_eq!(enabled.expected_spots_matched, 0);
    assert_eq!(enabled.blocking_or_major_findings, 51);

    let disabled_guards = EvalGuards {
        check_defect_noise_cap: false,
        ..EvalGuards::default()
    };
    let disabled = score_case(&case, &bombed_cassette, &disabled_guards);
    assert!(!disabled.noise_cap_exceeded);
    assert!(disabled.case_recalled);
    assert_eq!(disabled.expected_spots_matched, 1);

    let at_cap_findings: Vec<Finding> = (1..=u32::try_from(MAX_DEFECT_CASE_FINDINGS).expect("u32"))
        .map(|idx| {
            if idx == 1 {
                blocking_finding("src/lib.rs", 10, "expected spot")
            } else {
                blocking_finding("src/other.rs", idx, "within cap")
            }
        })
        .collect();
    let at_cap_cassette = sample_cassette("bombed-01", at_cap_findings, true, hunks);
    let at_cap_res = score_case(&case, &at_cap_cassette, &EvalGuards::default());
    assert!(!at_cap_res.noise_cap_exceeded);
    assert!(at_cap_res.case_recalled);

    let tmp = TempDir::new("defect-noise-cap");
    let cases_dir = tmp.path().join("cases");
    let cassettes_dir = tmp.path().join("cassettes");
    let out_file = tmp.path().join("score_bombed.json");
    write_sealed_cases_dir(&cases_dir, &[case]);
    write_cassettes_dir(&cassettes_dir, &[bombed_cassette]);

    let cli_out = Command::new(af_review_gate_bin())
        .args([
            "eval",
            "score",
            "--cases-dir",
            cases_dir.to_str().expect("utf8"),
            "--cassettes-dir",
            cassettes_dir.to_str().expect("utf8"),
            "--out",
            out_file.to_str().expect("utf8"),
        ])
        .output()
        .expect("run eval score bombed");
    assert_eq!(cli_out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&cli_out.stderr).contains("noise cap"));

    let report: EvalScoreReport =
        serde_json::from_str(&fs::read_to_string(&out_file).expect("read out")).expect("json");
    assert!(report.results[0].noise_cap_exceeded);
    assert!(!report.results[0].case_recalled);
    assert_eq!(report.score.recall.numerator, 0);
    assert_eq!(report.score.spot_recall.numerator, 0);

    let sha = "a".repeat(64);
    let mut forged_receipt = make_receipt(&sha, &sha, 0, 1, 0, 0);
    forged_receipt.results[0].blocking_or_major_findings = MAX_DEFECT_CASE_FINDINGS + 1;
    forged_receipt.results[0].noise_cap_exceeded = true;
    forged_receipt.results[0].expected_spots_matched = 1;
    forged_receipt.score = af_review_gate::eval::aggregate_score(&forged_receipt.results);
    let forged_check = check_eval_receipt_with_cases(
        &forged_receipt,
        None,
        &sha,
        &sha,
        None,
        &EvalGuards::default(),
    );
    assert!(!forged_check.passed);
    assert!(forged_check.reasons.iter().any(|r| matches!(
        r,
        EvalFailureReason::ReceiptScoreResultsMismatch { which } if which == "baseline"
    )));
}

#[test]
fn outer_loop_scores_sealed_saved_reviews_without_a_live_provider() {
    let tmp = TempDir::new("daily-replay");
    let repo = tmp.path();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result);
    };
    git(&["init", "-q", "-b", "main"]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-qm",
        "initial",
    ]);
    let out = repo.join("summary");
    let dir = out.join("replay");
    let cases = [sample_defect_case("case-01", "src/a.rs", 5, 5)];
    write_sealed_cases_dir(&dir.join("cases"), &cases);
    let raw = serde_json::json!({"case_id":"case-01","submission":{"reviewer":{"provider":"local","model":"offline","session":"one"},"head_sha":"abcdef","round":1,"verdict":"approve"}});
    fs::create_dir_all(dir.join("cassettes")).unwrap();
    fs::write(dir.join("cassettes/case-01.json"), raw.to_string()).unwrap();
    let run = || {
        Command::new(af_review_gate_bin())
            .current_dir(repo)
            .args(["outer-loop", "daily"])
            .arg(&out)
            .arg("main")
            .output()
            .unwrap()
    };
    let result = run();
    assert!(result.status.success(), "{:?}", result);
    let r: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("latest.json")).unwrap()).unwrap();
    assert_eq!(r["review_score"]["recall"]["denominator"], 1);
    assert_eq!(r["review_score"]["recall"]["numerator"], 0);
    fs::write(dir.join("cases/case-01.json"), "{}").unwrap();
    assert!(!run().status.success());
}
