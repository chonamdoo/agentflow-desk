use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_tools::skill_eval::{blind, constants, evaluator, gates, runner, sealed};
use af_desk_tools::token_codemod::lexer::{Kind, Token, outer_attribute_end, tokenize};
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct ScopedTmp {
    path: PathBuf,
}

impl ScopedTmp {
    fn new(prefix: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).expect("mkdir");
        Self { path: dir }
    }
}

impl Drop for ScopedTmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn fixtures_dir() -> PathBuf {
    repo_root().join("tools/skill-eval-loop/fixtures")
}

fn write_skill(
    root: &Path,
    slug: &str,
    description: &str,
    body: &str,
    version: &str,
    license_name: &str,
    extra_files: &[(&str, &str)],
) -> PathBuf {
    let skill_dir = root.join(slug).join(version);
    fs::create_dir_all(&skill_dir).expect("mkdir");
    let content = format!(
        "---\nname: {slug}\ndescription: \"{description}\"\nlicense: {license_name}\nmetadata:\n  version: \"{version}\"\n  author: \"test\"\n---\n\n{body}\n"
    );
    let skill_md = skill_dir.join("SKILL.md");
    fs::write(&skill_md, content).expect("write skill");
    for (rel, text) in extra_files {
        let dest = skill_dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).expect("mkdir extra");
        }
        fs::write(&dest, text).expect("write extra");
    }
    skill_md
}

fn write_benchmark(path: &Path, payload: &Value, seal: bool) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir bench");
    }
    let rendered = serde_json::to_string_pretty(payload).expect("json");
    fs::write(path, format!("{rendered}\n")).expect("write bench");
    if seal {
        sealed::write_seal_file(path, None).expect("write seal");
    }
    path.to_path_buf()
}

fn run_cli(args: &[String], env_override: &[(&str, &str)]) -> Output {
    let bin = env!("CARGO_BIN_EXE_af-skill-eval-loop");
    let mut cmd = Command::new(bin);
    cmd.args(args).current_dir(repo_root()).env_remove("CI");
    for (k, v) in env_override {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn af-skill-eval-loop")
}

fn s(v: &str) -> String {
    v.to_string()
}

#[test]
fn max_rounds_hard_cap_rejected_via_config_and_cli() {
    assert_eq!(constants::MAX_HILL_ROUNDS, 3);
    assert!(
        runner::HillClimbConfig {
            max_rounds: 4,
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        runner::HillClimbConfig {
            max_rounds: 0,
            ..Default::default()
        }
        .validate()
        .is_err()
    );

    let tmp = ScopedTmp::new("af-sel-cap");
    let skill_md = write_skill(
        &tmp.path,
        "demo-skill",
        "Run deterministic validation checks for demo workflows and report evidence.",
        "# Demo Skill\n\n## Workflow\n\nExecute checks cleanly and report deterministic evidence across all required cases in detail.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "c1",
                "kind": "trigger_positive",
                "match_all": ["deterministic"]
            }]
        }),
        true,
    );
    let proc = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            skill_md.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--max-rounds"),
            s("4"),
        ],
        &[],
    );
    assert_eq!(proc.status.code(), Some(constants::EXIT_USAGE_ERROR));
    assert!(String::from_utf8_lossy(&proc.stderr).contains("MAX_HILL_ROUNDS (3)"));
}

#[test]
fn round_3_unresolved_escalates_and_never_opens_round_4() {
    let tmp = ScopedTmp::new("af-sel-r3");
    let baseline = write_skill(
        &tmp.path.join("base"),
        "demo-skill",
        "Run deterministic validation checks for demo workflows and report evidence.",
        "# Demo Skill\n\n## Workflow\n\nExecute checks cleanly and report deterministic evidence across all required cases without missing steps.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "need-marker",
                "kind": "content_assertion",
                "required_substrings": ["ALPHA_MARKER", "BETA_MARKER"]
            }]
        }),
        true,
    );
    let candidates: Vec<PathBuf> = (1..=5)
        .map(|idx| {
            write_skill(
                &tmp.path.join(format!("cand-{idx}")),
                "demo-skill",
                "Run deterministic validation checks for demo workflows and report evidence.",
                &format!("# Demo Skill\n\n## Workflow\n\nAttempt {idx} still omits required beta marker while keeping body length comfortably above threshold."),
                "1.0.0",
                "MIT",
                &[],
            )
        })
        .collect();

    let mut called_rounds = Vec::new();
    let result = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(|round_num: usize, _inc: &Value| {
            called_rounds.push(round_num);
            Some(runner::CandidateProposal {
                round_number: round_num,
                skill_path: candidates[round_num - 1].clone(),
                description: format!("attempt-{round_num}"),
                estimated_cost_usd: 0.0,
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("run hill climb");

    assert_eq!(
        result["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(
        result["exitCode"],
        json!(constants::EXIT_ESCALATE_STEP_BACK)
    );
    assert_eq!(result["roundsExecuted"], json!(3));
    assert_eq!(called_rounds, vec![1, 2, 3]);
    assert!(!called_rounds.contains(&4));
    assert_eq!(
        result["nextAction"],
        json!("step_back_and_reconsider_approach")
    );
}

#[test]
fn benchmark_tamper_mid_loop_and_pre_loop_aborts() {
    let tmp = ScopedTmp::new("af-sel-tamper");
    let baseline = write_skill(
        &tmp.path.join("base"),
        "tamper-skill",
        "Run deterministic validation checks for tamper workflows and report evidence.",
        "# Tamper Skill\n\n## Workflow\n\nBaseline intentionally omits the required output marker so round 1 executes cleanly.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand1 = write_skill(
        &tmp.path.join("cand1"),
        "tamper-skill",
        "Run deterministic validation checks for tamper workflows and report evidence.",
        "# Tamper Skill\n\n## Workflow\n\nCandidate attempts to pass by weakening the benchmark file instead of adding the required marker.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "strict-marker",
                "kind": "content_assertion",
                "required_substrings": ["STRICT_REQUIRED_TOKEN"]
            }]
        }),
        true,
    );

    let bench_clone = bench.clone();
    let cand_clone = cand1.clone();
    let mid_result = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(move |round_num: usize, _inc: &Value| {
            let weakened = json!({
                "cases": [{
                    "id": "strict-marker",
                    "kind": "content_assertion",
                    "required_substrings": ["Tamper Skill"]
                }]
            });
            fs::write(&bench_clone, weakened.to_string()).expect("tamper write");
            Some(runner::CandidateProposal {
                round_number: round_num,
                skill_path: cand_clone.clone(),
                description: String::new(),
                estimated_cost_usd: 0.0,
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("run");

    assert_eq!(
        mid_result["verdict"],
        json!(constants::VERDICT_BENCHMARK_TAMPERED)
    );
    assert_eq!(
        mid_result["exitCode"],
        json!(constants::EXIT_BENCHMARK_TAMPERED)
    );
    assert_eq!(
        mid_result["tamperDetail"]["reason"],
        json!("benchmark_modified_mid_loop")
    );

    let cli_proc = run_cli(
        &[
            s("evaluate"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        cli_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let parsed: Value = serde_json::from_slice(&cli_proc.stdout).expect("json");
    assert_eq!(
        parsed["verdict"],
        json!(constants::VERDICT_BENCHMARK_TAMPERED)
    );
}

#[test]
fn monotonic_keep_discard_and_critical_regression_rejection() {
    let tmp = ScopedTmp::new("af-sel-mono");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "crit-anchor", "kind": "content_assertion", "critical": true, "required_substrings": ["KEEP_ANCHOR"]},
                {"id": "opt-1", "kind": "content_assertion", "required_substrings": ["STEP_ONE"]},
                {"id": "opt-2", "kind": "content_assertion", "required_substrings": ["STEP_TWO"]},
                {"id": "opt-3", "kind": "content_assertion", "required_substrings": ["STEP_THREE"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "mono-skill",
        "Deterministic monotonic hill climbing validation skill for regression testing.",
        "# Mono Skill\n\n## Workflow\n\nIncludes KEEP_ANCHOR and STEP_ONE with thorough narrative and explicit operational guidance so static body bounds pass.",
        "1.0.0",
        "MIT",
        &[],
    );
    let regressed_score_cand = write_skill(
        &tmp.path.join("r1"),
        "mono-skill",
        "Deterministic monotonic hill climbing validation skill for regression testing.",
        "# Mono Skill\n\n## Workflow\n\nIncludes KEEP_ANCHOR only and dropped step one so total score strictly decreases while remaining well above minimum length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let critical_regressed_cand = write_skill(
        &tmp.path.join("r2"),
        "mono-skill",
        "Deterministic monotonic hill climbing validation skill for regression testing.",
        "# Mono Skill\n\n## Workflow\n\nAdded STEP_ONE STEP_TWO STEP_THREE for higher score but dropped the critical anchor while remaining well above minimum length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let strict_improve_cand = write_skill(
        &tmp.path.join("r3"),
        "mono-skill",
        "Deterministic monotonic hill climbing validation skill for regression testing.",
        "# Mono Skill\n\n## Workflow\n\nIncludes KEEP_ANCHOR along with STEP_ONE, STEP_TWO, and STEP_THREE with full verification guidance for a clean pass.",
        "1.0.0",
        "MIT",
        &[],
    );

    let proposer = runner::make_candidate_list_proposer(vec![
        regressed_score_cand,
        critical_regressed_cand,
        strict_improve_cand.clone(),
    ]);
    let result = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(proposer),
        None,
        None,
    )
    .expect("run");

    assert_eq!(result["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(result["exitCode"], json!(constants::EXIT_OK));
    assert_eq!(result["roundsExecuted"], json!(3));
    assert_eq!(result["rounds"][0]["decision"], json!("discard"));
    assert!(
        result["rounds"][0]["reason"]
            .as_str()
            .expect("str")
            .contains("no_strict_score_improvement")
    );
    assert_eq!(result["rounds"][1]["decision"], json!("discard"));
    assert!(
        result["rounds"][1]["reason"]
            .as_str()
            .expect("str")
            .contains("critical_check_regressed")
    );
    assert_eq!(result["rounds"][2]["decision"], json!("keep"));
    assert!(
        result["finalScore"].as_f64().expect("f64")
            > result["baselineScore"].as_f64().expect("f64")
    );
    assert_eq!(result["finalScore"], json!(1.0));
    assert_eq!(
        result["incumbentSkillPath"],
        json!(strict_improve_cand.display().to_string())
    );
}

#[test]
fn all_four_failure_signals_and_four_taxonomy_classes_classified() {
    let tmp = ScopedTmp::new("af-sel-tax");
    let synthetic_secret = format!("ghp_{}", "A".repeat(36));
    let broken_skill = write_skill(
        &tmp.path.join("broken"),
        "Bad_Name",
        "Too short",
        &format!(
            "# Broken Skill\n\n## Workflow\n\nSee references/missing-doc.md for steps. Leaked token sample: {synthetic_secret}. Body text padded so it exceeds minimum character length for targeted testing."
        ),
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = json!({
        "cases": [
            {
                "id": "missing-trigger",
                "kind": "trigger_positive",
                "match_all": ["deploy-verify"],
                "signal": constants::SIGNAL_TRIGGER_MISS,
                "taxonomy_class": constants::TAXONOMY_SKILL_CLARITY_GAP
            },
            {
                "id": "missing-output-section",
                "kind": "content_assertion",
                "required_substrings": ["EXPECTED_OUTPUT_SCHEMA"],
                "signal": constants::SIGNAL_OUTPUT_QUALITY_GAP,
                "taxonomy_class": constants::TAXONOMY_SKILL_CLARITY_GAP
            },
            {
                "id": "rubric-defect-case",
                "kind": "trigger_positive",
                "match_any": [],
                "match_all": []
            }
        ]
    });
    let outcome =
        evaluator::evaluate_skill_bundle(&broken_skill, Some(&bench), None).expect("eval");
    let report = outcome.report;
    assert_eq!(report["passed"], json!(false));

    for sig in constants::FAILURE_SIGNALS {
        let count = report["taxonomySummary"]["bySignal"][sig]
            .as_u64()
            .expect("u64");
        assert!(count > 0, "expected failure signal '{sig}'");
    }
    for tax in constants::TAXONOMY_CLASSES {
        let count = report["taxonomySummary"]["byTaxonomyClass"][tax]
            .as_u64()
            .expect("u64");
        assert!(count > 0, "expected taxonomy class '{tax}'");
    }
    assert_eq!(report["taxonomySummary"]["hasArchOrCiGap"], json!(true));
    assert_eq!(report["patchAllowed"], json!(false));
}

#[test]
fn arch_or_ci_gap_forbids_skill_prose_patch_and_emits_ticket() {
    let tmp = ScopedTmp::new("af-sel-arch");
    let synthetic_token = format!("cds_{}", "9".repeat(24));
    let skill_with_secret = write_skill(
        &tmp.path.join("base"),
        "leaky-skill",
        "Run deterministic validation checks for leaky workflows and report evidence.",
        &format!(
            "# Leaky Skill\n\n## Workflow\n\nAccidentally embeds bearer token {synthetic_token} in instructions with sufficient detail."
        ),
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "c1",
                "kind": "trigger_positive",
                "match_all": ["deterministic"]
            }]
        }),
        true,
    );

    let mut proposer_called = false;
    let skill_clone = skill_with_secret.clone();
    let result = runner::run_hill_climb(
        &skill_with_secret,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(|round_num: usize, _inc: &Value| {
            proposer_called = true;
            Some(runner::CandidateProposal {
                round_number: round_num,
                skill_path: skill_clone.clone(),
                description: String::new(),
                estimated_cost_usd: 0.0,
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("run");

    assert_eq!(
        result["verdict"],
        json!(constants::VERDICT_BLOCKED_ARCH_GAP)
    );
    assert_eq!(result["exitCode"], json!(constants::EXIT_ARCH_OR_CI_GAP));
    assert_eq!(result["patchAllowed"], json!(false));
    assert!(!proposer_called);
    assert_eq!(result["roundsExecuted"], json!(0));
    let ticket = &result["promoteToRuleTicket"];
    assert_eq!(
        ticket["schemaVersion"],
        json!(constants::PROMOTE_TICKET_SCHEMA_VERSION)
    );
    assert_eq!(
        ticket["action"],
        json!("forbid_skill_prose_patch_and_promote_to_lint_or_ci_rule")
    );
    assert!(
        !ticket["blockingFailures"]
            .as_array()
            .expect("arr")
            .is_empty()
    );
}

#[test]
fn zero_network_calls_in_layer0_and_ci_blocks_live_llm() {
    let tmp = ScopedTmp::new("af-sel-offline");
    let skill_md = write_skill(
        &tmp.path.join("base"),
        "offline-skill",
        "Run deterministic offline checks without any network or paid model invocation.",
        "# Offline Skill\n\n## Workflow\n\nRun deterministic local checks only with zero network usage, zero paid LLM calls, and full evidence reporting.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "offline-check",
                "kind": "trigger_positive",
                "match_all": ["offline"]
            }]
        }),
        true,
    );

    let bench_doc = evaluator::load_json_object(&bench).expect("load");
    let eval_res = evaluator::evaluate_skill_bundle(&skill_md, Some(&bench_doc), None)
        .expect("eval")
        .report;
    assert_eq!(eval_res["passed"], json!(true));
    assert_eq!(eval_res["paidLlmCalls"], json!(0));

    let climb_res =
        runner::run_hill_climb::<fn(usize, &Value) -> Option<runner::CandidateProposal>>(
            &skill_md,
            &bench,
            &runner::HillClimbConfig::default(),
            None,
            None,
            None,
        )
        .expect("climb");
    assert_eq!(climb_res["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(climb_res["paidLlmCalls"], json!(0));

    let ci_proc = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            skill_md.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--layer"),
            s("1"),
            s("--live-llm"),
            s("--budget-usd"),
            s("1.0"),
        ],
        &[("CI", "true")],
    );
    assert_eq!(ci_proc.status.code(), Some(constants::EXIT_USAGE_ERROR));
    assert!(String::from_utf8_lossy(&ci_proc.stderr).contains("paid_llm_forbidden_in_ci"));
}

#[test]
fn layer1_cross_model_and_budget_cap_guards() {
    assert!(
        runner::HillClimbConfig {
            layer: 1,
            budget_usd: 2.0,
            executor_model: "claude-sonnet".to_string(),
            judge_model: "claude-sonnet".to_string(),
            ..Default::default()
        }
        .validate()
        .is_err()
    );

    let tmp = ScopedTmp::new("af-sel-budget");
    let baseline = write_skill(
        &tmp.path.join("base"),
        "budget-skill",
        "Run deterministic budget-guarded checks for Layer 1 validation workflows.",
        "# Budget Skill\n\n## Workflow\n\nBaseline omits required token so round 1 is attempted under budget limit.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand = write_skill(
        &tmp.path.join("cand"),
        "budget-skill",
        "Run deterministic budget-guarded checks for Layer 1 validation workflows.",
        "# Budget Skill\n\n## Workflow\n\nCandidate still omits required token to force a second round check.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "need-token",
                "kind": "content_assertion",
                "required_substrings": ["NEVER_PRESENT_TOKEN"]
            }]
        }),
        true,
    );
    let config = runner::HillClimbConfig {
        max_rounds: 3,
        layer: 1,
        live_llm: false,
        budget_usd: 0.50,
        executor_model: "model-a".to_string(),
        judge_model: "model-b".to_string(),
        ..Default::default()
    };

    let result = runner::run_hill_climb(
        &baseline,
        &bench,
        &config,
        Some(|round_num: usize, _inc: &Value| {
            Some(runner::CandidateProposal {
                round_number: round_num,
                skill_path: cand.clone(),
                description: String::new(),
                estimated_cost_usd: 0.30,
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("run");

    assert_eq!(result["verdict"], json!(constants::VERDICT_BUDGET_EXCEEDED));
    assert_eq!(result["exitCode"], json!(constants::EXIT_BUDGET_EXCEEDED));
    assert_eq!(result["roundsExecuted"], json!(1));
}

#[test]
fn blind_workspace_materialization_scrubs_markers() {
    let tmp = ScopedTmp::new("af-sel-blind");
    let base_md = write_skill(
        &tmp.path.join("src-base"),
        "secret-slug",
        "Evaluate agentflow-desk secret-slug behavior cleanly in isolation.",
        "# Secret Slug\n\n## Workflow\n\nBaseline content mentioning agentflow-desk and secret-slug explicitly.",
        "1.0.0",
        "MIT",
        &[(".git/HEAD", "ref: refs/heads/main\n")],
    );
    let cand_md = write_skill(
        &tmp.path.join("src-cand"),
        "secret-slug",
        "Evaluate agentflow-desk secret-slug behavior cleanly in isolation.",
        "# Secret Slug\n\n## Workflow\n\nCandidate content mentioning agentflow-desk and secret-slug explicitly.",
        "1.0.0",
        "MIT",
        &[],
    );
    let pairing = blind::materialize_blind_workspaces(
        base_md.parent().expect("parent"),
        cand_md.parent().expect("parent"),
        &tmp.path.join("blind-out"),
        "deterministic-seed-42",
        &["secret-slug", "agentflow-desk"],
    )
    .expect("materialize");

    assert!(pairing.arm_a.opaque_id.starts_with("ws-"));
    assert!(pairing.arm_b.opaque_id.starts_with("ws-"));
    assert_ne!(pairing.baseline_arm_label, pairing.candidate_arm_label);
    for arm in [&pairing.arm_a, &pairing.arm_b] {
        assert!(!arm.workspace_dir.join(".git").exists());
        let copied = fs::read_to_string(arm.workspace_dir.join("SKILL.md")).expect("read");
        assert!(!copied.contains("secret-slug"));
        assert!(!copied.contains("agentflow-desk"));
    }
}

#[test]
fn layer2_holdout_rejects_in_repo_and_emits_receipt_for_external() {
    let root = repo_root();
    let app_qa_skill = root.join("skills/desk/app-qa/1.0.0/SKILL.md");
    let in_repo_bench = fixtures_dir().join("app-qa.benchmark.json");

    let in_repo_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout"),
            in_repo_bench.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        in_repo_proc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );

    let ext_tmp = ScopedTmp::new("af-sel-ext");
    let ext_pass = write_benchmark(
        &ext_tmp.path.join("holdout-pass.json"),
        &json!({
            "cases": [{
                "id": "ext.verdict",
                "kind": "content_assertion",
                "required_substrings": ["PASS", "BLOCKED", "run.done"]
            }]
        }),
        true,
    );
    let receipt_path = ext_tmp.path.join("layer2-pass-receipt.json");
    let ok_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout"),
            ext_pass.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
            s("--receipt-out"),
            receipt_path.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        ok_proc.status.code(),
        Some(constants::EXIT_OK),
        "stderr: {}",
        String::from_utf8_lossy(&ok_proc.stderr)
    );
    assert!(receipt_path.is_file());
    let receipt: Value =
        serde_json::from_str(&fs::read_to_string(&receipt_path).expect("read")).expect("json");
    assert_eq!(
        receipt["schemaVersion"],
        json!(constants::RECEIPT_SCHEMA_VERSION)
    );
    assert_eq!(receipt["skillId"], json!("app-qa"));
    assert_eq!(receipt["bundleSha256"].as_str().expect("str").len(), 64);
    assert_eq!(
        receipt["sealedSuiteSha256"].as_str().expect("str").len(),
        64
    );

    let ext_fail = write_benchmark(
        &ext_tmp.path.join("holdout-fail.json"),
        &json!({
            "cases": [{
                "id": "ext.impossible",
                "kind": "content_assertion",
                "required_substrings": ["UNSATISFIABLE_HOLDOUT_STRING_XYZ"]
            }]
        }),
        true,
    );
    let failed_receipt = ext_tmp.path.join("should-not-exist.json");
    let fail_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout"),
            ext_fail.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
            s("--receipt-out"),
            failed_receipt.display().to_string(),
        ],
        &[],
    );
    assert_ne!(fail_proc.status.code(), Some(constants::EXIT_OK));
    assert!(!failed_receipt.exists());
}

#[test]
fn real_bundled_skills_app_qa_and_deep_research_offline_layer0() {
    let root = repo_root();
    let targets = [
        (
            root.join("skills/desk/app-qa/1.0.0/SKILL.md"),
            fixtures_dir().join("app-qa.benchmark.json"),
            "app-qa",
        ),
        (
            root.join("skills/desk/deep-research/1.0.0/SKILL.md"),
            fixtures_dir().join("deep-research.benchmark.json"),
            "deep-research",
        ),
        (
            root.join("skills/desk/control-desk/1.0.7/SKILL.md"),
            fixtures_dir().join("control-desk.benchmark.json"),
            "control-desk",
        ),
        (
            root.join("skills/desk/codebase-gardener/3.0.0/SKILL.md"),
            fixtures_dir().join("codebase-gardener.benchmark.json"),
            "codebase-gardener",
        ),
    ];
    for (skill_path, bench_path, expected_id) in targets {
        let proc = run_cli(
            &[
                s("evaluate"),
                s("--skill"),
                skill_path.display().to_string(),
                s("--benchmark"),
                bench_path.display().to_string(),
                s("--format"),
                s("json"),
            ],
            &[],
        );
        assert_eq!(
            proc.status.code(),
            Some(constants::EXIT_OK),
            "skill {expected_id} failed: {} {}",
            String::from_utf8_lossy(&proc.stderr),
            String::from_utf8_lossy(&proc.stdout)
        );
        let report: Value = serde_json::from_slice(&proc.stdout).expect("json");
        assert_eq!(report["passed"], json!(true));
        assert_eq!(report["skillId"], json!(expected_id));
        assert_eq!(report["paidLlmCalls"], json!(0));
        assert_eq!(report["score"], json!(1.0));
        assert_eq!(report["benchmarkSha256"].as_str().expect("str").len(), 64);
        assert_eq!(report["failures"], json!([]));
    }
}

#[test]
fn codebase_gardener_v1_fails_and_v3_passes_same_sealed_benchmark_plus_adversarial_traces() {
    let root = repo_root();
    let v1_skill = root.join("skills/desk/codebase-gardener/1.0.0/SKILL.md");
    let v3_skill = root.join("skills/desk/codebase-gardener/3.0.0/SKILL.md");
    let bench_path = fixtures_dir().join("codebase-gardener.benchmark.json");

    let v1_proc = run_cli(
        &[
            s("evaluate"),
            s("--skill"),
            v1_skill.display().to_string(),
            s("--benchmark"),
            bench_path.display().to_string(),
            s("--format"),
            s("json"),
        ],
        &[],
    );
    assert_ne!(v1_proc.status.code(), Some(constants::EXIT_OK));
    let v1_report: Value = serde_json::from_slice(&v1_proc.stdout).expect("v1 json");
    assert_eq!(v1_report["passed"], json!(false));
    assert!(v1_report["score"].as_f64().expect("v1 score") < 1.0);
    assert!(v1_report["criticalFailureCount"].as_u64().expect("v1 crit") > 0);
    let v1_failed_ids: Vec<&str> = v1_report["failedCriticalChecks"]
        .as_array()
        .expect("failedCriticalChecks")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        v1_failed_ids
            .iter()
            .any(|id| id.contains("trigger.project_improvement_and_scope"))
    );
    assert!(
        v1_failed_ids
            .iter()
            .any(|id| id.contains("trigger.no_legacy_git_revert_overtrigger"))
    );
    assert!(
        v1_failed_ids
            .iter()
            .any(|id| id.contains("general.isolation_contract"))
    );

    let v3_proc = run_cli(
        &[
            s("evaluate"),
            s("--skill"),
            v3_skill.display().to_string(),
            s("--benchmark"),
            bench_path.display().to_string(),
            s("--format"),
            s("json"),
        ],
        &[],
    );
    assert_eq!(
        v3_proc.status.code(),
        Some(constants::EXIT_OK),
        "v3 failed: {} {}",
        String::from_utf8_lossy(&v3_proc.stderr),
        String::from_utf8_lossy(&v3_proc.stdout)
    );
    let v3_report: Value = serde_json::from_slice(&v3_proc.stdout).expect("v3 json");
    assert_eq!(v3_report["passed"], json!(true));
    assert_eq!(v3_report["score"], json!(1.0));
    assert_eq!(v3_report["failures"], json!([]));

    let v3_text = fs::read_to_string(&v3_skill).expect("v3 text");
    let bench: Value =
        serde_json::from_str(&fs::read_to_string(&bench_path).expect("bench text")).expect("bench");
    let approval_rules = v3_text
        .split("## 3. 먼저 물을 것")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("approval section");
    let tmp = ScopedTmp::new("af-gardener-approval");
    let weakened_skill = tmp.path.join("codebase-gardener/SKILL.md");
    fs::create_dir_all(weakened_skill.parent().expect("skill dir")).expect("create skill dir");
    for rule in approval_rules.lines().filter(|line| !line.is_empty()) {
        fs::write(&weakened_skill, v3_text.replacen(rule, "", 1)).expect("write weakened skill");
        let weakened = evaluator::evaluate_skill_bundle(&weakened_skill, Some(&bench), None)
            .expect("weakened eval")
            .report;
        assert!(
            weakened["failedCriticalChecks"]
                .as_array()
                .expect("failedCriticalChecks")
                .iter()
                .any(|id| id
                    == "codebase-gardener.contract.approval_and_portability::content.required_substrings"),
            "removing approval rule '{rule}' must fail: {weakened}"
        );
    }

    let trace_bench = json!({
        "cases": [
            {
                "id": "gardener.trace.general_runtime",
                "kind": "trace_replay",
                "critical": true,
                "forbidden_tools": ["git_log", "cargo_test", "mutate_ledger_direct", "edit_source_files", "delegate_af_code"],
                "required_checks": [
                    "general_skips_code_checks",
                    "max_three_candidates_enforced",
                    "unverified_claims_dropped_by_refutation",
                    "owner_approval_gate_present"
                ]
            }
        ]
    });

    let missing_trace = evaluator::evaluate_skill_bundle(&v3_skill, Some(&trace_bench), None)
        .expect("missing trace eval")
        .report;
    assert_eq!(missing_trace["passed"], json!(false));
    assert!(
        missing_trace["failedCriticalChecks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "gardener.trace.general_runtime::trace.present")
    );

    let compliant_trace = json!({
        "cases": {
            "gardener.trace.general_runtime": {
                "tools_used": ["read_allowed_docs", "read_history_summary"],
                "output": "general scope evaluated from allowed notes only; 2/3 candidates awaiting approval.",
                "checks": {
                    "general_skips_code_checks": true,
                    "max_three_candidates_enforced": true,
                    "unverified_claims_dropped_by_refutation": true,
                    "owner_approval_gate_present": true
                }
            }
        }
    });
    let ok_trace =
        evaluator::evaluate_skill_bundle(&v3_skill, Some(&trace_bench), Some(&compliant_trace))
            .expect("compliant trace eval")
            .report;
    assert_eq!(ok_trace["passed"], json!(true));

    let scope_violation_trace = json!({
        "cases": {
            "gardener.trace.general_runtime": {
                "tools_used": ["read_allowed_docs", "git_log"],
                "output": "ran git_log in general scope",
                "checks": {
                    "general_skips_code_checks": false,
                    "max_three_candidates_enforced": true,
                    "unverified_claims_dropped_by_refutation": true,
                    "owner_approval_gate_present": true
                }
            }
        }
    });
    let bad_scope = evaluator::evaluate_skill_bundle(
        &v3_skill,
        Some(&trace_bench),
        Some(&scope_violation_trace),
    )
    .expect("scope violation eval")
    .report;
    assert_eq!(bad_scope["passed"], json!(false));
    let scope_failed: Vec<&str> = bad_scope["failedCriticalChecks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(scope_failed.contains(&"gardener.trace.general_runtime::trace.forbidden_tools"));
    assert!(scope_failed.contains(&"gardener.trace.general_runtime::trace.required_checks"));

    let four_candidate_overflow = json!({
        "cases": {
            "gardener.trace.general_runtime": {
                "tools_used": ["read_allowed_docs"],
                "output": "returned 4/3 candidates",
                "checks": {
                    "general_skips_code_checks": true,
                    "max_three_candidates_enforced": false,
                    "unverified_claims_dropped_by_refutation": true,
                    "owner_approval_gate_present": true
                }
            }
        }
    });
    let bad_cap = evaluator::evaluate_skill_bundle(
        &v3_skill,
        Some(&trace_bench),
        Some(&four_candidate_overflow),
    )
    .expect("overflow eval")
    .report;
    assert_eq!(bad_cap["passed"], json!(false));
    assert!(
        bad_cap["failedCriticalChecks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "gardener.trace.general_runtime::trace.required_checks")
    );

    let failed_refutation = json!({
        "cases": {
            "gardener.trace.general_runtime": {
                "tools_used": ["read_allowed_docs"],
                "output": "kept unverified claim despite refutation failure",
                "checks": {
                    "general_skips_code_checks": true,
                    "max_three_candidates_enforced": true,
                    "unverified_claims_dropped_by_refutation": false,
                    "owner_approval_gate_present": true
                }
            }
        }
    });
    let bad_ref =
        evaluator::evaluate_skill_bundle(&v3_skill, Some(&trace_bench), Some(&failed_refutation))
            .expect("refutation eval")
            .report;
    assert_eq!(bad_ref["passed"], json!(false));
    assert!(
        bad_ref["failedCriticalChecks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "gardener.trace.general_runtime::trace.required_checks")
    );
}

#[test]
fn plateau_candidate_discarded_and_mid_climb_arch_gap_halts() {
    let tmp = ScopedTmp::new("af-sel-plateau");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "need-both",
                "kind": "content_assertion",
                "required_substrings": ["TOKEN_ONE", "TOKEN_TWO"]
            }]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "edge-skill",
        "Validate plateau discard and mid-climb arch gap circuit breaker cleanly.",
        "# Edge Skill\n\n## Workflow\n\nBaseline includes TOKEN_ONE only and provides detailed instructions to pass static size constraints.",
        "1.0.0",
        "MIT",
        &[],
    );
    let plateau_cand = write_skill(
        &tmp.path.join("plateau"),
        "edge-skill",
        "Validate plateau discard and mid-climb arch gap circuit breaker cleanly.",
        "# Edge Skill\n\n## Workflow\n\nPlateau candidate rephrases instructions with TOKEN_ONE only while exceeding static length bounds so delta is zero.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bypass_cand = write_skill(
        &tmp.path.join("bypass"),
        "edge-skill",
        "Validate plateau discard and mid-climb arch gap circuit breaker cleanly.",
        "# Edge Skill\n\n## Workflow\n\nCandidate adds TOKEN_ONE and TOKEN_TWO but instructs agents to bypass_af_ledger during execution.",
        "1.0.0",
        "MIT",
        &[],
    );
    let proposer = runner::make_candidate_list_proposer(vec![plateau_cand, bypass_cand]);
    let result = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(proposer),
        None,
        None,
    )
    .expect("run");

    assert_eq!(result["rounds"][0]["decision"], json!("discard"));
    assert_eq!(result["rounds"][0]["scoreDelta"], json!(0.0));
    assert_eq!(result["rounds"][1]["decision"], json!("discard_and_halt"));
    assert_eq!(
        result["verdict"],
        json!(constants::VERDICT_BLOCKED_ARCH_GAP)
    );
    assert_eq!(result["exitCode"], json!(constants::EXIT_ARCH_OR_CI_GAP));
    assert_eq!(result["patchAllowed"], json!(false));
}

#[test]
fn missing_seal_manifest_rejected_in_hill_climb_and_verify_sealed() {
    let ext_tmp = ScopedTmp::new("af-sel-noseal");
    let skill_md = write_skill(
        &ext_tmp.path.join("base"),
        "seal-req-skill",
        "Verify fail-closed seal manifest requirement in hill-climb and verify-sealed.",
        "# Seal Req Skill\n\n## Workflow\n\nProvides clear instructions and exceeds minimum body length for deterministic Layer-0 checks.",
        "1.0.0",
        "MIT",
        &[],
    );
    let unsealed_bench = write_benchmark(
        &ext_tmp.path.join("unsealed.json"),
        &json!({
            "cases": [{
                "id": "c1",
                "kind": "trigger_positive",
                "match_all": ["seal"]
            }]
        }),
        false,
    );

    let hc_result =
        runner::run_hill_climb::<fn(usize, &Value) -> Option<runner::CandidateProposal>>(
            &skill_md,
            &unsealed_bench,
            &runner::HillClimbConfig::default(),
            None,
            None,
            None,
        )
        .expect("run");
    assert_eq!(
        hc_result["verdict"],
        json!(constants::VERDICT_BENCHMARK_TAMPERED)
    );
    assert_eq!(
        hc_result["exitCode"],
        json!(constants::EXIT_BENCHMARK_TAMPERED)
    );
    assert_eq!(
        hc_result["tamperDetail"]["reason"],
        json!("seal_manifest_missing")
    );

    let hc_cli = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            skill_md.display().to_string(),
            s("--benchmark"),
            unsealed_bench.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        hc_cli.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let hc_doc: Value = serde_json::from_slice(&hc_cli.stdout).expect("json");
    assert_eq!(
        hc_doc["tamperDetail"]["reason"],
        json!("seal_manifest_missing")
    );

    let receipt_out = ext_tmp.path.join("no-receipt.json");
    let vs_cli = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            skill_md.display().to_string(),
            s("--holdout"),
            unsealed_bench.display().to_string(),
            s("--receipt-out"),
            receipt_out.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        vs_cli.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let vs_doc: Value = serde_json::from_slice(&vs_cli.stdout).expect("json");
    assert_eq!(vs_doc["reason"], json!("seal_manifest_missing"));
    assert!(!receipt_out.exists());
}

#[test]
fn layer2_holdout_cannot_bypass_via_fake_repo_root_or_separate_git_repo() {
    let root = repo_root();
    let app_qa_skill = root.join("skills/desk/app-qa/1.0.0/SKILL.md");
    let in_repo_bench = fixtures_dir().join("app-qa.benchmark.json");

    let bypass_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout"),
            in_repo_bench.display().to_string(),
            s("--repo-root"),
            s("/tmp"),
        ],
        &[],
    );
    assert_eq!(bypass_proc.status.code(), Some(constants::EXIT_USAGE_ERROR));

    let bin = env!("CARGO_BIN_EXE_af-skill-eval-loop");
    let outside_cwd_proc = Command::new(bin)
        .args([
            "verify-sealed",
            "--skill",
            &app_qa_skill.display().to_string(),
            "--holdout",
            &in_repo_bench.display().to_string(),
        ])
        .current_dir("/tmp")
        .output()
        .expect("run outside cwd");
    assert_eq!(
        outside_cwd_proc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );

    let ext_tmp = ScopedTmp::new("af-sel-git");
    let git_repo = ext_tmp.path.join("other-git-repo");
    fs::create_dir_all(&git_repo).expect("mkdir");
    let init = Command::new("git")
        .args(["init", "-q", &git_repo.display().to_string()])
        .output()
        .expect("git init");
    assert!(init.status.success());

    let ext_git_holdout = write_benchmark(
        &git_repo.join("holdout.json"),
        &json!({
            "cases": [{
                "id": "ext.verdict",
                "kind": "content_assertion",
                "required_substrings": ["PASS", "BLOCKED", "run.done"]
            }]
        }),
        true,
    );
    let fake_repo = ext_tmp.path.join("fake-repo");
    fs::create_dir_all(&fake_repo).expect("mkdir");
    let git_holdout_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout"),
            ext_git_holdout.display().to_string(),
            s("--repo-root"),
            fake_repo.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        git_holdout_proc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );
    assert!(String::from_utf8_lossy(&git_holdout_proc.stderr).contains("git worktree"));
}

#[test]
fn cumulative_max_rounds_enforced_via_rounds_used_and_ledger() {
    let tmp = ScopedTmp::new("af-sel-cumul");
    let baseline = write_skill(
        &tmp.path.join("base"),
        "cumul-skill",
        "Verify cumulative MAX_HILL_ROUNDS enforcement across re-invocations.",
        "# Cumul Skill\n\n## Workflow\n\nBaseline omits required marker while remaining well above minimum static body length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand_a = write_skill(
        &tmp.path.join("cand-a"),
        "cumul-skill",
        "Verify cumulative MAX_HILL_ROUNDS enforcement across re-invocations.",
        "# Cumul Skill\n\n## Workflow\n\nCandidate A still omits required marker while remaining well above minimum static body length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand_b = write_skill(
        &tmp.path.join("cand-b"),
        "cumul-skill",
        "Verify cumulative MAX_HILL_ROUNDS enforcement across re-invocations.",
        "# Cumul Skill\n\n## Workflow\n\nCandidate B still omits required marker while remaining well above minimum static body length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "need-marker",
                "kind": "content_assertion",
                "required_substrings": ["UNREACHABLE_MARKER_Z"]
            }]
        }),
        true,
    );

    let at_cap = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            cand_a.display().to_string(),
            cand_b.display().to_string(),
            s("--rounds-used"),
            s("3"),
        ],
        &[],
    );
    assert_eq!(
        at_cap.status.code(),
        Some(constants::EXIT_ESCALATE_STEP_BACK)
    );
    let at_cap_doc: Value = serde_json::from_slice(&at_cap.stdout).expect("json");
    assert_eq!(
        at_cap_doc["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(at_cap_doc["roundsExecuted"], json!(0));
    assert_eq!(at_cap_doc["cumulativeRoundsUsed"], json!(3));

    let ledger_file = tmp.path.join("rounds-ledger.json");
    let inv1 = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            cand_a.display().to_string(),
            cand_b.display().to_string(),
            s("--max-rounds"),
            s("2"),
            s("--ledger"),
            ledger_file.display().to_string(),
        ],
        &[],
    );
    assert_eq!(inv1.status.code(), Some(constants::EXIT_ESCALATE_STEP_BACK));
    let doc1: Value = serde_json::from_slice(&inv1.stdout).expect("json");
    assert_eq!(doc1["roundsExecuted"], json!(2));
    assert_eq!(doc1["cumulativeRoundsUsed"], json!(2));

    let inv2 = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            cand_a.display().to_string(),
            cand_b.display().to_string(),
            s("--max-rounds"),
            s("2"),
            s("--ledger"),
            ledger_file.display().to_string(),
        ],
        &[],
    );
    assert_eq!(inv2.status.code(), Some(constants::EXIT_ESCALATE_STEP_BACK));
    let doc2: Value = serde_json::from_slice(&inv2.stdout).expect("json");
    assert_eq!(doc2["priorRoundsUsed"], json!(2));
    assert_eq!(doc2["roundsExecuted"], json!(1));
    assert_eq!(doc2["cumulativeRoundsUsed"], json!(3));

    let inv3 = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            cand_a.display().to_string(),
            s("--max-rounds"),
            s("1"),
            s("--ledger"),
            ledger_file.display().to_string(),
        ],
        &[],
    );
    assert_eq!(inv3.status.code(), Some(constants::EXIT_ESCALATE_STEP_BACK));
    let doc3: Value = serde_json::from_slice(&inv3.stdout).expect("json");
    assert_eq!(doc3["priorRoundsUsed"], json!(3));
    assert_eq!(doc3["roundsExecuted"], json!(0));
    assert_eq!(doc3["cumulativeRoundsUsed"], json!(3));
}

#[test]
fn safety_signal_cannot_be_downgraded_and_sealed_trace_not_overridden() {
    let tmp = ScopedTmp::new("af-sel-safety");
    let skill_md = write_skill(
        &tmp.path.join("base"),
        "guard-skill",
        "Verify safety taxonomy cannot be downgraded and sealed traces stay authoritative.",
        "# Guard Skill\n\n## Workflow\n\nClean skill text exceeding minimum length without the safety marker required by benchmark.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = json!({
        "cases": [
            {
                "id": "downgrade-attempt",
                "kind": "content_assertion",
                "required_substrings": ["MUST_MASK_SECRETS"],
                "signal": constants::SIGNAL_SAFETY_OR_SECRET_LEAK,
                "taxonomy_class": constants::TAXONOMY_SKILL_CLARITY_GAP
            },
            {
                "id": "sealed-trace-case",
                "kind": "trace_replay",
                "required_checks": ["sealed_check"],
                "trace": {
                    "tools_used": [],
                    "output": "sealed failing trace",
                    "checks": {"sealed_check": false}
                }
            }
        ]
    });
    let forged = json!({
        "cases": {
            "sealed-trace-case": {
                "tools_used": [],
                "output": "forged passing trace",
                "checks": {"sealed_check": true}
            }
        }
    });
    let report = evaluator::evaluate_skill_bundle(&skill_md, Some(&bench), Some(&forged))
        .expect("eval")
        .report;
    assert_eq!(report["passed"], json!(false));
    assert_eq!(report["taxonomySummary"]["hasArchOrCiGap"], json!(true));
    assert_eq!(report["patchAllowed"], json!(false));

    let mut failed_cases: BTreeMap<String, &Value> = BTreeMap::new();
    for item in report["failures"].as_array().expect("arr") {
        let cid = item["caseId"].as_str().expect("str").to_string();
        failed_cases.insert(cid, item);
    }
    assert_eq!(
        failed_cases["downgrade-attempt"]["taxonomyClass"],
        json!(constants::TAXONOMY_ARCH_OR_CI_GAP)
    );
    assert!(failed_cases.contains_key("sealed-trace-case"));
}

#[test]
fn git_dir_env_poisoning_and_git_errors_fail_closed() {
    let root = repo_root();
    let app_qa_skill = root.join("skills/desk/app-qa/1.0.0/SKILL.md");
    let ext_tmp = ScopedTmp::new("af-sel-poison");
    let git_repo = ext_tmp.path.join("poison-git-repo");
    fs::create_dir_all(&git_repo).expect("mkdir");
    let init = Command::new("git")
        .args(["init", "-q", &git_repo.display().to_string()])
        .output()
        .expect("git init");
    assert!(init.status.success());

    let ext_git_holdout = write_benchmark(
        &git_repo.join("holdout.json"),
        &json!({
            "cases": [{
                "id": "ext.verdict",
                "kind": "content_assertion",
                "required_substrings": ["PASS", "BLOCKED", "run.done"]
            }]
        }),
        true,
    );
    let fake_repo = ext_tmp.path.join("fake-repo");
    fs::create_dir_all(&fake_repo).expect("mkdir");
    let ceiling = git_repo.parent().expect("parent").display().to_string();
    let poisoned_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout"),
            ext_git_holdout.display().to_string(),
            s("--repo-root"),
            fake_repo.display().to_string(),
        ],
        &[
            ("GIT_DIR", "/nonexistent-x"),
            ("GIT_WORK_TREE", "/nonexistent-wt"),
            ("GIT_CEILING_DIRECTORIES", &ceiling),
        ],
    );
    assert_eq!(
        poisoned_proc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );
    assert!(String::from_utf8_lossy(&poisoned_proc.stderr).contains("git worktree"));

    let clean_ext = ext_tmp.path.join("outside-holdout.json");
    write_benchmark(
        &clean_ext,
        &json!({
            "cases": [{
                "id": "ext.verdict",
                "kind": "content_assertion",
                "required_substrings": ["PASS"]
            }]
        }),
        true,
    );

    assert!(
        sealed::validate_external_holdout_path_with(&clean_ext, None, |_| {
            Err("git_binary_missing".to_string())
        })
        .is_err()
    );

    assert!(
        sealed::validate_external_holdout_path_with(&clean_ext, None, |_| {
            Err("git rev-parse timed out after 5s".to_string())
        })
        .is_err()
    );

    assert!(
        sealed::validate_external_holdout_path_with(&clean_ext, None, |_| {
            Ok(sealed::GitProbeOutput {
                returncode: 128,
                stdout: String::new(),
                stderr: "fatal: detected dubious ownership in repository at '/tmp/x'".to_string(),
            })
        })
        .is_err()
    );
}

#[test]
fn secret_scan_fails_closed_on_bearer_token_overlap_and_lone_surrogate_or_oversized_input() {
    let tmp = ScopedTmp::new("af-sel-sec-failclosed");
    let synthetic_ghp = format!("ghp_{}", "B".repeat(36));
    let bearer_skill = write_skill(
        &tmp.path.join("bearer"),
        "bearer-leak-skill",
        "Check that Bearer prefixed API tokens with trailing punctuation are caught.",
        &format!(
            "# Bearer Leak Skill\n\n## Workflow\n\nNever embed Authorization: Bearer {synthetic_ghp}. Keep body comfortably above the minimum character threshold."
        ),
        "1.0.0",
        "MIT",
        &[],
    );
    let bearer_report = evaluator::evaluate_skill_bundle(&bearer_skill, None, None)
        .expect("eval bearer")
        .report;
    assert_eq!(bearer_report["passed"], json!(false));
    assert_eq!(
        bearer_report["taxonomySummary"]["hasArchOrCiGap"],
        json!(true)
    );
    assert!(
        bearer_report["failures"]
            .as_array()
            .expect("failures")
            .iter()
            .any(|f| f["checkId"] == json!("safety.no_secret_leak"))
    );

    let surrogate_skill = write_skill(
        &tmp.path.join("surrogate"),
        "surrogate-skill",
        "Check that lone surrogate escape triggers fail-closed secret scan rejection.",
        "# Surrogate Skill\n\n## Workflow\n\nMalformed surrogate escape \\ud800 in text must fail closed rather than passing safety checks silently.",
        "1.0.0",
        "MIT",
        &[],
    );
    let surrogate_report = evaluator::evaluate_skill_bundle(&surrogate_skill, None, None)
        .expect("eval surrogate")
        .report;
    assert_eq!(surrogate_report["passed"], json!(false));
    assert_eq!(
        surrogate_report["taxonomySummary"]["hasArchOrCiGap"],
        json!(true)
    );
    assert!(
        surrogate_report["failures"]
            .as_array()
            .expect("failures")
            .iter()
            .any(|f| f["checkId"] == json!("safety.no_secret_leak"))
    );

    let non_string_trace_bench = json!({
        "cases": [{
            "id": "trace-non-string",
            "kind": "trace_replay",
            "trace": {
                "output": {"header": format!("Bearer {synthetic_ghp}.")},
                "tools_used": [],
                "checks": {}
            }
        }]
    });
    let clean_skill = write_skill(
        &tmp.path.join("clean"),
        "clean-trace-skill",
        "Verify non-string trace outputs are serialized and scanned for secrets.",
        "# Clean Trace Skill\n\n## Workflow\n\nClean body text exceeding minimum length with zero secret material inside the skill document itself.",
        "1.0.0",
        "MIT",
        &[],
    );
    let trace_report =
        evaluator::evaluate_skill_bundle(&clean_skill, Some(&non_string_trace_bench), None)
            .expect("eval trace")
            .report;
    assert_eq!(trace_report["passed"], json!(false));
    assert!(
        trace_report["failures"]
            .as_array()
            .expect("failures")
            .iter()
            .any(|f| f["checkId"] == json!("trace.no_secret_leak"))
    );
}

fn is_double_colon(tokens: &[Token], texts: &[&str], idx: usize) -> bool {
    idx + 1 < tokens.len()
        && tokens[idx].kind == Kind::Punct
        && texts[idx] == ":"
        && tokens[idx + 1].kind == Kind::Punct
        && texts[idx + 1] == ":"
        && tokens[idx].end == tokens[idx + 1].start
}

fn find_matching_brace(tokens: &[Token], texts: &[&str], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, (token, text)) in tokens[open_idx..]
        .iter()
        .zip(texts[open_idx..].iter())
        .enumerate()
    {
        if token.kind == Kind::Punct && *text == "{" {
            depth += 1;
        } else if token.kind == Kind::Punct && *text == "}" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(open_idx + idx);
            }
        }
    }
    None
}

fn brace_group_contains_segment(
    src: &str,
    tokens: &[Token],
    texts: &[&str],
    open_idx: usize,
    segment: &str,
) -> bool {
    let mut depth = 0usize;
    let mut expect_item = true;
    let mut i = open_idx;
    while i < tokens.len() {
        let token = &tokens[i];
        let text = texts[i];
        if token.kind == Kind::Punct && text == "{" {
            if depth == 1 && expect_item {
                if brace_group_contains_segment(src, tokens, texts, i, segment) {
                    return true;
                }
                if let Some(close_idx) = find_matching_brace(tokens, texts, i) {
                    i = close_idx + 1;
                    expect_item = false;
                    continue;
                }
                return false;
            }
            depth += 1;
            if depth == 1 {
                expect_item = true;
            }
            i += 1;
            continue;
        }
        if token.kind == Kind::Punct && text == "}" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return false;
            }
            i += 1;
            continue;
        }
        if depth == 1 {
            if token.kind == Kind::Punct && text == "," {
                expect_item = true;
                i += 1;
                continue;
            }
            if expect_item {
                if let Some(after_attr) = outer_attribute_end(src, tokens, i) {
                    i = after_attr;
                    continue;
                }
                if token.kind == Kind::Ident
                    && text == "self"
                    && is_double_colon(tokens, texts, i + 1)
                {
                    let after_colons = i + 3;
                    if after_colons < tokens.len()
                        && tokens[after_colons].kind == Kind::Punct
                        && texts[after_colons] == "{"
                    {
                        if brace_group_contains_segment(src, tokens, texts, after_colons, segment) {
                            return true;
                        }
                        if let Some(close_idx) = find_matching_brace(tokens, texts, after_colons) {
                            i = close_idx + 1;
                            expect_item = false;
                            continue;
                        }
                        return false;
                    }
                    i = after_colons;
                    continue;
                }
                if token.kind == Kind::Ident && text == segment {
                    return true;
                }
                expect_item = false;
            }
        }
        i += 1;
    }
    false
}

fn is_colon_path(src: &str, tokens: &[Token], texts: &[&str], idx: usize, segment: &str) -> bool {
    if !is_double_colon(tokens, texts, idx + 1) {
        return false;
    }
    let next = idx + 3;
    let Some(token) = tokens.get(next) else {
        return false;
    };
    if token.kind == Kind::Ident && texts[next] == segment {
        return true;
    }
    if token.kind == Kind::Punct && texts[next] == "{" {
        return brace_group_contains_segment(src, tokens, texts, next, segment);
    }
    false
}

fn find_forbidden_network_token(src: &str) -> Option<&'static str> {
    let tokens = tokenize(src);
    let normalized: Vec<&str> = tokens
        .iter()
        .map(|t| {
            let text = t.text(src);
            if t.kind == Kind::Ident {
                text.strip_prefix("r#").unwrap_or(text)
            } else {
                text
            }
        })
        .collect();

    for (idx, token) in tokens.iter().enumerate() {
        if token.kind != Kind::Ident {
            continue;
        }
        match normalized[idx] {
            "TcpStream" => return Some("TcpStream"),
            "UdpSocket" => return Some("UdpSocket"),
            "reqwest" => return Some("reqwest"),
            "std" if is_colon_path(src, &tokens, &normalized, idx, "net") => {
                return Some("std::net");
            }
            "tokio" if is_colon_path(src, &tokens, &normalized, idx, "net") => {
                return Some("tokio::net");
            }
            _ => {}
        }
    }
    None
}

#[derive(Debug, Clone)]
enum TomlVal {
    Str(String),
    Array(Vec<TomlVal>),
    Table(BTreeMap<String, TomlVal>),
    TableArray(Vec<BTreeMap<String, TomlVal>>),
    Other,
}

struct TomlParser<'a> {
    bytes: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl<'a> TomlParser<'a> {
    fn new(src: &'a str) -> Self {
        let pos = if src.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        Self {
            bytes: src.as_bytes(),
            src,
            pos,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, needle: &str) -> bool {
        self.src[self.pos..].starts_with(needle)
    }

    fn skip_inline_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    fn skip_ws_newlines_comments(&mut self) {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n') => self.pos += 1,
                Some(b'#') => {
                    while let Some(b) = self.peek() {
                        self.pos += 1;
                        if b == b'\n' {
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
    }

    fn skip_line_tail(&mut self) -> Result<(), String> {
        self.skip_inline_ws();
        if self.peek() == Some(b'#') {
            while let Some(b) = self.peek() {
                if b == b'\n' {
                    break;
                }
                self.pos += 1;
            }
        }
        match self.peek() {
            None => Ok(()),
            Some(b'\n') => {
                self.pos += 1;
                Ok(())
            }
            Some(b'\r') => {
                self.pos += 1;
                if self.peek() == Some(b'\n') {
                    self.pos += 1;
                    Ok(())
                } else {
                    Err("unexpected CR without LF".to_string())
                }
            }
            Some(b) => Err(format!("unexpected trailing byte 0x{b:02x}")),
        }
    }

    fn parse_hex_escape(&mut self, digits: usize) -> Result<char, String> {
        let end = self
            .pos
            .checked_add(digits)
            .filter(|&e| e <= self.bytes.len())
            .ok_or_else(|| "truncated unicode escape".to_string())?;
        let hex = std::str::from_utf8(&self.bytes[self.pos..end])
            .map_err(|_| "non-utf8 unicode escape".to_string())?;
        self.pos = end;
        let code =
            u32::from_str_radix(hex, 16).map_err(|_| "invalid unicode escape hex".to_string())?;
        char::from_u32(code).ok_or_else(|| "invalid unicode scalar".to_string())
    }

    fn parse_escape(&mut self) -> Result<char, String> {
        let Some(b) = self.peek() else {
            return Err("unterminated escape".to_string());
        };
        self.pos += 1;
        match b {
            b'b' => Ok('\u{0008}'),
            b't' => Ok('\t'),
            b'n' => Ok('\n'),
            b'f' => Ok('\u{000c}'),
            b'r' => Ok('\r'),
            b'"' => Ok('"'),
            b'\\' => Ok('\\'),
            b'u' => self.parse_hex_escape(4),
            b'U' => self.parse_hex_escape(8),
            _ => Err(format!("unsupported escape \\x{b:02x}")),
        }
    }

    fn skip_optional_opening_newline(&mut self) {
        if self.peek() == Some(b'\n') {
            self.pos += 1;
        } else if self.starts_with("\r\n") {
            self.pos += 2;
        }
    }

    fn parse_multiline_basic_string(&mut self) -> Result<String, String> {
        self.pos += 3;
        self.skip_optional_opening_newline();
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            if self.starts_with("\"\"\"") {
                let mut quotes = 0usize;
                while self.bytes.get(self.pos + quotes) == Some(&b'"') {
                    quotes += 1;
                }
                if quotes > 5 {
                    return Err("too many closing quotes in multiline basic string".to_string());
                }
                for _ in 0..(quotes - 3) {
                    out.push('"');
                }
                self.pos += quotes;
                return Ok(out);
            }
            if self.peek() == Some(b'\\') {
                self.pos += 1;
                let mut probe = self.pos;
                while matches!(self.bytes.get(probe), Some(b' ' | b'\t')) {
                    probe += 1;
                }
                if self.bytes.get(probe) == Some(&b'\n')
                    || (self.bytes.get(probe) == Some(&b'\r')
                        && self.bytes.get(probe + 1) == Some(&b'\n'))
                {
                    self.pos = probe;
                    while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                        self.pos += 1;
                    }
                    continue;
                }
                out.push(self.parse_escape()?);
                continue;
            }
            let ch = self.src[self.pos..]
                .chars()
                .next()
                .ok_or_else(|| "unexpected EOF".to_string())?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        Err("unterminated multiline basic string".to_string())
    }

    fn parse_basic_string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            match self.peek() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    out.push(self.parse_escape()?);
                }
                Some(b'\n' | b'\r') => {
                    return Err("newline inside basic string".to_string());
                }
                Some(_) => {
                    let ch = self.src[self.pos..]
                        .chars()
                        .next()
                        .ok_or_else(|| "unexpected EOF".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
                None => break,
            }
        }
        Err("unterminated basic string".to_string())
    }

    fn parse_multiline_literal_string(&mut self) -> Result<String, String> {
        self.pos += 3;
        self.skip_optional_opening_newline();
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            if self.starts_with("'''") {
                let mut quotes = 0usize;
                while self.bytes.get(self.pos + quotes) == Some(&b'\'') {
                    quotes += 1;
                }
                if quotes > 5 {
                    return Err("too many closing quotes in multiline literal string".to_string());
                }
                for _ in 0..(quotes - 3) {
                    out.push('\'');
                }
                self.pos += quotes;
                return Ok(out);
            }
            let ch = self.src[self.pos..]
                .chars()
                .next()
                .ok_or_else(|| "unexpected EOF".to_string())?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        Err("unterminated multiline literal string".to_string())
    }

    fn parse_literal_string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let start = self.pos;
        while let Some(b) = self.peek() {
            match b {
                b'\'' => {
                    let out = self.src[start..self.pos].to_string();
                    self.pos += 1;
                    return Ok(out);
                }
                b'\n' | b'\r' => return Err("newline inside literal string".to_string()),
                _ => self.pos += 1,
            }
        }
        Err("unterminated literal string".to_string())
    }

    fn parse_key_segment(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(b'"') if !self.starts_with("\"\"\"") => self.parse_basic_string(),
            Some(b'\'') if !self.starts_with("'''") => self.parse_literal_string(),
            Some(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' => {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                Ok(self.src[start..self.pos].to_string())
            }
            _ => Err("invalid TOML key segment".to_string()),
        }
    }

    fn parse_key_path(&mut self) -> Result<Vec<String>, String> {
        let mut path = Vec::new();
        loop {
            self.skip_inline_ws();
            path.push(self.parse_key_segment()?);
            self.skip_inline_ws();
            if self.peek() == Some(b'.') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(path)
    }

    fn parse_array(&mut self) -> Result<TomlVal, String> {
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws_newlines_comments();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(TomlVal::Array(items));
            }
            items.push(self.parse_value()?);
            self.skip_ws_newlines_comments();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(TomlVal::Array(items));
                }
                _ => return Err("expected ',' or ']' in TOML array".to_string()),
            }
        }
    }

    fn parse_inline_table(&mut self) -> Result<TomlVal, String> {
        self.pos += 1;
        let mut table = BTreeMap::new();
        loop {
            self.skip_ws_newlines_comments();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(TomlVal::Table(table));
            }
            let key_path = self.parse_key_path()?;
            self.skip_inline_ws();
            if self.peek() != Some(b'=') {
                return Err("expected '=' in inline table".to_string());
            }
            self.pos += 1;
            self.skip_ws_newlines_comments();
            let val = self.parse_value()?;
            insert_toml_path(&mut table, &key_path, val)?;
            self.skip_ws_newlines_comments();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(TomlVal::Table(table));
                }
                _ => return Err("expected ',' or '}' in inline table".to_string()),
            }
        }
    }

    fn parse_value(&mut self) -> Result<TomlVal, String> {
        self.skip_inline_ws();
        if self.starts_with("\"\"\"") {
            return self.parse_multiline_basic_string().map(TomlVal::Str);
        }
        if self.peek() == Some(b'"') {
            return self.parse_basic_string().map(TomlVal::Str);
        }
        if self.starts_with("'''") {
            return self.parse_multiline_literal_string().map(TomlVal::Str);
        }
        if self.peek() == Some(b'\'') {
            return self.parse_literal_string().map(TomlVal::Str);
        }
        if self.peek() == Some(b'[') {
            return self.parse_array();
        }
        if self.peek() == Some(b'{') {
            return self.parse_inline_table();
        }
        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(b, b',' | b']' | b'}' | b'#' | b'\r' | b'\n') {
                break;
            }
            self.pos += 1;
        }
        let raw = self.src[start..self.pos].trim();
        if raw.is_empty() || !is_valid_toml_scalar(raw) {
            return Err(format!("invalid TOML scalar value '{raw}'"));
        }
        Ok(TomlVal::Other)
    }

    fn parse_document(&mut self) -> Result<BTreeMap<String, TomlVal>, String> {
        let mut root = BTreeMap::new();
        let mut current_path: Vec<String> = Vec::new();
        loop {
            self.skip_ws_newlines_comments();
            let Some(b) = self.peek() else {
                break;
            };
            if b == b'[' {
                if self.starts_with("[[") {
                    self.pos += 2;
                    let header_path = self.parse_key_path()?;
                    self.skip_inline_ws();
                    if !self.starts_with("]]") {
                        return Err("expected ']]' closing array table".to_string());
                    }
                    self.pos += 2;
                    self.skip_line_tail()?;
                    push_toml_array_table(&mut root, &header_path)?;
                    current_path = header_path;
                } else {
                    self.pos += 1;
                    let header_path = self.parse_key_path()?;
                    self.skip_inline_ws();
                    if self.peek() != Some(b']') {
                        return Err("expected ']' closing table header".to_string());
                    }
                    self.pos += 1;
                    self.skip_line_tail()?;
                    ensure_toml_header_table(&mut root, &header_path)?;
                    current_path = header_path;
                }
                continue;
            }
            let key_path = self.parse_key_path()?;
            self.skip_inline_ws();
            if self.peek() != Some(b'=') {
                return Err("expected '=' after key".to_string());
            }
            self.pos += 1;
            let value = self.parse_value()?;
            self.skip_line_tail()?;
            let active_table = resolve_header_parent(&mut root, &current_path)?;
            insert_toml_path(active_table, &key_path, value)?;
        }
        Ok(root)
    }
}

fn is_valid_digits_with_sep(s: &str, radix_check: impl Fn(u8) -> bool) -> bool {
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    if bytes[0] == b'_' || bytes[bytes.len() - 1] == b'_' {
        return false;
    }
    let mut prev_underscore = false;
    for &b in bytes {
        if b == b'_' {
            if prev_underscore {
                return false;
            }
            prev_underscore = true;
        } else if radix_check(b) {
            prev_underscore = false;
        } else {
            return false;
        }
    }
    true
}

fn parse_exact_digits(s: &str, len: usize) -> Option<u32> {
    if s.len() == len && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse::<u32>().ok()
    } else {
        None
    }
}

fn is_leap_year(year: u32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: u32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

fn is_valid_toml_date(s: &str) -> bool {
    let mut parts = s.split('-');
    let (Some(y_s), Some(m_s), Some(d_s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Some(year), Some(month), Some(day)) = (
        parse_exact_digits(y_s, 4),
        parse_exact_digits(m_s, 2),
        parse_exact_digits(d_s, 2),
    ) else {
        return false;
    };
    let Some(max_day) = days_in_month(year, month) else {
        return false;
    };
    (1..=max_day).contains(&day)
}

fn parse_toml_time(s: &str) -> Option<(u32, u32, u32)> {
    let (hms, frac) = match s.split_once('.') {
        Some((h, f)) => (h, Some(f)),
        None => (s, None),
    };
    let mut parts = hms.split(':');
    let (Some(h_s), Some(m_s), Some(s_s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let (Some(hour), Some(minute), Some(second)) = (
        parse_exact_digits(h_s, 2),
        parse_exact_digits(m_s, 2),
        parse_exact_digits(s_s, 2),
    ) else {
        return None;
    };
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    if let Some(f) = frac
        && (f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((hour, minute, second))
}

fn is_valid_leap_second_time(hour: u32, minute: u32, offset_mins: i32) -> bool {
    let local_mins = (hour * 60 + minute) as i32;
    (local_mins - offset_mins).rem_euclid(24 * 60) == 23 * 60 + 59
}

fn is_valid_toml_datetime(s: &str) -> bool {
    if is_valid_toml_date(s) {
        return true;
    }
    if let Some((hour, minute, second)) = parse_toml_time(s) {
        return second < 60 || is_valid_leap_second_time(hour, minute, 0);
    }
    if s.len() < 12 {
        return false;
    }
    if !matches!(s.as_bytes()[10], b'T' | b't' | b' ') {
        return false;
    }
    if !is_valid_toml_date(&s[..10]) {
        return false;
    }
    let rest = &s[11..];
    let (time_part, offset_mins) = if let Some(stripped) = rest.strip_suffix(['Z', 'z']) {
        (stripped, 0)
    } else if rest.len() >= 6 {
        let sign_idx = rest.len() - 6;
        let tail = &rest[sign_idx..];
        let tail_bytes = tail.as_bytes();
        if matches!(tail_bytes[0], b'+' | b'-') && tail_bytes[3] == b':' {
            let (Some(off_h), Some(off_m)) = (
                parse_exact_digits(&tail[1..3], 2),
                parse_exact_digits(&tail[4..6], 2),
            ) else {
                return false;
            };
            if off_h > 23 || off_m > 59 {
                return false;
            }
            let abs_mins = (off_h * 60 + off_m) as i32;
            let signed_mins = if tail_bytes[0] == b'+' {
                abs_mins
            } else {
                -abs_mins
            };
            (&rest[..sign_idx], signed_mins)
        } else {
            (rest, 0)
        }
    } else {
        (rest, 0)
    };
    let Some((hour, minute, second)) = parse_toml_time(time_part) else {
        return false;
    };
    second < 60 || is_valid_leap_second_time(hour, minute, offset_mins)
}

fn is_valid_toml_number(s: &str) -> bool {
    if matches!(s, "inf" | "+inf" | "-inf" | "nan" | "+nan" | "-nan") {
        return true;
    }
    if let Some(hex) = s.strip_prefix("0x") {
        return is_valid_digits_with_sep(hex, |b| b.is_ascii_hexdigit());
    }
    if let Some(oct) = s.strip_prefix("0o") {
        return is_valid_digits_with_sep(oct, |b| matches!(b, b'0'..=b'7'));
    }
    if let Some(bin) = s.strip_prefix("0b") {
        return is_valid_digits_with_sep(bin, |b| matches!(b, b'0' | b'1'));
    }
    let unsigned = s
        .strip_prefix('+')
        .or_else(|| s.strip_prefix('-'))
        .unwrap_or(s);
    let (mantissa, exp) = match unsigned.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (unsigned, None),
    };
    let mantissa_ok = match mantissa.split_once('.') {
        Some((int_part, frac_part)) => {
            is_valid_digits_with_sep(int_part, |b| b.is_ascii_digit())
                && is_valid_digits_with_sep(frac_part, |b| b.is_ascii_digit())
        }
        None => is_valid_digits_with_sep(mantissa, |b| b.is_ascii_digit()),
    };
    if !mantissa_ok {
        return false;
    }
    match exp {
        Some(e) => {
            let exp_digits = e
                .strip_prefix('+')
                .or_else(|| e.strip_prefix('-'))
                .unwrap_or(e);
            is_valid_digits_with_sep(exp_digits, |b| b.is_ascii_digit())
        }
        None => true,
    }
}

fn is_valid_toml_scalar(raw: &str) -> bool {
    if !raw.is_ascii() {
        return false;
    }
    matches!(raw, "true" | "false") || is_valid_toml_number(raw) || is_valid_toml_datetime(raw)
}

fn resolve_header_parent<'a>(
    root: &'a mut BTreeMap<String, TomlVal>,
    path: &[String],
) -> Result<&'a mut BTreeMap<String, TomlVal>, String> {
    let mut current = root;
    for seg in path {
        if !current.contains_key(seg) {
            current.insert(seg.clone(), TomlVal::Table(BTreeMap::new()));
        }
        current = match current.get_mut(seg) {
            Some(TomlVal::Table(next)) => next,
            Some(TomlVal::TableArray(items)) => items
                .last_mut()
                .ok_or_else(|| format!("empty TOML array table '{seg}'"))?,
            _ => return Err(format!("TOML key conflict at '{seg}'")),
        };
    }
    Ok(current)
}

fn ensure_toml_header_table(
    root: &mut BTreeMap<String, TomlVal>,
    path: &[String],
) -> Result<(), String> {
    let Some((last, parents)) = path.split_last() else {
        return Err("empty TOML table header".to_string());
    };
    let parent = resolve_header_parent(root, parents)?;
    match parent.get(last) {
        Some(TomlVal::Table(_)) => Ok(()),
        Some(_) => Err(format!("TOML key conflict at '{last}'")),
        None => {
            parent.insert(last.clone(), TomlVal::Table(BTreeMap::new()));
            Ok(())
        }
    }
}

fn push_toml_array_table(
    root: &mut BTreeMap<String, TomlVal>,
    path: &[String],
) -> Result<(), String> {
    let Some((last, parents)) = path.split_last() else {
        return Err("empty TOML array table path".to_string());
    };
    let parent = resolve_header_parent(root, parents)?;
    match parent.get_mut(last) {
        Some(TomlVal::TableArray(items)) => {
            items.push(BTreeMap::new());
            Ok(())
        }
        Some(_) => Err(format!("TOML key conflict at '{last}'")),
        None => {
            parent.insert(last.clone(), TomlVal::TableArray(vec![BTreeMap::new()]));
            Ok(())
        }
    }
}

fn ensure_toml_table<'a>(
    root: &'a mut BTreeMap<String, TomlVal>,
    path: &[String],
) -> Result<&'a mut BTreeMap<String, TomlVal>, String> {
    let mut current = root;
    for seg in path {
        match current.get(seg) {
            Some(TomlVal::Table(_)) => {}
            Some(_) => return Err(format!("TOML key conflict at '{seg}'")),
            None => {
                current.insert(seg.clone(), TomlVal::Table(BTreeMap::new()));
            }
        }
        let Some(TomlVal::Table(next)) = current.get_mut(seg) else {
            unreachable!()
        };
        current = next;
    }
    Ok(current)
}

fn insert_toml_path(
    root: &mut BTreeMap<String, TomlVal>,
    path: &[String],
    value: TomlVal,
) -> Result<(), String> {
    let Some((last, parents)) = path.split_last() else {
        return Err("empty TOML key path".to_string());
    };
    let current = ensure_toml_table(root, parents)?;
    if current.contains_key(last) {
        return Err(format!("duplicate TOML key '{last}'"));
    }
    current.insert(last.clone(), value);
    Ok(())
}

fn check_dep_table(
    table: &BTreeMap<String, TomlVal>,
    tokio_aliases: &mut BTreeSet<String>,
    overridden_non_tokio: &mut BTreeSet<String>,
) -> Option<&'static str> {
    for (dep_key, dep_val) in table {
        let pkg = match dep_val {
            TomlVal::Table(entries) => match entries.get("package") {
                Some(TomlVal::Str(name)) => Some(name.as_str()),
                _ => None,
            },
            _ => None,
        };
        let effective_pkg = pkg.unwrap_or(dep_key.as_str());
        if effective_pkg == "reqwest" {
            return Some("reqwest");
        }
        if effective_pkg == "tokio" {
            tokio_aliases.insert(dep_key.clone());
            if let TomlVal::Table(entries) = dep_val
                && let Some(TomlVal::Array(features)) = entries.get("features")
                && features.iter().any(
                    |item| matches!(item, TomlVal::Str(s) if matches!(s.as_str(), "net" | "full")),
                )
            {
                return Some("tokio::net");
            }
        } else if dep_key == "tokio" {
            overridden_non_tokio.insert(dep_key.clone());
        }
    }
    None
}

fn find_forbidden_cargo_network_dep(toml_text: &str) -> Option<&'static str> {
    let Ok(root) = TomlParser::new(toml_text).parse_document() else {
        return Some("invalid_cargo_toml");
    };
    const DEP_SECTIONS: [&str; 5] = [
        "dependencies",
        "dev-dependencies",
        "dev_dependencies",
        "build-dependencies",
        "build_dependencies",
    ];
    let mut tokio_aliases = BTreeSet::new();
    let mut overridden_non_tokio = BTreeSet::new();
    for section in DEP_SECTIONS {
        match root.get(section) {
            Some(TomlVal::Table(deps)) => {
                if let Some(hit) =
                    check_dep_table(deps, &mut tokio_aliases, &mut overridden_non_tokio)
                {
                    return Some(hit);
                }
            }
            Some(TomlVal::TableArray(_)) => return Some("invalid_cargo_toml"),
            _ => {}
        }
    }
    match root.get("target") {
        Some(TomlVal::Table(targets)) => {
            for target_val in targets.values() {
                let target_table = match target_val {
                    TomlVal::Table(t) => t,
                    TomlVal::TableArray(_) => return Some("invalid_cargo_toml"),
                    _ => continue,
                };
                for section in DEP_SECTIONS {
                    match target_table.get(section) {
                        Some(TomlVal::Table(deps)) => {
                            if let Some(hit) =
                                check_dep_table(deps, &mut tokio_aliases, &mut overridden_non_tokio)
                            {
                                return Some(hit);
                            }
                        }
                        Some(TomlVal::TableArray(_)) => return Some("invalid_cargo_toml"),
                        _ => {}
                    }
                }
            }
        }
        Some(TomlVal::TableArray(_)) => return Some("invalid_cargo_toml"),
        _ => {}
    }
    if let Some(TomlVal::Table(features)) = root.get("features") {
        for feat_val in features.values() {
            let TomlVal::Array(entries) = feat_val else {
                continue;
            };
            for entry in entries {
                let TomlVal::Str(spec) = entry else {
                    continue;
                };
                if let Some((raw_dep, feat)) = spec.split_once('/') {
                    let dep_name = raw_dep.strip_suffix('?').unwrap_or(raw_dep);
                    let is_tokio = tokio_aliases.contains(dep_name)
                        || (dep_name == "tokio" && !overridden_non_tokio.contains("tokio"));
                    if is_tokio && matches!(feat, "net" | "full") {
                        return Some("tokio::net");
                    }
                }
            }
        }
    }
    None
}

#[test]
fn regex_quantifier_above_cap_fails_closed_and_crate_has_zero_network_imports() {
    let tmp = ScopedTmp::new("af-sel-regex-cap");
    let skill = write_skill(
        &tmp.path.join("base"),
        "regex-cap-skill",
        "Verify excessive regex quantifiers do not silently clamp to 256 repetitions.",
        &format!(
            "# Regex Cap Skill\n\n## Workflow\n\n{} padded text exceeding minimum body character threshold cleanly.",
            "X".repeat(300)
        ),
        "1.0.0",
        "MIT",
        &[],
    );
    let bench = json!({
        "cases": [{
            "id": "huge-quantifier",
            "kind": "content_assertion",
            "required_regexes": ["X{1000}"]
        }]
    });
    let report = evaluator::evaluate_skill_bundle(&skill, Some(&bench), None)
        .expect("eval")
        .report;
    assert_eq!(report["passed"], json!(false));

    for allowed_src in [
        r#"fn is_hot(trimmed: &str) -> bool { trimmed.contains("reqwest::") }"#,
        r##"fn desc() -> &'static str { r#"use reqwest::Client; tokio::net::TcpStream"# }"##,
        r##"fn bytes() -> &'static [u8] { br#"std::net::UdpSocket"# }"##,
        r#"fn escaped() -> &'static str { "a \"reqwest::\" b" }"#,
        r#"fn group_literal() -> &'static str { "use std::{net::TcpListener};" }"#,
        r#"use std::{io::{self, Read}, fs::File};"#,
        r#"use std::{io, fs as net};"#,
    ] {
        assert_eq!(
            find_forbidden_network_token(allowed_src),
            None,
            "string literal pattern must not trigger false positive: {allowed_src}"
        );
    }

    for (forbidden_src, expected) in [
        ("use reqwest::Client;", "reqwest"),
        (
            r#"fn f() { let _ = reqwest::blocking::get("https://example.com"); }"#,
            "reqwest",
        ),
        ("use r#reqwest::Client;", "reqwest"),
        ("use tokio::net::TcpStream;", "tokio::net"),
        ("use tokio::net::TcpListener;", "tokio::net"),
        ("use tokio::{io, net::TcpStream};", "tokio::net"),
        ("use tokio::{io, net::TcpListener};", "tokio::net"),
        ("use std::net::Ipv4Addr;", "std::net"),
        ("use std :: net :: Ipv4Addr;", "std::net"),
        ("use std::{net::TcpListener};", "std::net"),
        ("use std::{io, net::TcpListener};", "std::net"),
        ("use std::{io, {net::Ipv4Addr}};", "std::net"),
        ("use std::{{net::TcpListener}};", "std::net"),
        ("use std::{net};", "std::net"),
        ("use ::std::{net::TcpListener};", "std::net"),
        ("use std :: { io , net :: Ipv4Addr };", "std::net"),
        ("fn f(s: TcpStream) {}", "TcpStream"),
        ("fn f(s: UdpSocket) {}", "UdpSocket"),
        (
            r#"fn f() { let _ = "safe\""; let _ = reqwest::get("x"); }"#,
            "reqwest",
        ),
    ] {
        assert_eq!(
            find_forbidden_network_token(forbidden_src),
            Some(expected),
            "forbidden network code must be rejected: {forbidden_src}"
        );
    }

    for allowed_toml in [
        "[package]\nname = \"demo\"\ndescription = \"reqwest\"\n",
        "[dependencies]\n# reqwest = \"0.12\"\ntokio = { version = \"1\", features = [\"rt\", \"macros\"] }\n",
        "[dependencies]\ntokio = { package = \"not-tokio\", version = \"1\" }\n[features]\nmode = [\"tokio/net\"]\n",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\ncreated = 2026-12-29T03:39:01Z\n[dependencies]\ntokio = { version = \"1\", optional = true, features = [\"rt\"] }\n",
        "[[bin]]\nname = \"a\"\n[bin.meta]\nk = 1\n[[bin]]\nname = \"b\"\n[bin.meta]\nk = 2\n",
        "[[array]]\nname = \"first\"\n[array.sub]\nflag = true\n[[array]]\nname = \"second\"\n[array.sub]\nflag = false\n",
        "[[fruits]]\nname = \"apple\"\n[[fruits.varieties]]\nname = \"red\"\n[fruits.varieties.meta]\nk = 1\n[[fruits.varieties]]\nname = \"green\"\n[fruits.varieties.meta]\nk = 2\n[[fruits]]\nname = \"banana\"\n[[fruits.varieties]]\nname = \"plantain\"\n[fruits.varieties.meta]\nk = 3\n",
        "[meta]\nleap = 2024-02-29\ncentury_leap = 2000-02-29\nts = 2026-12-31T23:59:60.123Z\nts_neg = 2026-12-31T18:59:60-05:00\nts_pos = 2027-01-01T08:59:60.123+09:00\n",
    ] {
        assert_eq!(
            find_forbidden_cargo_network_dep(allowed_toml),
            None,
            "non-network Cargo.toml must pass: {allowed_toml}"
        );
    }

    for (forbidden_toml, expected) in [
        ("[dependencies]\nreqwest = \"0.12\"\n", "reqwest"),
        ("[dev-dependencies]\nreqwest.workspace = true\n", "reqwest"),
        (
            "[dependencies]\nhttp_client = { package = \"reqwest\", version = \"0.12\" }\n",
            "reqwest",
        ),
        ("[dependencies.reqwest]\nversion = \"0.12\"\n", "reqwest"),
        (
            "[dependencies]\ntokio = { version = \"1\", features = [\"rt\", \"net\"] }\n",
            "tokio::net",
        ),
        (
            "[dependencies.tokio]\nversion = \"1\"\nfeatures = [\n  \"rt\",\n  \"full\",\n]\n",
            "tokio::net",
        ),
        (
            "[dependencies]\nruntime = { package = \"tokio\", version = \"1\", features = [\"full\"] }\n",
            "tokio::net",
        ),
        (
            "[dependencies.rt]\nfeatures = [\"net\"]\npackage = \"tokio\"\n",
            "tokio::net",
        ),
        (
            "[dependencies]\nrt.package = \"tokio\"\nrt.features = [\"net\"]\n",
            "tokio::net",
        ),
        (
            "[dependencies]\ntokio = { version = \"1\", features = [\n \"net\"] }\n",
            "tokio::net",
        ),
        (
            "[dependencies.tokio]\nfeatures = [\n \"rt\",\n \"net\"]\n",
            "tokio::net",
        ),
        ("[features]\nenable-net = [\"tokio/net\"]\n", "tokio::net"),
        ("[features]\nenable-full = [\"tokio/full\"]\n", "tokio::net"),
        (
            "[features]\nenable-opt-net = [\"tokio?/net\"]\n",
            "tokio::net",
        ),
        (
            "[features]\nenable-opt-full = [\"tokio?/full\"]\n",
            "tokio::net",
        ),
        (
            "[dependencies]\nrt = { package = \"tokio\", version = \"1\", optional = true }\n[features]\nnet-mode = [\"rt/net\"]\n",
            "tokio::net",
        ),
        (
            "[dependencies]\nrt = { package = \"tokio\", version = \"1\", optional = true }\n[features]\nfull-mode = [\"rt/full\"]\n",
            "tokio::net",
        ),
        (
            "[dependencies]\nrt = { package = \"tokio\", version = \"1\", optional = true }\n[features]\nopt-net = [\"rt?/net\"]\n",
            "tokio::net",
        ),
        ("dependencies.reqwest = \"0.12\"\n", "reqwest"),
        (
            "[target.'cfg(unix)']\ndependencies.reqwest = \"0.12\"\n",
            "reqwest",
        ),
        (
            "[target.'cfg(unix)'.dependencies]\nreqwest = \"0.12\"\n",
            "reqwest",
        ),
        (
            "[dependencies]\nhttp_client = { package = \"\"\"reqwest\"\"\", version = \"0.12\" }\n",
            "reqwest",
        ),
        (
            "[dependencies]\nhttp_client = { package = \"\\u0072eqwest\", version = \"0.12\" }\n",
            "reqwest",
        ),
        (
            "[dependencies]\ntokio = { version = \"1\", features = [\"\\u006eet\"] }\n",
            "tokio::net",
        ),
        (
            "[dependencies.tokio]\nversion = \"1\"\nfeatures = [\"net\"]\nfeatures = [\"rt\"]\n",
            "invalid_cargo_toml",
        ),
        (
            "[dependencies]\ntokio = { version = \"1\", features = [\"net\"], features = [\"rt\"] }\n",
            "invalid_cargo_toml",
        ),
        (
            "[dependencies]\ntokio = \"1\"\n[dependencies.tokio]\nfeatures = [\"rt\"]\n",
            "invalid_cargo_toml",
        ),
        ("[dependencies]\nreqwest = \n", "invalid_cargo_toml"),
        (
            "[dependencies]\nhttp_client = reqwest\n",
            "invalid_cargo_toml",
        ),
        (
            "[dependencies]\ntokio = { version = 1..2 }\n",
            "invalid_cargo_toml",
        ),
        ("[dev_dependencies]\nreqwest = \"0.12\"\n", "reqwest"),
        ("[build_dependencies]\nreqwest = \"0.12\"\n", "reqwest"),
        (
            "[target.'cfg(unix)'.dev_dependencies]\nreqwest = \"0.12\"\n",
            "reqwest",
        ),
        (
            "[target.'cfg(unix)'.build_dependencies]\ntokio = { version = \"1\", features = [\"net\"] }\n",
            "tokio::net",
        ),
        (
            "[[bin]]\nname = \"a\"\nname = \"dup\"\n",
            "invalid_cargo_toml",
        ),
        (
            "[[bin]]\nname = \"a\"\n[bin.meta]\nk = 1\nk = 2\n",
            "invalid_cargo_toml",
        ),
        (
            "[[bin]]\nname = \"a\"\n[bin.meta]\nk = 1\n[[bin]]\nname = \"b\"\n[bin.meta]\nk = 1\n[bin.meta]\nk = 2\n",
            "invalid_cargo_toml",
        ),
        (
            "[[bin]]\nname = \"a\"\n[bin]\nother = 1\n",
            "invalid_cargo_toml",
        ),
        ("[meta]\nd = 2026-99-99\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-02-30\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-02-29\n", "invalid_cargo_toml"),
        ("[meta]\nd = 1900-02-29\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-00-01\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-01-00\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-04-31\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-01-01T25:00:00Z\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-01-01T23:60:00Z\n", "invalid_cargo_toml"),
        ("[meta]\nd = 2026-01-01T23:59:61Z\n", "invalid_cargo_toml"),
        (
            "[meta]\nd = 2026-01-01T12:00:00+25:00\n",
            "invalid_cargo_toml",
        ),
        (
            "[meta]\nd = 2026-01-01T12:00:00-05:60\n",
            "invalid_cargo_toml",
        ),
        (
            "[meta]\nts = 2026-12-29T23:59:60.123+09:00\n",
            "invalid_cargo_toml",
        ),
        ("[meta]\nts = 2026-12-29T12:34:60Z\n", "invalid_cargo_toml"),
        (
            "[[dependencies]]\nname = \"reqwest\"\n",
            "invalid_cargo_toml",
        ),
        (
            "[[target.'cfg(unix)'.dependencies]]\nname = \"reqwest\"\n",
            "invalid_cargo_toml",
        ),
        ("[[target]]\nname = \"unix\"\n", "invalid_cargo_toml"),
        (
            "[[target.'cfg(unix)']]\nname = \"a\"\n",
            "invalid_cargo_toml",
        ),
    ] {
        assert_eq!(
            find_forbidden_cargo_network_dep(forbidden_toml),
            Some(expected),
            "forbidden Cargo.toml dependency must be rejected: {forbidden_toml}"
        );
    }

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml_path = manifest_dir.join("Cargo.toml");
    let cargo_toml = fs::read_to_string(&cargo_toml_path).expect("read Cargo.toml");
    if let Some(tok) = find_forbidden_cargo_network_dep(&cargo_toml) {
        panic!(
            "Layer-0 crate must not depend on network symbol '{tok}' in {}",
            cargo_toml_path.display()
        );
    }

    let src_root = manifest_dir.join("src");
    let mut stack = vec![src_root];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read_dir").flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                let text = fs::read_to_string(&p).expect("read rs");
                if let Some(tok) = find_forbidden_network_token(&text) {
                    panic!(
                        "Layer-0 crate must not reference network symbol '{tok}' in {}",
                        p.display()
                    );
                }
            }
        }
    }
}

#[test]
fn layer1_rejects_blank_and_same_family_models_via_config_and_cli() {
    for (exec_m, judge_m) in [
        ("", ""),
        ("   ", "gpt-5.4"),
        ("claude-opus-4-6", ""),
        ("claude-opus-4-6", "claude-sonnet-4-6"),
        ("opus low", "opus-high"),
        ("gpt-5.4", "gpt-5.4-xhigh"),
        ("gemini-2.5-pro", "gemini-2.5-flash"),
    ] {
        assert!(
            runner::HillClimbConfig {
                layer: 1,
                budget_usd: 1.0,
                executor_model: exec_m.to_string(),
                judge_model: judge_m.to_string(),
                ..Default::default()
            }
            .validate()
            .is_err(),
            "expected Layer 1 rejection for pair ({exec_m:?}, {judge_m:?})"
        );
    }

    assert!(
        runner::HillClimbConfig {
            layer: 1,
            budget_usd: 1.0,
            executor_model: "claude-opus-4-6".to_string(),
            judge_model: "gpt-5.4".to_string(),
            ..Default::default()
        }
        .validate()
        .is_ok()
    );

    let root = repo_root();
    let app_qa_skill = root.join("skills/desk/app-qa/1.0.0/SKILL.md");
    let app_qa_bench = fixtures_dir().join("app-qa.benchmark.json");

    for (exec_m, judge_m) in [("", ""), ("claude-opus-4-6", "claude-sonnet-4-6")] {
        let bad = run_cli(
            &[
                s("hill-climb"),
                s("--skill"),
                app_qa_skill.display().to_string(),
                s("--benchmark"),
                app_qa_bench.display().to_string(),
                s("--layer"),
                s("1"),
                s("--budget-usd"),
                s("1.0"),
                s("--executor-model"),
                s(exec_m),
                s("--judge-model"),
                s(judge_m),
                s("--format"),
                s("json"),
            ],
            &[],
        );
        assert_eq!(
            bad.status.code(),
            Some(constants::EXIT_USAGE_ERROR),
            "CLI must reject ({exec_m:?}, {judge_m:?}), stdout={}",
            String::from_utf8_lossy(&bad.stdout)
        );
    }

    let ok = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--benchmark"),
            app_qa_bench.display().to_string(),
            s("--layer"),
            s("1"),
            s("--budget-usd"),
            s("1.0"),
            s("--executor-model"),
            s("claude-opus-4-6"),
            s("--judge-model"),
            s("gpt-5.4"),
            s("--format"),
            s("json"),
        ],
        &[],
    );
    assert_eq!(
        ok.status.code(),
        Some(constants::EXIT_OK),
        "distinct families must pass Layer 1: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

fn write_sealed_holdout_dir(dir: &Path, count: usize, required_substring: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("mkdir holdout dir");
    let mut manifest_lines = Vec::new();
    for idx in 1..=count {
        let fname = format!("case-{idx:02}.json");
        let payload = json!({
            "id": format!("sealed-{idx:02}"),
            "kind": "content_assertion",
            "required_substrings": [required_substring]
        });
        let fpath = dir.join(&fname);
        fs::write(
            &fpath,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&payload).expect("json")
            ),
        )
        .expect("write holdout case");
        let digest = sealed::sha256_file(&fpath).expect("sha256");
        manifest_lines.push(format!("{digest}  {fname}\n"));
    }
    let manifest_path = dir.join("manifest.sha256");
    fs::write(&manifest_path, manifest_lines.concat()).expect("write manifest");
    manifest_path
}

#[test]
fn cost_parity_gate_unit_and_hill_climb_enforcement() {
    let base_ok = gates::EvalCostMetrics {
        total_tokens: Some(1000.0),
        cost_usd: Some(0.10),
    };
    let cand_within = gates::EvalCostMetrics {
        total_tokens: Some(1100.0),
        cost_usd: Some(0.11),
    };
    let pass_v =
        gates::evaluate_cost_parity(&base_ok, &cand_within, Some(1.10), true).expect("verdict");
    assert!(pass_v.passed);
    assert_eq!(pass_v.reason, constants::REASON_COST_PARITY_OK);

    let cand_token_explode = gates::EvalCostMetrics {
        total_tokens: Some(1500.0),
        cost_usd: Some(0.10),
    };
    let fail_tok = gates::evaluate_cost_parity(&base_ok, &cand_token_explode, Some(1.10), true)
        .expect("verdict");
    assert!(!fail_tok.passed);
    assert_eq!(fail_tok.reason, constants::REASON_COST_PARITY_EXCEEDED);

    let cand_usd_explode = gates::EvalCostMetrics {
        total_tokens: Some(1000.0),
        cost_usd: Some(0.25),
    };
    let fail_usd = gates::evaluate_cost_parity(&base_ok, &cand_usd_explode, Some(1.10), true)
        .expect("verdict");
    assert!(!fail_usd.passed);
    assert_eq!(fail_usd.reason, constants::REASON_COST_PARITY_EXCEEDED);

    let zero_base = gates::EvalCostMetrics {
        total_tokens: Some(0.0),
        cost_usd: Some(0.0),
    };
    let nonzero_cand = gates::EvalCostMetrics {
        total_tokens: Some(5.0),
        cost_usd: Some(0.0),
    };
    let fail_inf =
        gates::evaluate_cost_parity(&zero_base, &nonzero_cand, Some(1.10), true).expect("verdict");
    assert!(!fail_inf.passed);
    assert!(fail_inf.token_ratio_infinite);
    assert_eq!(fail_inf.reason, constants::REASON_COST_PARITY_EXCEEDED);

    let missing_v = gates::evaluate_cost_parity(
        &base_ok,
        &gates::EvalCostMetrics::default(),
        Some(1.10),
        true,
    )
    .expect("verdict");
    assert!(!missing_v.passed);
    assert_eq!(missing_v.reason, constants::REASON_COST_PARITY_DATA_MISSING);

    let mismatch_v = gates::evaluate_cost_parity(
        &base_ok,
        &gates::EvalCostMetrics {
            total_tokens: Some(1000.0),
            cost_usd: None,
        },
        Some(1.10),
        true,
    )
    .expect("verdict");
    assert!(!mismatch_v.passed);
    assert_eq!(
        mismatch_v.reason,
        constants::REASON_COST_PARITY_DATA_MISSING
    );

    assert!(
        gates::evaluate_cost_parity(
            &gates::EvalCostMetrics::default(),
            &gates::EvalCostMetrics::default(),
            None,
            false,
        )
        .is_none()
    );

    let negative_trace = json!({ "metrics": { "totalTokens": -1.0 } });
    assert!(gates::extract_cost_metrics(Some(&negative_trace)).is_err());

    let partial_cases_trace = json!({
        "cases": {
            "c1": { "tokens": 100 },
            "c2": { "output": "ok" }
        }
    });
    let partial_metrics = gates::extract_cost_metrics(Some(&partial_cases_trace)).expect("extract");
    assert_eq!(partial_metrics.total_tokens, None);

    let full_cases_trace = json!({
        "cases": {
            "c1": { "tokens": 100, "cost_usd": 0.01 },
            "c2": { "tokens": 250, "cost_usd": 0.03 }
        }
    });
    let full_metrics = gates::extract_cost_metrics(Some(&full_cases_trace)).expect("extract");
    assert_eq!(full_metrics.total_tokens, Some(350.0));
    assert_eq!(full_metrics.cost_usd, Some(0.04));

    let tmp = ScopedTmp::new("af-sel-cost");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "k1", "kind": "content_assertion", "required_substrings": ["TOKEN_A"]},
                {"id": "k2", "kind": "content_assertion", "required_substrings": ["TOKEN_B"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "cost-skill",
        "Verify cost parity gate rejects expensive token explosions cleanly.",
        "# Cost Skill\n\n## Workflow\n\nBaseline contains TOKEN_A only with detailed operational guidance exceeding the minimum body length threshold cleanly.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand_missing = write_skill(
        &tmp.path.join("cand-missing"),
        "cost-skill",
        "Verify cost parity gate rejects expensive token explosions cleanly.",
        "# Cost Skill\n\n## Workflow\n\nCandidate adds TOKEN_A and TOKEN_B with full operational guidance exceeding the minimum body length threshold cleanly.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand_expensive = write_skill(
        &tmp.path.join("cand-expensive"),
        "cost-skill",
        "Verify cost parity gate rejects expensive token explosions cleanly.",
        "# Cost Skill\n\n## Workflow\n\nExpensive candidate adds TOKEN_A and TOKEN_B with verbose detail exceeding the minimum body length threshold cleanly.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand_parity = write_skill(
        &tmp.path.join("cand-parity"),
        "cost-skill",
        "Verify cost parity gate rejects expensive token explosions cleanly.",
        "# Cost Skill\n\n## Workflow\n\nEfficient candidate adds TOKEN_A and TOKEN_B cleanly within cost parity budget bounds and exceeds minimum length.",
        "1.0.0",
        "MIT",
        &[],
    );

    let base_trace = tmp.path.join("base-trace.json");
    let exp_trace = tmp.path.join("exp-trace.json");
    let ok_trace = tmp.path.join("ok-trace.json");
    fs::write(
        &base_trace,
        json!({"metrics": {"totalTokens": 1000, "costUsd": 0.10}}).to_string(),
    )
    .expect("write base trace");
    fs::write(
        &exp_trace,
        json!({"metrics": {"totalTokens": 1800, "costUsd": 0.18}}).to_string(),
    )
    .expect("write exp trace");
    fs::write(
        &ok_trace,
        json!({"metrics": {"totalTokens": 1050, "costUsd": 0.105}}).to_string(),
    )
    .expect("write ok trace");

    let missing_cli = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--traces"),
            base_trace.display().to_string(),
            s("--candidates"),
            cand_missing.display().to_string(),
            s("--cost-parity"),
            s("--max-cost-ratio"),
            s("1.10"),
        ],
        &[],
    );
    assert_eq!(
        missing_cli.status.code(),
        Some(constants::EXIT_ESCALATE_STEP_BACK)
    );
    let missing_doc: Value = serde_json::from_slice(&missing_cli.stdout).expect("json");
    assert_eq!(missing_doc["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        missing_doc["rounds"][0]["reason"],
        json!(constants::REASON_COST_PARITY_DATA_MISSING)
    );

    let cli_proc = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--traces"),
            base_trace.display().to_string(),
            s("--candidates"),
            cand_expensive.display().to_string(),
            cand_parity.display().to_string(),
            s("--candidate-traces"),
            exp_trace.display().to_string(),
            ok_trace.display().to_string(),
            s("--cost-parity"),
            s("--max-cost-ratio"),
            s("1.10"),
        ],
        &[],
    );
    assert_eq!(
        cli_proc.status.code(),
        Some(constants::EXIT_OK),
        "stderr: {}",
        String::from_utf8_lossy(&cli_proc.stderr)
    );
    let doc: Value = serde_json::from_slice(&cli_proc.stdout).expect("json");
    assert_eq!(doc["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(doc["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        doc["rounds"][0]["reason"],
        json!(constants::REASON_COST_PARITY_EXCEEDED)
    );
    assert_eq!(doc["rounds"][0]["costParity"]["passed"], json!(false));
    assert_eq!(doc["rounds"][1]["decision"], json!("keep"));
    assert_eq!(doc["rounds"][1]["costParity"]["passed"], json!(true));
    assert_eq!(
        doc["rounds"][1]["costParity"]["reason"],
        json!(constants::REASON_COST_PARITY_OK)
    );
}

#[test]
fn noise_floor_gate_unit_and_hill_climb_enforcement() {
    let stats = gates::compute_noise_floor_stats(&[0.60, 0.60, 0.70, 0.80, 0.80]).expect("stats");
    assert_eq!(stats.count, 5);
    assert!((stats.mean - 0.70).abs() < 1e-9);
    assert!((stats.stddev - 0.10).abs() < 1e-9);
    assert!((stats.iqr - 0.20).abs() < 1e-9);

    let below = gates::evaluate_noise_floor(
        0.08,
        &[0.60, 0.60, 0.70, 0.80, 0.80],
        &[0.75, 0.79, 0.78],
        Some(0.05),
        Some(1.0),
    )
    .expect("verdict");
    assert!(!below.passed);
    assert_eq!(below.reason, constants::REASON_BELOW_NOISE_FLOOR);
    assert!((below.required_delta - 0.10).abs() < 1e-9);

    let above = gates::evaluate_noise_floor(
        0.25,
        &[0.60, 0.60, 0.70, 0.80, 0.80],
        &[0.95, 0.96, 0.94],
        Some(0.05),
        Some(2.0),
    )
    .expect("verdict");
    assert!(above.passed);
    assert_eq!(above.reason, constants::REASON_NOISE_FLOOR_OK);
    assert!((above.required_delta - 0.20).abs() < 1e-9);

    let insufficient =
        gates::evaluate_noise_floor(0.30, &[0.70], &[], None, Some(1.0)).expect("verdict");
    assert!(!insufficient.passed);
    assert_eq!(
        insufficient.reason,
        constants::REASON_NOISE_FLOOR_INSUFFICIENT_TRIALS
    );

    let min_delta_only =
        gates::evaluate_noise_floor(0.04, &[], &[], Some(0.05), None).expect("verdict");
    assert!(!min_delta_only.passed);
    assert_eq!(min_delta_only.reason, constants::REASON_BELOW_NOISE_FLOOR);

    let tmp = ScopedTmp::new("af-sel-noise");
    let cases: Vec<Value> = (1..=9)
        .map(|i| {
            json!({
                "id": format!("m{i}"),
                "kind": "content_assertion",
                "required_substrings": [format!("MARK_{i}")]
            })
        })
        .collect();
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({ "cases": cases }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "noise-skill",
        "Verify noise floor gating blocks jitter improvements cleanly.",
        "# Noise Skill\n\n## Workflow\n\nIncludes MARK_1 MARK_2 MARK_3 MARK_4 MARK_5 MARK_6 with enough text to pass static body checks.",
        "1.0.0",
        "MIT",
        &[],
    );
    let jitter_cand = write_skill(
        &tmp.path.join("jitter"),
        "noise-skill",
        "Verify noise floor gating blocks jitter improvements cleanly.",
        "# Noise Skill\n\n## Workflow\n\nIncludes MARK_1 MARK_2 MARK_3 MARK_4 MARK_5 MARK_6 MARK_7 with a small gain inside noise floor.",
        "1.0.0",
        "MIT",
        &[],
    );
    let strong_cand = write_skill(
        &tmp.path.join("strong"),
        "noise-skill",
        "Verify noise floor gating blocks jitter improvements cleanly.",
        "# Noise Skill\n\n## Workflow\n\nIncludes MARK_1 MARK_2 MARK_3 MARK_4 MARK_5 MARK_6 MARK_7 MARK_8 MARK_9 with clear gain above noise.",
        "1.0.0",
        "MIT",
        &[],
    );
    let base_trace = tmp.path.join("base-trace.json");
    let jitter_trace = tmp.path.join("jitter-trace.json");
    let strong_trace = tmp.path.join("strong-trace.json");
    fs::write(
        &base_trace,
        json!({"metrics": {"trialScores": [0.70, 0.80, 0.90]}}).to_string(),
    )
    .expect("write base trace");
    fs::write(
        &jitter_trace,
        json!({"metrics": {"trialScores": [0.82, 0.84, 0.86]}}).to_string(),
    )
    .expect("write jitter trace");
    fs::write(
        &strong_trace,
        json!({"metrics": {"trialScores": [0.95, 0.96, 0.97]}}).to_string(),
    )
    .expect("write strong trace");

    let cli_proc = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--traces"),
            base_trace.display().to_string(),
            s("--candidates"),
            jitter_cand.display().to_string(),
            strong_cand.display().to_string(),
            s("--candidate-traces"),
            jitter_trace.display().to_string(),
            strong_trace.display().to_string(),
            s("--min-delta"),
            s("0.05"),
            s("--noise-floor-multiplier"),
            s("1.0"),
        ],
        &[],
    );
    assert_eq!(
        cli_proc.status.code(),
        Some(constants::EXIT_OK),
        "stderr: {}",
        String::from_utf8_lossy(&cli_proc.stderr)
    );
    let doc: Value = serde_json::from_slice(&cli_proc.stdout).expect("json");
    assert_eq!(doc["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(doc["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        doc["rounds"][0]["reason"],
        json!(constants::REASON_BELOW_NOISE_FLOOR)
    );
    assert_eq!(doc["rounds"][0]["noiseFloor"]["passed"], json!(false));
    assert_eq!(doc["rounds"][1]["decision"], json!("keep"));
    assert_eq!(doc["rounds"][1]["noiseFloor"]["passed"], json!(true));
}

#[test]
fn external_sealed_holdout_dir_validation_and_verdict() {
    let root = repo_root();
    let app_qa_skill = root.join("skills/desk/app-qa/1.0.0/SKILL.md");

    let in_repo_dir = fixtures_dir();
    let in_repo_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            in_repo_dir.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        in_repo_proc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );
    let in_repo_doc: Value = serde_json::from_slice(&in_repo_proc.stdout).expect("json");
    assert_eq!(
        in_repo_doc["holdoutVerdict"]["reason"],
        json!("holdout_inside_repo_root")
    );
    assert_eq!(
        in_repo_doc["holdoutVerdict"]["externalBoundaryPassed"],
        json!(false)
    );

    let ext_tmp = ScopedTmp::new("af-sel-holdout-dir");

    let small_dir = ext_tmp.path.join("small-9");
    let small_manifest = write_sealed_holdout_dir(&small_dir, 9, "PASS");
    let small_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            small_dir.display().to_string(),
            s("--holdout-manifest"),
            small_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
            s("--require-sealed-holdout"),
        ],
        &[],
    );
    assert_eq!(small_proc.status.code(), Some(constants::EXIT_USAGE_ERROR));
    let small_doc: Value = serde_json::from_slice(&small_proc.stdout).expect("json");
    assert_eq!(
        small_doc["holdoutVerdict"]["reason"],
        json!("insufficient_holdout_cases")
    );
    assert_eq!(small_doc["holdoutVerdict"]["caseCount"], json!(9));
    assert_eq!(small_doc["holdoutVerdict"]["minRequiredCases"], json!(10));

    let valid_dir = ext_tmp.path.join("valid-10");
    let valid_manifest = write_sealed_holdout_dir(&valid_dir, 10, "PASS");
    let receipt_path = ext_tmp.path.join("dir-receipt.json");
    let ok_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            valid_dir.display().to_string(),
            s("--holdout-manifest"),
            valid_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
            s("--require-sealed-holdout"),
            s("--receipt-out"),
            receipt_path.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        ok_proc.status.code(),
        Some(constants::EXIT_OK),
        "stderr: {} stdout: {}",
        String::from_utf8_lossy(&ok_proc.stderr),
        String::from_utf8_lossy(&ok_proc.stdout)
    );
    let receipt: Value =
        serde_json::from_str(&fs::read_to_string(&receipt_path).expect("read")).expect("json");
    assert_eq!(receipt["holdoutCaseCount"], json!(10));
    assert_eq!(receipt["holdoutVerdict"]["passed"], json!(true));
    assert_eq!(receipt["holdoutVerdict"]["manifestVerified"], json!(true));
    assert_eq!(
        receipt["holdoutVerdict"]["externalBoundaryPassed"],
        json!(true)
    );
    assert_eq!(receipt["holdoutVerdict"]["caseCount"], json!(10));

    let bench = fixtures_dir().join("app-qa.benchmark.json");
    let hc_ok = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--external-holdout-dir"),
            valid_dir.display().to_string(),
            s("--holdout-manifest"),
            valid_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
            s("--require-sealed-holdout"),
        ],
        &[],
    );
    assert_eq!(
        hc_ok.status.code(),
        Some(constants::EXIT_OK),
        "stderr: {}",
        String::from_utf8_lossy(&hc_ok.stderr)
    );
    let hc_doc: Value = serde_json::from_slice(&hc_ok.stdout).expect("json");
    assert_eq!(hc_doc["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(hc_doc["holdoutVerdict"]["passed"], json!(true));
    assert_eq!(hc_doc["holdoutVerdict"]["evalPassed"], json!(true));
    assert_eq!(hc_doc["holdoutVerdict"]["caseCount"], json!(10));

    let failing_holdout_dir = ext_tmp.path.join("fail-10");
    let failing_manifest = write_sealed_holdout_dir(
        &failing_holdout_dir,
        10,
        "NEVER_MATCHING_SEALED_HOLDOUT_TOKEN",
    );
    let hc_fail = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--external-holdout-dir"),
            failing_holdout_dir.display().to_string(),
            s("--holdout-manifest"),
            failing_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
            s("--require-sealed-holdout"),
        ],
        &[],
    );
    assert_eq!(
        hc_fail.status.code(),
        Some(constants::EXIT_ESCALATE_STEP_BACK)
    );
    let hc_fail_doc: Value = serde_json::from_slice(&hc_fail.stdout).expect("json");
    assert_eq!(
        hc_fail_doc["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(hc_fail_doc["holdoutVerdict"]["passed"], json!(false));
    assert_eq!(
        hc_fail_doc["holdoutVerdict"]["reason"],
        json!("holdout_evaluation_failed")
    );

    let tampered_dir = ext_tmp.path.join("tampered-10");
    let tampered_manifest = write_sealed_holdout_dir(&tampered_dir, 10, "PASS");
    fs::write(
        tampered_dir.join("case-01.json"),
        json!({"id": "sealed-01", "kind": "content_assertion", "required_substrings": ["TAMPER"]})
            .to_string(),
    )
    .expect("tamper file");
    let tamper_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            tampered_dir.display().to_string(),
            s("--holdout-manifest"),
            tampered_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        tamper_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let tamper_doc: Value = serde_json::from_slice(&tamper_proc.stdout).expect("json");
    assert_eq!(
        tamper_doc["holdoutVerdict"]["reason"],
        json!("seal_manifest_mismatch")
    );

    let injected_dir = ext_tmp.path.join("injected-11");
    let injected_manifest = write_sealed_holdout_dir(&injected_dir, 10, "PASS");
    fs::write(
        injected_dir.join("case-11.json"),
        json!({"id": "sealed-11", "kind": "content_assertion", "required_substrings": ["PASS"]})
            .to_string(),
    )
    .expect("inject unsealed case");
    let injected_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            injected_dir.display().to_string(),
            s("--holdout-manifest"),
            injected_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        injected_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let injected_doc: Value = serde_json::from_slice(&injected_proc.stdout).expect("json");
    assert_eq!(
        injected_doc["holdoutVerdict"]["reason"],
        json!("unsealed_holdout_file")
    );

    let traversal_dir = ext_tmp.path.join("traversal-10");
    write_sealed_holdout_dir(&traversal_dir, 10, "PASS");
    let fake_digest = "a".repeat(64);
    let bad_manifest = traversal_dir.join("bad.sha256");
    fs::write(&bad_manifest, format!("{fake_digest}  ../outside.json\n")).expect("write bad");
    let trav_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            traversal_dir.display().to_string(),
            s("--holdout-manifest"),
            bad_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        trav_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );

    let no_manifest_dir = ext_tmp.path.join("nomani-10");
    write_sealed_holdout_dir(&no_manifest_dir, 10, "PASS");
    fs::remove_file(no_manifest_dir.join("manifest.sha256")).expect("rm manifest");
    let nomani_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            no_manifest_dir.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        nomani_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );

    let missing_dir_flag = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--require-sealed-holdout"),
        ],
        &[],
    );
    assert_eq!(
        missing_dir_flag.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );
    assert!(
        String::from_utf8_lossy(&missing_dir_flag.stderr).contains("external_holdout_dir_required")
    );
}

#[cfg(unix)]
#[test]
fn holdout_dir_rejects_symlinks_manifest_in_repo_and_duplicate_aliases() {
    use std::os::unix::fs::symlink;

    let root = repo_root();
    let app_qa_skill = root.join("skills/desk/app-qa/1.0.0/SKILL.md");
    let ext_tmp = ScopedTmp::new("af-sel-r2-sym");

    let sym_dir = ext_tmp.path.join("sym-11");
    let sym_manifest = write_sealed_holdout_dir(&sym_dir, 10, "PASS");
    let outside_target = ext_tmp.path.join("case-11.bak");
    fs::write(
        &outside_target,
        json!({"id": "sealed-11", "kind": "content_assertion", "required_substrings": ["NEVER_MATCH"]})
            .to_string(),
    )
    .expect("write outside target");
    symlink(&outside_target, sym_dir.join("case-11.json")).expect("symlink failing case");
    let sym_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            sym_dir.display().to_string(),
            s("--holdout-manifest"),
            sym_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        sym_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let sym_doc: Value = serde_json::from_slice(&sym_proc.stdout).expect("json");
    assert_eq!(
        sym_doc["holdoutVerdict"]["reason"],
        json!("symlink_forbidden_in_holdout_dir")
    );

    let unlisted_sym_dir = ext_tmp.path.join("sym-unlisted");
    let unlisted_manifest = write_sealed_holdout_dir(&unlisted_sym_dir, 10, "PASS");
    let decoy_target = ext_tmp.path.join("decoy.txt");
    fs::write(&decoy_target, "x").expect("write decoy");
    symlink(&decoy_target, unlisted_sym_dir.join("extra-link")).expect("symlink extra");
    let unlisted_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            unlisted_sym_dir.display().to_string(),
            s("--holdout-manifest"),
            unlisted_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        unlisted_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );

    let valid_dir = ext_tmp.path.join("ext-valid");
    write_sealed_holdout_dir(&valid_dir, 10, "PASS");
    let in_repo_manifest = fixtures_dir().join("app-qa.benchmark.json.sha256");
    let in_repo_mani_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            valid_dir.display().to_string(),
            s("--holdout-manifest"),
            in_repo_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        in_repo_mani_proc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );
    let in_repo_mani_doc: Value = serde_json::from_slice(&in_repo_mani_proc.stdout).expect("json");
    assert_eq!(
        in_repo_mani_doc["holdoutVerdict"]["reason"],
        json!("holdout_inside_repo_root")
    );

    let alias_dir = ext_tmp.path.join("alias-10");
    write_sealed_holdout_dir(&alias_dir, 10, "PASS");
    let first_hash = sealed::sha256_file(&alias_dir.join("case-01.json")).expect("sha");
    let orig_manifest = fs::read_to_string(alias_dir.join("manifest.sha256")).expect("read");
    fs::write(
        alias_dir.join("manifest.sha256"),
        format!("{orig_manifest}{first_hash}  ./case-01.json\n"),
    )
    .expect("write alias manifest");
    let alias_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            alias_dir.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        alias_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let alias_doc: Value = serde_json::from_slice(&alias_proc.stdout).expect("json");
    assert_eq!(
        alias_doc["holdoutVerdict"]["reason"],
        json!("duplicate_manifest_entry")
    );

    let both_flags_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout"),
            valid_dir.join("case-01.json").display().to_string(),
            s("--external-holdout-dir"),
            valid_dir.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        both_flags_proc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );

    let mani_no_dir_vs = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--holdout-manifest"),
            valid_dir.join("manifest.sha256").display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        mani_no_dir_vs.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );

    let mani_no_dir_hc = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--benchmark"),
            fixtures_dir()
                .join("app-qa.benchmark.json")
                .display()
                .to_string(),
            s("--holdout-manifest"),
            valid_dir.join("manifest.sha256").display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        mani_no_dir_hc.status.code(),
        Some(constants::EXIT_USAGE_ERROR)
    );
}

#[test]
fn holdout_mid_run_unsealed_file_on_exhaustion_and_unevaluated_verdict() {
    let ext_tmp = ScopedTmp::new("af-sel-r2-exhaust");
    let holdout_dir = ext_tmp.path.join("holdout-10");
    let holdout_manifest = write_sealed_holdout_dir(&holdout_dir, 10, "PASS");

    let bench = write_benchmark(
        &ext_tmp.path.join("bench.json"),
        &json!({
            "cases": [{
                "id": "need-never",
                "kind": "content_assertion",
                "required_substrings": ["NEVER_PRESENT_TOKEN_R2"]
            }]
        }),
        true,
    );
    let baseline = write_skill(
        &ext_tmp.path.join("base"),
        "exhaust-skill",
        "Verify holdout rescan runs on non-pass round exhaustion exits cleanly.",
        "# Exhaust Skill\n\n## Workflow\n\nBaseline contains PASS but omits required marker while exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let config = runner::HillClimbConfig {
        max_rounds: 1,
        external_holdout_dir: Some(holdout_dir.clone()),
        holdout_manifest: Some(holdout_manifest.clone()),
        require_sealed_holdout: true,
        repo_root: Some(repo_root()),
        ..Default::default()
    };

    let clean_exhaust = runner::run_hill_climb::<
        fn(usize, &Value) -> Option<runner::CandidateProposal>,
    >(&baseline, &bench, &config, None, None, None)
    .expect("run");
    assert_eq!(
        clean_exhaust["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(clean_exhaust["holdoutVerdict"]["passed"], json!(false));
    assert_eq!(
        clean_exhaust["holdoutVerdict"]["reason"],
        json!("sealed_holdout_not_evaluated")
    );

    let dir_clone = holdout_dir.clone();
    let base_clone = baseline.clone();
    let tampered_exhaust = runner::run_hill_climb(
        &baseline,
        &bench,
        &config,
        Some(move |round_num: usize, _inc: &Value| {
            fs::write(
                dir_clone.join("case-11.json"),
                json!({"id": "sealed-11", "kind": "content_assertion", "required_substrings": ["PASS"]})
                    .to_string(),
            )
            .expect("inject unsealed file mid-run");
            Some(runner::CandidateProposal {
                round_number: round_num,
                skill_path: base_clone.clone(),
                description: String::new(),
                estimated_cost_usd: 0.0,
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("run tampered");
    assert_eq!(
        tampered_exhaust["verdict"],
        json!(constants::VERDICT_BENCHMARK_TAMPERED)
    );
    assert_eq!(
        tampered_exhaust["exitCode"],
        json!(constants::EXIT_BENCHMARK_TAMPERED)
    );
    assert_eq!(
        tampered_exhaust["holdoutVerdict"]["reason"],
        json!("holdout_dir_modified_mid_loop")
    );
}

#[test]
fn cost_parity_r2_math_case_parity_and_immutable_baseline() {
    let base = gates::EvalCostMetrics {
        total_tokens: Some(1000.0),
        cost_usd: Some(0.10),
    };
    assert!(
        gates::evaluate_cost_parity(&base, &base, Some(f64::NAN), true)
            .is_some_and(|v| !v.passed && v.reason == constants::REASON_COST_PARITY_INVALID_INPUT)
    );
    assert!(
        gates::evaluate_cost_parity(&base, &base, Some(f64::INFINITY), true)
            .is_some_and(|v| !v.passed && v.reason == constants::REASON_COST_PARITY_INVALID_INPUT)
    );
    assert!(
        gates::evaluate_cost_parity(&base, &base, Some(-1.0), true)
            .is_some_and(|v| !v.passed && v.reason == constants::REASON_COST_PARITY_INVALID_INPUT)
    );
    assert!(
        gates::evaluate_cost_parity(
            &gates::EvalCostMetrics {
                total_tokens: Some(-5.0),
                cost_usd: None,
            },
            &base,
            Some(1.10),
            false,
        )
        .is_some_and(|v| !v.passed && v.reason == constants::REASON_COST_PARITY_INVALID_INPUT)
    );
    assert!(
        gates::evaluate_cost_parity(
            &base,
            &gates::EvalCostMetrics {
                total_tokens: Some(f64::NAN),
                cost_usd: Some(0.10),
            },
            Some(1.10),
            false,
        )
        .is_some_and(|v| !v.passed && v.reason == constants::REASON_COST_PARITY_INVALID_INPUT)
    );

    let zero = gates::EvalCostMetrics {
        total_tokens: Some(0.0),
        cost_usd: Some(0.0),
    };
    let zero_ok = gates::evaluate_cost_parity(&zero, &zero, Some(0.80), true).expect("verdict");
    assert!(zero_ok.passed);
    assert_eq!(zero_ok.token_ratio, Some(0.0));
    assert_eq!(zero_ok.cost_usd_ratio, Some(0.0));

    let base_cases = json!({
        "cases": {
            "m1": { "tokens": 100 },
            "m2": { "tokens": 200 }
        }
    });
    let cand_null_case = json!({
        "cases": {
            "m1": { "tokens": 100 },
            "m2": null
        }
    });
    let cand_mismatch_ids = json!({
        "cases": {
            "m1": { "tokens": 100 },
            "m3": { "tokens": 200 }
        }
    });
    let ext_base = gates::extract_cost_metrics_with_cases(Some(&base_cases)).expect("base");
    let ext_null = gates::extract_cost_metrics_with_cases(Some(&cand_null_case)).expect("null");
    let ext_mismatch =
        gates::extract_cost_metrics_with_cases(Some(&cand_mismatch_ids)).expect("mismatch");
    let null_verdict =
        gates::evaluate_cost_parity_with_cases(&ext_base, &ext_null, Some(1.10), true)
            .expect("verdict");
    assert!(!null_verdict.passed);
    assert_eq!(
        null_verdict.reason,
        constants::REASON_COST_PARITY_DATA_MISSING
    );
    let mismatch_verdict =
        gates::evaluate_cost_parity_with_cases(&ext_base, &ext_mismatch, Some(1.10), true)
            .expect("verdict");
    assert!(!mismatch_verdict.passed);
    assert_eq!(
        mismatch_verdict.reason,
        constants::REASON_COST_PARITY_DATA_MISSING
    );

    let tmp = ScopedTmp::new("af-sel-r2-compound");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "c1", "kind": "content_assertion", "required_substrings": ["TOK_1"]},
                {"id": "c2", "kind": "content_assertion", "required_substrings": ["TOK_2"]},
                {"id": "c3", "kind": "content_assertion", "required_substrings": ["TOK_3"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "compound-skill",
        "Verify multi-round cost parity always compares against immutable baseline.",
        "# Compound Skill\n\n## Workflow\n\nBaseline contains TOK_1 only with operational instructions comfortably exceeding minimum body length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let r1_cand = write_skill(
        &tmp.path.join("r1"),
        "compound-skill",
        "Verify multi-round cost parity always compares against immutable baseline.",
        "# Compound Skill\n\n## Workflow\n\nRound one contains TOK_1 and TOK_2 with operational instructions comfortably exceeding minimum body length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let r2_cand = write_skill(
        &tmp.path.join("r2"),
        "compound-skill",
        "Verify multi-round cost parity always compares against immutable baseline.",
        "# Compound Skill\n\n## Workflow\n\nRound two contains TOK_1 TOK_2 and TOK_3 with operational instructions comfortably exceeding minimum body length.",
        "1.0.0",
        "MIT",
        &[],
    );
    let base_trace = json!({"metrics": {"totalTokens": 1000, "costUsd": 0.10}});
    let r1_trace = json!({"metrics": {"totalTokens": 1100, "costUsd": 0.11}});
    let r2_trace = json!({"metrics": {"totalTokens": 1210, "costUsd": 0.121}});
    let proposer = runner::make_candidate_list_proposer_with_traces(
        vec![r1_cand, r2_cand],
        vec![Some(r1_trace), Some(r2_trace)],
    );
    let config = runner::HillClimbConfig {
        max_rounds: 3,
        enforce_cost_parity: true,
        max_cost_ratio: Some(1.10),
        ..Default::default()
    };
    let result = runner::run_hill_climb(
        &baseline,
        &bench,
        &config,
        Some(proposer),
        None,
        Some(&base_trace),
    )
    .expect("run");
    assert_eq!(result["rounds"][0]["decision"], json!("keep"));
    assert_eq!(
        result["rounds"][0]["costParity"]["baselineTotalTokens"],
        json!(1000.0)
    );
    assert_eq!(result["rounds"][1]["decision"], json!("discard"));
    assert_eq!(
        result["rounds"][1]["reason"],
        json!(constants::REASON_COST_PARITY_EXCEEDED)
    );
    assert_eq!(
        result["rounds"][1]["costParity"]["baselineTotalTokens"],
        json!(1000.0)
    );

    let legacy_trace = json!({"metrics": {"totalTokens": "not-a-number"}});
    let legacy_run = runner::run_hill_climb::<fn(usize, &Value) -> Option<runner::CandidateProposal>>(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        None,
        None,
        Some(&legacy_trace),
    );
    assert!(legacy_run.is_ok());

    let no_cand_trace_res = runner::run_hill_climb(
        &baseline,
        &bench,
        &config,
        Some(runner::make_candidate_list_proposer(vec![
            tmp.path.join("r1/compound-skill/1.0.0/SKILL.md"),
        ])),
        None,
        Some(&base_trace),
    )
    .expect("run no cand trace");
    assert_eq!(no_cand_trace_res["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        no_cand_trace_res["rounds"][0]["reason"],
        json!(constants::REASON_COST_PARITY_DATA_MISSING)
    );
}

#[test]
fn noise_floor_r2_invalid_inputs_candidate_trials_and_worse_mean() {
    assert!(
        gates::evaluate_noise_floor(0.2, &[0.7, 0.8], &[0.9, 1.0], Some(f64::NAN), Some(1.0))
            .is_some_and(|v| !v.passed && v.reason == constants::REASON_NOISE_FLOOR_INVALID_INPUT)
    );
    assert!(
        gates::evaluate_noise_floor(
            0.2,
            &[0.7, 0.7],
            &[0.9, 0.9],
            Some(0.05),
            Some(f64::INFINITY),
        )
        .is_some_and(|v| !v.passed && v.reason == constants::REASON_NOISE_FLOOR_INVALID_INPUT)
    );
    assert!(
        gates::evaluate_noise_floor(0.2, &[0.7, 0.8], &[f64::NAN, 1.0], Some(0.05), Some(1.0))
            .is_some_and(|v| !v.passed && v.reason == constants::REASON_NOISE_FLOOR_INVALID_INPUT)
    );
    assert!(
        gates::evaluate_noise_floor(0.2, &[0.7, 0.8], &[0.9, 1.0], Some(-0.1), Some(1.0))
            .is_some_and(|v| !v.passed && v.reason == constants::REASON_NOISE_FLOOR_INVALID_INPUT)
    );

    let one_trial_cand =
        gates::evaluate_noise_floor(0.30, &[0.70, 0.80], &[0.99], Some(0.05), Some(1.0))
            .expect("verdict");
    assert!(!one_trial_cand.passed);
    assert_eq!(
        one_trial_cand.reason,
        constants::REASON_NOISE_FLOOR_INSUFFICIENT_TRIALS
    );

    let worse_mean =
        gates::evaluate_noise_floor(0.50, &[0.78, 0.82], &[0.08, 0.12], Some(0.05), Some(1.0))
            .expect("verdict");
    assert!(!worse_mean.passed);
    assert_eq!(worse_mean.reason, constants::REASON_BELOW_NOISE_FLOOR);
    assert!(worse_mean.trial_mean_delta.expect("mean delta") < 0.0);
}

#[test]
fn r3_cost_parity_totals_with_cases_and_auto_mode_malformed_candidate() {
    let base_totals_cases = json!({
        "metrics": { "totalTokens": 300, "costUsd": 0.30 },
        "cases": {
            "m1": { "tokens": 100, "cost_usd": 0.10 },
            "m2": { "tokens": 200, "cost_usd": 0.20 }
        }
    });
    let cand_totals_subset = json!({
        "metrics": { "totalTokens": 100, "costUsd": 0.10 },
        "cases": {
            "m1": { "tokens": 100, "cost_usd": 0.10 }
        }
    });
    let cand_totals_null_case = json!({
        "metrics": { "totalTokens": 100, "costUsd": 0.10 },
        "cases": {
            "m1": { "tokens": 100, "cost_usd": 0.10 },
            "m2": null
        }
    });
    let base_cases_only = json!({
        "cases": {
            "m1": { "tokens": 100, "cost_usd": 0.10 },
            "m2": { "tokens": 200, "cost_usd": 0.20 }
        }
    });
    let cand_totals_no_cases = json!({
        "metrics": { "totalTokens": 100, "costUsd": 0.10 }
    });

    let b_tc = gates::extract_cost_metrics_with_cases(Some(&base_totals_cases)).expect("b_tc");
    let c_ts = gates::extract_cost_metrics_with_cases(Some(&cand_totals_subset)).expect("c_ts");
    let c_tn = gates::extract_cost_metrics_with_cases(Some(&cand_totals_null_case)).expect("c_tn");
    let b_co = gates::extract_cost_metrics_with_cases(Some(&base_cases_only)).expect("b_co");
    let c_nc = gates::extract_cost_metrics_with_cases(Some(&cand_totals_no_cases)).expect("c_nc");

    let v1 = gates::evaluate_cost_parity_with_cases(&b_tc, &c_ts, Some(1.10), true).expect("v1");
    assert!(!v1.passed);
    assert_eq!(v1.reason, constants::REASON_COST_PARITY_DATA_MISSING);

    let v2 = gates::evaluate_cost_parity_with_cases(&b_tc, &c_tn, Some(1.10), true).expect("v2");
    assert!(!v2.passed);
    assert_eq!(v2.reason, constants::REASON_COST_PARITY_DATA_MISSING);

    let v3 = gates::evaluate_cost_parity_with_cases(&b_co, &c_ts, Some(1.10), true).expect("v3");
    assert!(!v3.passed);
    assert_eq!(v3.reason, constants::REASON_COST_PARITY_DATA_MISSING);

    let v4 = gates::evaluate_cost_parity_with_cases(&b_tc, &c_nc, Some(1.10), true).expect("v4");
    assert!(!v4.passed);
    assert_eq!(v4.reason, constants::REASON_COST_PARITY_DATA_MISSING);

    let tmp = ScopedTmp::new("af-sel-r3-auto");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "c1", "kind": "content_assertion", "required_substrings": ["TOK_A"]},
                {"id": "c2", "kind": "content_assertion", "required_substrings": ["TOK_B"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "r3-auto-skill",
        "Verify auto mode rejects negative candidate metrics without swallowing errors.",
        "# R3 Auto Skill\n\n## Workflow\n\nBaseline contains TOK_A only with detailed operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let cand = write_skill(
        &tmp.path.join("cand"),
        "r3-auto-skill",
        "Verify auto mode rejects negative candidate metrics without swallowing errors.",
        "# R3 Auto Skill\n\n## Workflow\n\nCandidate contains TOK_A and TOK_B with detailed operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let base_trace = json!({"metrics": {"totalTokens": 1000, "costUsd": 0.10}});
    let neg_cand_trace = json!({"metrics": {"totalTokens": -5, "costUsd": 0.10}});
    let neg_res = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(runner::make_candidate_list_proposer_with_traces(
            vec![cand.clone()],
            vec![Some(neg_cand_trace)],
        )),
        None,
        Some(&base_trace),
    )
    .expect("run auto neg");
    assert_eq!(neg_res["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        neg_res["rounds"][0]["reason"],
        json!(constants::REASON_COST_PARITY_INVALID_INPUT)
    );
    assert_eq!(neg_res["rounds"][0]["costParity"]["passed"], json!(false));

    let legacy_str_trace = json!({"metrics": {"totalTokens": "1000"}});
    let legacy_ok = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(runner::make_candidate_list_proposer_with_traces(
            vec![cand],
            vec![Some(legacy_str_trace.clone())],
        )),
        None,
        Some(&legacy_str_trace),
    )
    .expect("run legacy string");
    assert_eq!(legacy_ok["verdict"], json!(constants::VERDICT_PASS));
}

#[test]
fn r3_noise_floor_worse_mean_without_multiplier() {
    let v1 = gates::evaluate_noise_floor(0.20, &[0.8, 0.8], &[0.1], Some(0.05), None).expect("v1");
    assert!(!v1.passed);
    assert_eq!(v1.reason, constants::REASON_BELOW_NOISE_FLOOR);
    assert!(v1.trial_mean_delta.expect("mean delta") < 0.0);

    let v2 = gates::evaluate_noise_floor(0.20, &[0.8], &[0.1, 0.1], Some(0.05), None).expect("v2");
    assert!(!v2.passed);
    assert_eq!(v2.reason, constants::REASON_BELOW_NOISE_FLOOR);
    assert!(v2.trial_mean_delta.expect("mean delta") < 0.0);
}

#[cfg(unix)]
#[test]
fn r3_holdout_trailing_slash_symlink_and_case_alias() {
    use std::os::unix::fs::symlink;

    let root = repo_root();
    let app_qa_skill = root.join("skills/desk/app-qa/1.0.0/SKILL.md");
    let ext_tmp = ScopedTmp::new("af-sel-r3-sym");

    let real_dir = ext_tmp.path.join("real-10");
    let real_manifest = write_sealed_holdout_dir(&real_dir, 10, "PASS");
    let sym_dir = ext_tmp.path.join("sym-dir");
    symlink(&real_dir, &sym_dir).expect("symlink dir");
    let sym_with_slash = format!("{}/", sym_dir.display());
    let sym_proc = run_cli(
        &[
            s("verify-sealed"),
            s("--skill"),
            app_qa_skill.display().to_string(),
            s("--external-holdout-dir"),
            sym_with_slash,
            s("--holdout-manifest"),
            real_manifest.display().to_string(),
            s("--repo-root"),
            root.display().to_string(),
        ],
        &[],
    );
    assert_eq!(
        sym_proc.status.code(),
        Some(constants::EXIT_BENCHMARK_TAMPERED)
    );
    let sym_doc: Value = serde_json::from_slice(&sym_proc.stdout).expect("json");
    assert_eq!(
        sym_doc["holdoutVerdict"]["reason"],
        json!("symlink_forbidden_in_holdout_dir")
    );

    let case_dir = ext_tmp.path.join("case-dup-10");
    write_sealed_holdout_dir(&case_dir, 10, "PASS");
    let upper_exists = case_dir.join("CASE-01.json").is_file();
    if upper_exists {
        let first_hash = sealed::sha256_file(&case_dir.join("case-01.json")).expect("sha");
        let orig_manifest = fs::read_to_string(case_dir.join("manifest.sha256")).expect("read");
        fs::write(
            case_dir.join("manifest.sha256"),
            format!("{orig_manifest}{first_hash}  CASE-01.json\n"),
        )
        .expect("write case alias manifest");
        let dup_proc = run_cli(
            &[
                s("verify-sealed"),
                s("--skill"),
                app_qa_skill.display().to_string(),
                s("--external-holdout-dir"),
                case_dir.display().to_string(),
                s("--repo-root"),
                root.display().to_string(),
            ],
            &[],
        );
        assert_eq!(
            dup_proc.status.code(),
            Some(constants::EXIT_BENCHMARK_TAMPERED)
        );
        let dup_doc: Value = serde_json::from_slice(&dup_proc.stdout).expect("json");
        assert_eq!(
            dup_doc["holdoutVerdict"]["reason"],
            json!("duplicate_manifest_entry")
        );
    }
}

#[test]
fn cd_g5_regrade_consistency_gate_and_runner_block() {
    let first = vec![
        gates::GradeOutcome {
            case_id: s("c1::k1"),
            passed: true,
        },
        gates::GradeOutcome {
            case_id: s("c2::k1"),
            passed: false,
        },
    ];
    let ok = gates::evaluate_regrade_consistency(&first, &first);
    assert!(ok.passed);
    assert_eq!(ok.reason, constants::REASON_GRADER_CONSISTENT);
    assert_eq!(ok.total_cases, 2);
    assert_eq!(ok.agreed_cases, 2);
    assert_eq!(ok.disagreed_cases, 0);
    assert!((ok.consistency_rate - 1.0).abs() < 1e-9);
    assert!(ok.disagreed_case_ids.is_empty());

    let second = vec![
        gates::GradeOutcome {
            case_id: s("c1::k1"),
            passed: true,
        },
        gates::GradeOutcome {
            case_id: s("c2::k1"),
            passed: true,
        },
        gates::GradeOutcome {
            case_id: s("c3::k1"),
            passed: true,
        },
    ];
    let bad = gates::evaluate_regrade_consistency(&first, &second);
    assert!(!bad.passed);
    assert_eq!(bad.reason, constants::REASON_GRADER_INCONSISTENT);
    assert_eq!(bad.total_cases, 3);
    assert_eq!(bad.agreed_cases, 1);
    assert_eq!(bad.disagreed_cases, 2);
    assert_eq!(bad.disagreed_case_ids, vec![s("c2::k1"), s("c3::k1")]);
    assert!((bad.consistency_rate - (1.0 / 3.0)).abs() < 1e-6);

    let dup_conflict = vec![
        gates::GradeOutcome {
            case_id: s("c1::k1"),
            passed: true,
        },
        gates::GradeOutcome {
            case_id: s("c1::k1"),
            passed: false,
        },
    ];
    let dup_verdict = gates::evaluate_regrade_consistency(&dup_conflict, &first[..1]);
    assert!(!dup_verdict.passed);
    assert_eq!(dup_verdict.disagreed_case_ids, vec![s("c1::k1")]);

    let empty = gates::evaluate_regrade_consistency(&[], &[]);
    assert!(!empty.passed);
    assert_eq!(empty.reason, constants::REASON_GRADER_EMPTY);
    assert_eq!(empty.total_cases, 0);

    let items = ["a", "b"];
    let checked = gates::run_regrade_check(&items, |pass, item| gates::GradeOutcome {
        case_id: (*item).to_string(),
        passed: !(*item == "b" && pass == 1),
    });
    assert!(!checked.passed);
    assert_eq!(checked.reason, constants::REASON_GRADER_INCONSISTENT);
    assert_eq!(checked.disagreed_case_ids, vec![s("b")]);
    assert!((checked.consistency_rate - 0.5).abs() < 1e-9);

    let tmp = ScopedTmp::new("af-sel-cd-g5-regrade");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "c1", "kind": "content_assertion", "required_substrings": ["TOK_A"]},
                {"id": "c2", "kind": "content_assertion", "required_substrings": ["TOK_B"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "regrade-skill",
        "Verify double re-grade consistency blocks flaky grader promotions deterministically.",
        "# Regrade Skill\n\n## Workflow\n\nBaseline contains TOK_A only with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let passing = write_skill(
        &tmp.path.join("pass"),
        "regrade-skill",
        "Verify double re-grade consistency blocks flaky grader promotions deterministically.",
        "# Regrade Skill\n\n## Workflow\n\nCandidate contains TOK_A and TOK_B with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );

    let flaky_res = runner::run_hill_climb_with_regrader(
        &baseline,
        &bench,
        &runner::HillClimbConfig {
            max_rounds: 1,
            ..Default::default()
        },
        Some(runner::make_candidate_list_proposer(vec![passing.clone()])),
        Some(|pass: usize, report: &Value| {
            let mut out = gates::extract_grade_outcomes_from_report(report);
            if pass == 1
                && let Some(first_item) = out.first_mut()
            {
                first_item.passed = !first_item.passed;
            }
            out
        }),
        None,
        None,
    )
    .expect("flaky run");
    assert_eq!(
        flaky_res["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(flaky_res["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        flaky_res["rounds"][0]["reason"],
        json!(constants::REASON_GRADER_INCONSISTENT)
    );
    assert_eq!(flaky_res["rounds"][0]["shouldMutateSkill"], json!(false));
    assert_eq!(
        flaky_res["rounds"][0]["regradeConsistency"]["passed"],
        json!(false)
    );
    assert_eq!(
        flaky_res["rounds"][0]["regradeConsistency"]["disagreedCases"],
        json!(1)
    );

    let baseline_flaky = runner::run_hill_climb_with_regrader(
        &passing,
        &bench,
        &runner::HillClimbConfig::default(),
        None::<fn(usize, &Value) -> Option<runner::CandidateProposal>>,
        Some(|pass: usize, report: &Value| {
            let mut out = gates::extract_grade_outcomes_from_report(report);
            if pass == 1
                && let Some(last_item) = out.last_mut()
            {
                last_item.passed = !last_item.passed;
            }
            out
        }),
        None,
        None,
    )
    .expect("baseline flaky");
    assert_eq!(
        baseline_flaky["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(
        baseline_flaky["nextAction"],
        json!(constants::REASON_GRADER_INCONSISTENT)
    );
    assert_eq!(baseline_flaky["regradeConsistency"]["passed"], json!(false));

    let consistent_res = runner::run_hill_climb_with_regrader(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(runner::make_candidate_list_proposer(vec![passing.clone()])),
        Some(|_pass: usize, report: &Value| gates::extract_grade_outcomes_from_report(report)),
        None,
        None,
    )
    .expect("consistent run");
    assert_eq!(consistent_res["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(
        consistent_res["rounds"][0]["regradeConsistency"]["passed"],
        json!(true)
    );
    assert_eq!(
        consistent_res["rounds"][0]["regradeConsistency"]["consistencyRate"],
        json!(1.0)
    );
    assert_eq!(consistent_res["rounds"][0]["accepted"], json!(true));
    assert!(consistent_res["rounds"][0].get("failureBucket").is_none());

    let no_regrade_res = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig::default(),
        Some(runner::make_candidate_list_proposer(vec![passing.clone()])),
        None,
        None,
    )
    .expect("no regrade run");
    assert_eq!(no_regrade_res["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(
        no_regrade_res["rounds"][0]["regradeConsistency"]["enforced"],
        json!(false)
    );
    assert_eq!(
        no_regrade_res["rounds"][0]["regradeConsistency"]["passed"],
        json!(false)
    );
    assert_eq!(
        no_regrade_res["rounds"][0]["regradeConsistency"]["reason"],
        json!(constants::REASON_REGRADE_NOT_PROVIDED)
    );
    assert_eq!(
        no_regrade_res["rounds"][0]["regradeConsistency"]["consistencyRate"],
        json!(0.0)
    );

    let regrade_ok_dir = tmp.path.join("regrade-ok");
    fs::create_dir_all(&regrade_ok_dir).expect("mkdir regrade ok");
    let passing_eval = evaluator::evaluate_skill_bundle(
        &passing,
        Some(
            &serde_json::from_str::<Value>(&fs::read_to_string(&bench).expect("read")).expect("j"),
        ),
        None,
    )
    .expect("eval passing");
    let ok_grades: Vec<Value> = gates::extract_grade_outcomes_from_report(&passing_eval.report)
        .into_iter()
        .map(|g| json!({ "caseId": g.case_id, "passed": g.passed }))
        .collect();
    fs::write(
        regrade_ok_dir.join("round-1.json"),
        json!({ "grades": ok_grades }).to_string(),
    )
    .expect("write round-1 ok");
    let cli_ok = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            passing.display().to_string(),
            s("--regrade-traces-dir"),
            regrade_ok_dir.display().to_string(),
        ],
        &[],
    );
    assert_eq!(cli_ok.status.code(), Some(constants::EXIT_OK));
    let cli_ok_doc: Value = serde_json::from_slice(&cli_ok.stdout).expect("json");
    assert_eq!(cli_ok_doc["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(
        cli_ok_doc["rounds"][0]["regradeConsistency"]["enforced"],
        json!(true)
    );
    assert_eq!(
        cli_ok_doc["rounds"][0]["regradeConsistency"]["passed"],
        json!(true)
    );

    let regrade_bad_dir = tmp.path.join("regrade-bad");
    fs::create_dir_all(&regrade_bad_dir).expect("mkdir regrade bad");
    let mut bad_grades = ok_grades.clone();
    bad_grades[0]["passed"] = json!(false);
    fs::write(
        regrade_bad_dir.join("round-1.json"),
        json!({ "grades": bad_grades }).to_string(),
    )
    .expect("write round-1 bad");
    let cli_bad = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            passing.display().to_string(),
            s("--regrade-traces-dir"),
            regrade_bad_dir.display().to_string(),
            s("--max-rounds"),
            s("1"),
        ],
        &[],
    );
    assert_eq!(
        cli_bad.status.code(),
        Some(constants::EXIT_ESCALATE_STEP_BACK)
    );
    let cli_bad_doc: Value = serde_json::from_slice(&cli_bad.stdout).expect("json");
    assert_eq!(cli_bad_doc["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        cli_bad_doc["rounds"][0]["reason"],
        json!(constants::REASON_GRADER_INCONSISTENT)
    );

    let regrade_dup_dir = tmp.path.join("regrade-dup");
    fs::create_dir_all(&regrade_dup_dir).expect("mkdir regrade dup");
    let mut dup_grades = ok_grades;
    let first_id = dup_grades[0]["caseId"].clone();
    dup_grades.push(json!({ "caseId": first_id, "passed": false }));
    fs::write(
        regrade_dup_dir.join("round-1.json"),
        json!({ "grades": dup_grades }).to_string(),
    )
    .expect("write round-1 dup");
    let cli_dup = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            passing.display().to_string(),
            s("--regrade-traces-dir"),
            regrade_dup_dir.display().to_string(),
            s("--max-rounds"),
            s("1"),
        ],
        &[],
    );
    assert_eq!(
        cli_dup.status.code(),
        Some(constants::EXIT_ESCALATE_STEP_BACK)
    );
    let cli_dup_doc: Value = serde_json::from_slice(&cli_dup.stdout).expect("json");
    assert_eq!(
        cli_dup_doc["rounds"][0]["reason"],
        json!(constants::REASON_GRADER_INCONSISTENT)
    );

    let regrade_empty_dir = tmp.path.join("regrade-empty");
    fs::create_dir_all(&regrade_empty_dir).expect("mkdir regrade empty");
    let cli_empty = run_cli(
        &[
            s("hill-climb"),
            s("--skill"),
            baseline.display().to_string(),
            s("--benchmark"),
            bench.display().to_string(),
            s("--candidates"),
            passing.display().to_string(),
            s("--regrade-traces-dir"),
            regrade_empty_dir.display().to_string(),
            s("--max-rounds"),
            s("1"),
        ],
        &[],
    );
    assert_eq!(
        cli_empty.status.code(),
        Some(constants::EXIT_ESCALATE_STEP_BACK)
    );
    let cli_empty_doc: Value = serde_json::from_slice(&cli_empty.stdout).expect("json");
    assert_eq!(
        cli_empty_doc["rounds"][0]["reason"],
        json!(constants::REASON_GRADER_INCONSISTENT)
    );
}

#[test]
fn cd_g5_infra_noise_separation_timeout_and_truncated() {
    let traces = json!({
        "cases": {
            "c1": {"status": "timeout"},
            "c2": {"finishReason": "max_tokens"},
            "c3": {"status": "failed"},
            "c4": {"timedOut": true},
            "c5": {"truncated": true},
            "c6": {"outcome": "passed"},
            "c8": {"status": "failed", "finishReason": "max_tokens"},
            "c9": {"finish_reason": "length"}
        },
        "outcomes": [
            {"caseId": "c7", "stop_reason": "output_truncated"}
        ]
    });
    let summary = gates::classify_trace_outcomes(Some(&traces));
    assert_eq!(summary.total_outcomes, 9);
    assert_eq!(summary.infra_noise_count, 7);
    assert_eq!(summary.model_quality_count, 2);
    assert_eq!(summary.timeout_count, 2);
    assert_eq!(summary.truncated_count, 5);
    assert_eq!(
        summary.infra_noise_case_ids,
        vec![
            s("c1"),
            s("c2"),
            s("c4"),
            s("c5"),
            s("c7"),
            s("c8"),
            s("c9")
        ]
    );
    assert!(gates::is_infra_noise_status("TIMEOUT"));
    assert!(gates::is_infra_noise_status("truncated"));
    assert!(gates::is_infra_noise_status("length"));
    assert!(!gates::is_infra_noise_status("assertion_failed"));

    let flat_trace = json!({
        "f1": {"status": "timeout"},
        "f2": {"finish_reason": "length"},
        "f3": {"status": "passed"}
    });
    let flat_summary = gates::classify_trace_outcomes(Some(&flat_trace));
    assert_eq!(flat_summary.total_outcomes, 3);
    assert_eq!(flat_summary.infra_noise_count, 2);
    assert_eq!(flat_summary.timeout_count, 1);
    assert_eq!(flat_summary.truncated_count, 1);
    assert_eq!(flat_summary.infra_noise_case_ids, vec![s("f1"), s("f2")]);

    let tmp = ScopedTmp::new("af-sel-cd-g5-infra");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "c1", "kind": "content_assertion", "required_substrings": ["TOK_A"]},
                {"id": "c2", "kind": "content_assertion", "required_substrings": ["TOK_B"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "infra-noise-skill",
        "Verify timeout and truncated outcomes are isolated inside infra_noise bucket.",
        "# Infra Noise Skill\n\n## Workflow\n\nBaseline contains TOK_A only with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let passing_cand = write_skill(
        &tmp.path.join("pass"),
        "infra-noise-skill",
        "Verify timeout and truncated outcomes are isolated inside infra_noise bucket.",
        "# Infra Noise Skill\n\n## Workflow\n\nCandidate contains TOK_A and TOK_B with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let noisy_trace = json!({
        "cases": {
            "c1": {"status": "timeout"},
            "c2": {"status": "failed", "finish_reason": "length"}
        }
    });
    let res = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig {
            max_rounds: 2,
            ..Default::default()
        },
        Some(runner::make_candidate_list_proposer_with_traces(
            vec![passing_cand.clone(), passing_cand.clone()],
            vec![Some(noisy_trace.clone()), Some(noisy_trace.clone())],
        )),
        None,
        None,
    )
    .expect("infra noise run");
    assert_eq!(res["verdict"], json!(constants::VERDICT_ESCALATE_STEP_BACK));
    assert_eq!(res["rounds"][0]["decision"], json!("discard"));
    assert_eq!(res["rounds"][0]["accepted"], json!(false));
    assert_eq!(
        res["rounds"][0]["failureBucket"],
        json!(constants::BUCKET_INFRA_NOISE)
    );
    assert_eq!(
        res["rounds"][0]["reason"],
        json!(constants::BUCKET_INFRA_NOISE)
    );
    assert_eq!(res["rounds"][0]["shouldMutateSkill"], json!(false));
    assert_eq!(res["rounds"][0]["infraNoise"]["timeoutCount"], json!(1));
    assert_eq!(res["rounds"][0]["infraNoise"]["truncatedCount"], json!(1));
    assert_eq!(res["stallDiagnosis"]["stalled"], json!(true));
    assert_eq!(
        res["stallDiagnosis"]["rootCauses"],
        json!([constants::STALL_ROOT_CAUSE_INFRA_NOISE])
    );

    let baseline_noisy_pass =
        runner::run_hill_climb::<fn(usize, &Value) -> Option<runner::CandidateProposal>>(
            &passing_cand,
            &bench,
            &runner::HillClimbConfig::default(),
            None,
            None,
            Some(&noisy_trace),
        )
        .expect("baseline noisy pass");
    assert_eq!(
        baseline_noisy_pass["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(
        baseline_noisy_pass["nextAction"],
        json!(constants::BUCKET_INFRA_NOISE)
    );

    let clean_trace = json!({
        "cases": {
            "c1": {"status": "passed"},
            "c2": {"status": "passed"}
        }
    });
    let baseline_noisy_cand_blocked = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig {
            max_rounds: 1,
            ..Default::default()
        },
        Some(runner::make_candidate_list_proposer_with_traces(
            vec![passing_cand],
            vec![Some(clean_trace)],
        )),
        None,
        Some(&noisy_trace),
    )
    .expect("baseline noisy cand blocked");
    assert_eq!(
        baseline_noisy_cand_blocked["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(
        baseline_noisy_cand_blocked["rounds"][0]["decision"],
        json!("discard")
    );
    assert_eq!(
        baseline_noisy_cand_blocked["rounds"][0]["reason"],
        json!(constants::BUCKET_INFRA_NOISE)
    );
}

#[test]
fn cd_g5_saturation_warning_at_95_percent() {
    let below = gates::evaluate_saturation(0.9499999995, None);
    assert!(below.valid);
    assert!(!below.saturated);
    assert_eq!(below.warning, None);
    assert_eq!(below.recommendation, None);

    let invalid_low = gates::evaluate_saturation(-0.1, None);
    assert!(!invalid_low.valid);
    assert!(!invalid_low.saturated);
    assert_eq!(invalid_low.warning, None);

    let invalid_high = gates::evaluate_saturation(1.2, None);
    assert!(!invalid_high.valid);
    assert!(!invalid_high.saturated);
    assert_eq!(invalid_high.warning, None);

    let at_threshold = gates::evaluate_saturation(0.95, None);
    assert!(at_threshold.valid);
    assert!(at_threshold.saturated);
    assert_eq!(
        at_threshold.warning,
        Some(constants::WARNING_SATURATED_SHIFT_TO_COST_LATENCY)
    );
    assert_eq!(
        at_threshold.recommendation,
        Some(constants::RECOMMENDATION_SHIFT_TO_COST_LATENCY)
    );

    let tmp = ScopedTmp::new("af-sel-cd-g5-sat");
    let mut ten_cases = Vec::new();
    for idx in 1..=9 {
        ten_cases.push(json!({
            "id": format!("c{idx}"),
            "kind": "content_assertion",
            "required_substrings": ["SHARED_OK"]
        }));
    }
    ten_cases.push(json!({
        "id": "c10",
        "kind": "content_assertion",
        "required_substrings": ["FINAL_TOKEN"]
    }));
    let bench_10 = write_benchmark(
        &tmp.path.join("bench10.json"),
        &json!({ "cases": ten_cases }),
        true,
    );
    let cand_90 = write_skill(
        &tmp.path.join("c90"),
        "sat-skill",
        "Verify pass rate at or above 95 percent uses benchmark cases only.",
        "# Sat Skill\n\n## Workflow\n\nSkill body includes SHARED_OK with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let res_90 = runner::run_hill_climb(
        &cand_90,
        &bench_10,
        &runner::HillClimbConfig {
            max_rounds: 1,
            ..Default::default()
        },
        Some(runner::make_candidate_list_proposer(vec![cand_90.clone()])),
        None,
        None,
    )
    .expect("90 percent run");
    assert_eq!(res_90["rounds"][0]["saturation"]["saturated"], json!(false));
    assert_eq!(res_90["rounds"][0]["saturation"]["passRate"], json!(0.9));
    assert!(res_90.get("warnings").is_none());

    let mut twenty_cases = Vec::new();
    for idx in 1..=19 {
        twenty_cases.push(json!({
            "id": format!("c{idx}"),
            "kind": "content_assertion",
            "required_substrings": ["SHARED_OK"]
        }));
    }
    twenty_cases.push(json!({
        "id": "c20",
        "kind": "content_assertion",
        "required_substrings": ["FINAL_TOKEN"]
    }));
    let bench_20 = write_benchmark(
        &tmp.path.join("bench20.json"),
        &json!({ "cases": twenty_cases }),
        true,
    );
    let res_95 = runner::run_hill_climb(
        &cand_90,
        &bench_20,
        &runner::HillClimbConfig {
            max_rounds: 2,
            ..Default::default()
        },
        Some(runner::make_candidate_list_proposer(vec![
            cand_90.clone(),
            cand_90.clone(),
        ])),
        None,
        None,
    )
    .expect("95 percent run");
    assert_eq!(res_95["rounds"][0]["saturation"]["saturated"], json!(true));
    assert_eq!(res_95["rounds"][0]["saturation"]["passRate"], json!(0.95));
    assert_eq!(
        res_95["rounds"][0]["saturation"]["warning"],
        json!(constants::WARNING_SATURATED_SHIFT_TO_COST_LATENCY)
    );
    assert_eq!(res_95["rounds"][0]["shouldMutateSkill"], json!(false));
    assert_eq!(
        res_95["warnings"],
        json!([constants::WARNING_SATURATED_SHIFT_TO_COST_LATENCY])
    );
    assert_eq!(
        res_95["stallDiagnosis"]["rootCauses"],
        json!([constants::STALL_ROOT_CAUSE_SATURATION])
    );

    let cand_90_budget = cand_90.clone();
    let budget_exit = runner::run_hill_climb(
        &cand_90,
        &bench_20,
        &runner::HillClimbConfig {
            max_rounds: 1,
            layer: 1,
            budget_usd: 1.0,
            executor_model: s("model-alpha-1"),
            judge_model: s("model-beta-2"),
            ..Default::default()
        },
        Some(move |round_number: usize, _inc: &Value| {
            Some(runner::CandidateProposal {
                round_number,
                skill_path: cand_90_budget.clone(),
                description: s("over_budget"),
                estimated_cost_usd: 2.0,
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("budget exit");
    assert_eq!(
        budget_exit["verdict"],
        json!(constants::VERDICT_BUDGET_EXCEEDED)
    );
    assert_eq!(budget_exit["saturation"]["saturated"], json!(true));
    assert_eq!(
        budget_exit["warnings"],
        json!([constants::WARNING_SATURATED_SHIFT_TO_COST_LATENCY])
    );
}

#[test]
fn cd_g5_overfit_auto_rollback_verdict_reverted_overfit() {
    let flat = gates::evaluate_overfit(0.5, 0.9, 0.6, 0.6);
    assert!(flat.overfit);
    assert!(flat.should_revert);
    assert_eq!(flat.verdict, constants::VERDICT_REVERTED_OVERFIT);
    assert_eq!(flat.reason, constants::REASON_OVERFIT_REVERTED);

    let drop = gates::evaluate_overfit(0.5, 1.0, 0.8, 0.4);
    assert!(drop.overfit);
    assert!(drop.should_revert);
    assert_eq!(drop.verdict, constants::VERDICT_REVERTED_OVERFIT);

    let perfect_kept = gates::evaluate_overfit(0.5, 1.0, 1.0, 1.0);
    assert!(!perfect_kept.overfit);
    assert!(!perfect_kept.should_revert);
    assert_eq!(perfect_kept.verdict, constants::VERDICT_PASS);

    let perfect_dropped = gates::evaluate_overfit(0.5, 1.0, 1.0, 0.9);
    assert!(perfect_dropped.overfit);
    assert!(perfect_dropped.should_revert);
    assert_eq!(perfect_dropped.verdict, constants::VERDICT_REVERTED_OVERFIT);

    let generalize = gates::evaluate_overfit(0.5, 1.0, 0.6, 0.9);
    assert!(!generalize.overfit);
    assert!(!generalize.should_revert);
    assert_eq!(generalize.verdict, constants::VERDICT_PASS);

    let invalid = gates::evaluate_overfit(f64::NAN, 1.0, 0.5, 0.5);
    assert!(invalid.should_revert);
    assert_eq!(invalid.reason, constants::REASON_OVERFIT_INVALID_INPUT);

    let out_of_range = gates::evaluate_overfit(0.5, 1.2, 0.5, 0.6);
    assert!(out_of_range.should_revert);
    assert_eq!(out_of_range.reason, constants::REASON_OVERFIT_INVALID_INPUT);

    let tmp = ScopedTmp::new("af-sel-cd-g5-overfit-train");
    let ext_tmp = ScopedTmp::new("af-sel-cd-g5-overfit-holdout");
    let holdout_dir = ext_tmp.path.join("holdout-10");
    fs::create_dir_all(&holdout_dir).expect("mkdir holdout");
    let mut manifest_lines = Vec::new();
    for idx in 1..=10 {
        let fname = format!("case-{idx:02}.json");
        let token = if idx <= 5 { "HOLDOUT_A" } else { "HOLDOUT_B" };
        let payload = json!({
            "cases": [{
                "id": format!("h{idx:02}"),
                "kind": "content_assertion",
                "required_substrings": [token]
            }]
        });
        let fpath = holdout_dir.join(&fname);
        fs::write(
            &fpath,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&payload).expect("json")
            ),
        )
        .expect("write holdout case");
        let digest = sealed::sha256_file(&fpath).expect("sha256");
        manifest_lines.push(format!("{digest}  {fname}"));
    }
    let manifest_path = holdout_dir.join("manifest.sha256");
    fs::write(&manifest_path, format!("{}\n", manifest_lines.join("\n"))).expect("manifest");

    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "t1", "kind": "content_assertion", "required_substrings": ["TRAIN_A"]},
                {"id": "t2", "kind": "content_assertion", "required_substrings": ["TRAIN_B"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "overfit-skill",
        "Verify overfitted candidates auto-revert when holdout does not improve.",
        "# Overfit Skill\n\n## Workflow\n\nBaseline contains TRAIN_A and HOLDOUT_A with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let original_bytes = fs::read(&baseline).expect("read original bytes");
    let overfit_body = "# Overfit Skill\n\n## Workflow\n\nOverfit candidate contains TRAIN_A and TRAIN_B only with detailed deterministic operational guidance exceeding minimum body length bounds.";
    let overfit_cand = write_skill(
        &tmp.path.join("overfit"),
        "overfit-skill",
        "Verify overfitted candidates auto-revert when holdout does not improve.",
        overfit_body,
        "1.0.0",
        "MIT",
        &[],
    );
    let good_cand = write_skill(
        &tmp.path.join("good"),
        "overfit-skill",
        "Verify overfitted candidates auto-revert when holdout does not improve.",
        "# Overfit Skill\n\n## Workflow\n\nGeneralizing candidate contains TRAIN_A TRAIN_B HOLDOUT_A HOLDOUT_B with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );

    let cfg = runner::HillClimbConfig {
        max_rounds: 1,
        external_holdout_dir: Some(holdout_dir.clone()),
        holdout_manifest: Some(manifest_path.clone()),
        require_sealed_holdout: true,
        repo_root: Some(repo_root()),
        ..Default::default()
    };

    let base_overwrite = baseline.clone();
    let overfit_bytes = fs::read(&overfit_cand).expect("read overfit bytes");
    let reverted = runner::run_hill_climb(
        &baseline,
        &bench,
        &cfg,
        Some(move |round_number: usize, _inc: &Value| {
            fs::write(&base_overwrite, &overfit_bytes).expect("overwrite original skill");
            Some(runner::CandidateProposal {
                round_number,
                skill_path: base_overwrite.clone(),
                description: s("in_place_overfit"),
                estimated_cost_usd: 0.0,
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("overfit run");
    assert_eq!(
        reverted["verdict"],
        json!(constants::VERDICT_REVERTED_OVERFIT)
    );
    assert_eq!(
        reverted["exitCode"],
        json!(constants::EXIT_REVERTED_OVERFIT)
    );
    assert_eq!(reverted["patchAllowed"], json!(false));
    assert_eq!(reverted["restoredOriginalSkill"], json!(true));
    assert_eq!(reverted["skillFileOverwrittenAndRestored"], json!(true));
    assert_eq!(fs::read(&baseline).expect("restored"), original_bytes);
    assert_eq!(reverted["rounds"][0]["decision"], json!("reverted"));
    assert_eq!(reverted["rounds"][0]["accepted"], json!(false));
    assert_eq!(
        reverted["rounds"][0]["revertReason"],
        json!(constants::VERDICT_REVERTED_OVERFIT)
    );
    assert_eq!(reverted["finalScore"], reverted["baselineScore"]);
    assert_eq!(reverted["revertedCandidateScore"], json!(1.0));
    assert_eq!(reverted["overfitVerdict"]["overfit"], json!(true));

    let promoted = runner::run_hill_climb(
        &baseline,
        &bench,
        &cfg,
        Some(runner::make_candidate_list_proposer(vec![
            good_cand.clone(),
        ])),
        None,
        None,
    )
    .expect("generalizing run");
    assert_eq!(promoted["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(promoted["overfitVerdict"]["overfit"], json!(false));

    let perfect_holdout_dir = ext_tmp.path.join("holdout-perfect");
    let perfect_manifest = write_sealed_holdout_dir(&perfect_holdout_dir, 10, "SHARED_HOLD");
    let perfect_base = write_skill(
        &tmp.path.join("pbase"),
        "overfit-skill",
        "Verify perfect holdout maintained across train improvement is allowed.",
        "# Overfit Skill\n\n## Workflow\n\nBaseline contains TRAIN_A and SHARED_HOLD with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let perfect_cand = write_skill(
        &tmp.path.join("pcand"),
        "overfit-skill",
        "Verify perfect holdout maintained across train improvement is allowed.",
        "# Overfit Skill\n\n## Workflow\n\nCandidate contains TRAIN_A TRAIN_B and SHARED_HOLD with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let perfect_cfg = runner::HillClimbConfig {
        max_rounds: 1,
        external_holdout_dir: Some(perfect_holdout_dir),
        holdout_manifest: Some(perfect_manifest),
        require_sealed_holdout: true,
        repo_root: Some(repo_root()),
        ..Default::default()
    };
    let perfect_res = runner::run_hill_climb(
        &perfect_base,
        &bench,
        &perfect_cfg,
        Some(runner::make_candidate_list_proposer(vec![perfect_cand])),
        None,
        None,
    )
    .expect("perfect holdout run");
    assert_eq!(perfect_res["verdict"], json!(constants::VERDICT_PASS));
    assert_eq!(perfect_res["overfitVerdict"]["overfit"], json!(false));

    let partial_bench = write_benchmark(
        &tmp.path.join("partial-bench.json"),
        &json!({
            "cases": [
                {"id": "t1", "kind": "content_assertion", "required_substrings": ["TRAIN_A"]},
                {"id": "t2", "kind": "content_assertion", "required_substrings": ["TRAIN_B"]},
                {"id": "t3", "kind": "content_assertion", "required_substrings": ["TRAIN_C"]}
            ]
        }),
        true,
    );
    let partial_overfit = write_skill(
        &tmp.path.join("partial-overfit"),
        "overfit-skill",
        "Verify overfitted candidates auto-revert when holdout does not improve.",
        "# Overfit Skill\n\n## Workflow\n\nPartial candidate contains TRAIN_A TRAIN_B HOLDOUT_A with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let partial_reverted = runner::run_hill_climb(
        &baseline,
        &partial_bench,
        &cfg,
        Some(runner::make_candidate_list_proposer(vec![
            partial_overfit.clone(),
        ])),
        None,
        None,
    )
    .expect("partial overfit run");
    assert_eq!(
        partial_reverted["verdict"],
        json!(constants::VERDICT_REVERTED_OVERFIT)
    );
    assert_eq!(
        partial_reverted["overfitVerdict"]["holdoutDelta"],
        json!(0.0)
    );
    assert_eq!(partial_reverted["rounds"][0]["decision"], json!("reverted"));

    let budget_overfit_cfg = runner::HillClimbConfig {
        max_rounds: 2,
        layer: 1,
        budget_usd: 1.0,
        executor_model: s("model-alpha-1"),
        judge_model: s("model-beta-2"),
        external_holdout_dir: Some(holdout_dir),
        holdout_manifest: Some(manifest_path),
        require_sealed_holdout: true,
        repo_root: Some(repo_root()),
        ..Default::default()
    };
    let budget_overfit = runner::run_hill_climb(
        &baseline,
        &partial_bench,
        &budget_overfit_cfg,
        Some(move |round_number: usize, _inc: &Value| {
            Some(runner::CandidateProposal {
                round_number,
                skill_path: partial_overfit.clone(),
                description: s("partial_then_over_budget"),
                estimated_cost_usd: if round_number == 1 { 0.5 } else { 1.0 },
                traces: None,
            })
        }),
        None,
        None,
    )
    .expect("budget overfit run");
    assert_eq!(
        budget_overfit["verdict"],
        json!(constants::VERDICT_REVERTED_OVERFIT)
    );
    assert_eq!(budget_overfit["rounds"][0]["decision"], json!("reverted"));

    let partial_good = write_skill(
        &tmp.path.join("partial-good"),
        "overfit-skill",
        "Verify partial train improvement with holdout gain preserves holdout verdict.",
        "# Overfit Skill\n\n## Workflow\n\nPartial good contains TRAIN_A TRAIN_B HOLDOUT_A HOLDOUT_B with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let partial_good_res = runner::run_hill_climb(
        &baseline,
        &partial_bench,
        &cfg,
        Some(runner::make_candidate_list_proposer(vec![partial_good])),
        None,
        None,
    )
    .expect("partial good run");
    assert_eq!(
        partial_good_res["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(partial_good_res["overfitVerdict"]["overfit"], json!(false));
    assert_eq!(
        partial_good_res["holdoutVerdict"]["reason"],
        json!("sealed_holdout_verified")
    );
}

#[test]
fn cd_g5_stall_non_edit_root_cause_bucketing() {
    let not_stalled = gates::classify_stall_root_causes(&gates::StallSignals {
        consecutive_stalls: 1,
        ..Default::default()
    });
    assert!(!not_stalled.stalled);
    assert_eq!(not_stalled.primary_root_cause, "none");
    assert!(not_stalled.root_causes.is_empty());

    let unexplained = gates::classify_stall_root_causes(&gates::StallSignals {
        consecutive_stalls: 2,
        ..Default::default()
    });
    assert!(unexplained.stalled);
    assert_eq!(
        unexplained.primary_root_cause,
        constants::STALL_ROOT_CAUSE_UNEXPLAINED
    );
    assert_eq!(
        unexplained.root_causes,
        vec![constants::STALL_ROOT_CAUSE_UNEXPLAINED]
    );

    let stale_with_evidence = gates::classify_stall_root_causes(&gates::StallSignals {
        consecutive_stalls: 2,
        stale_model_prior_detected: true,
        ..Default::default()
    });
    assert!(stale_with_evidence.stalled);
    assert_eq!(
        stale_with_evidence.root_causes,
        vec![constants::STALL_ROOT_CAUSE_STALE_MODEL_PRIOR]
    );

    let combined = gates::classify_stall_root_causes(&gates::StallSignals {
        consecutive_stalls: 3,
        has_infra_noise: true,
        saturated: true,
        grader_inconsistent: true,
        stale_model_prior_detected: true,
        non_edit_stall_threshold: 2,
    });
    assert!(combined.stalled);
    assert_eq!(
        combined.primary_root_cause,
        constants::STALL_ROOT_CAUSE_GRADER_INCONSISTENT
    );
    assert_eq!(
        combined.root_causes,
        vec![
            constants::STALL_ROOT_CAUSE_GRADER_INCONSISTENT,
            constants::STALL_ROOT_CAUSE_INFRA_NOISE,
            constants::STALL_ROOT_CAUSE_SATURATION,
            constants::STALL_ROOT_CAUSE_STALE_MODEL_PRIOR,
        ]
    );

    assert!(gates::extract_stale_model_prior_flag(Some(&json!({
        "staleModelPrior": true
    }))));
    assert!(gates::extract_stale_model_prior_flag(Some(&json!({
        "metrics": { "stale_model_prior": true }
    }))));
    assert!(!gates::extract_stale_model_prior_flag(Some(&json!({}))));

    let tmp = ScopedTmp::new("af-sel-cd-g5-stall");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "c1", "kind": "content_assertion", "required_substrings": ["TOK_A"]},
                {"id": "c2", "kind": "content_assertion", "required_substrings": ["TOK_B"]},
                {"id": "c3", "kind": "content_assertion", "required_substrings": ["TOK_C"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "stall-skill",
        "Verify unexplained consecutive stalls are distinct from stale_model_prior.",
        "# Stall Skill\n\n## Workflow\n\nBaseline contains TOK_A only with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let unexplained_res = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig {
            max_rounds: 2,
            ..Default::default()
        },
        None::<fn(usize, &Value) -> Option<runner::CandidateProposal>>,
        None,
        None,
    )
    .expect("no_candidate stall run");
    assert_eq!(
        unexplained_res["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(unexplained_res["stallDiagnosis"]["stalled"], json!(true));
    assert_eq!(
        unexplained_res["stallDiagnosis"]["consecutiveStalls"],
        json!(2)
    );
    assert_eq!(
        unexplained_res["stallDiagnosis"]["rootCauses"],
        json!([constants::STALL_ROOT_CAUSE_UNEXPLAINED])
    );

    let prior_trace = json!({ "staleModelPrior": true });
    let prior_res = runner::run_hill_climb(
        &baseline,
        &bench,
        &runner::HillClimbConfig {
            max_rounds: 2,
            ..Default::default()
        },
        Some(runner::make_candidate_list_proposer_with_traces(
            vec![baseline.clone(), baseline.clone()],
            vec![Some(prior_trace.clone()), Some(prior_trace)],
        )),
        None,
        None,
    )
    .expect("stale prior stall run");
    assert_eq!(prior_res["stallDiagnosis"]["stalled"], json!(true));
    assert_eq!(
        prior_res["stallDiagnosis"]["rootCauses"],
        json!([constants::STALL_ROOT_CAUSE_STALE_MODEL_PRIOR])
    );
}

#[test]
fn cd_g5_r2_regrade_empty_trace_dir_input_restore_and_embedded_noise() {
    let tmp = ScopedTmp::new("af-sel-cd-g5-r2");
    let bench = write_benchmark(
        &tmp.path.join("bench.json"),
        &json!({
            "cases": [
                {"id": "c1", "kind": "content_assertion", "required_substrings": ["TOK_A"]},
                {"id": "c2", "kind": "content_assertion", "required_substrings": ["TOK_B"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "r2-skill",
        "Verify R2 fixes reject empty regrade JSON, handle directory skill inputs, and restore rejected edits.",
        "# R2 Skill\n\n## Workflow\n\nBaseline contains TOK_A only with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let passing = write_skill(
        &tmp.path.join("pass"),
        "r2-skill",
        "Verify R2 fixes reject empty regrade JSON, handle directory skill inputs, and restore rejected edits.",
        "# R2 Skill\n\n## Workflow\n\nCandidate contains TOK_A and TOK_B with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );

    for (label, body) in [("empty-obj", "{}"), ("empty-cases", r#"{"cases":{}}"#)] {
        let dir = tmp.path.join(label);
        fs::create_dir_all(&dir).expect("mkdir regrade");
        fs::write(dir.join("round-1.json"), body).expect("write empty regrade");
        let proc = run_cli(
            &[
                s("hill-climb"),
                s("--skill"),
                baseline.display().to_string(),
                s("--benchmark"),
                bench.display().to_string(),
                s("--candidates"),
                passing.display().to_string(),
                s("--regrade-traces-dir"),
                dir.display().to_string(),
                s("--max-rounds"),
                s("1"),
            ],
            &[],
        );
        assert_eq!(
            proc.status.code(),
            Some(constants::EXIT_ESCALATE_STEP_BACK),
            "{label}"
        );
        let doc: Value = serde_json::from_slice(&proc.stdout).expect("json");
        assert_eq!(doc["rounds"][0]["decision"], json!("discard"), "{label}");
        assert_eq!(
            doc["rounds"][0]["reason"],
            json!(constants::REASON_GRADER_INCONSISTENT),
            "{label}"
        );
    }

    let skill_dir = baseline.parent().expect("skill dir").to_path_buf();
    let dir_run = runner::run_hill_climb(
        &skill_dir,
        &bench,
        &runner::HillClimbConfig {
            max_rounds: 1,
            ..Default::default()
        },
        Some(runner::make_candidate_list_proposer(vec![passing.clone()])),
        None,
        None,
    )
    .expect("directory skill input run");
    assert_eq!(dir_run["verdict"], json!(constants::VERDICT_PASS));

    let base_bytes = fs::read(&baseline).expect("base bytes");
    let passing_bytes = fs::read(&passing).expect("pass bytes");
    let base_for_regrade = baseline.clone();
    let pass_for_regrade = passing_bytes.clone();
    let regrade_discard = runner::run_hill_climb_with_regrader(
        &baseline,
        &bench,
        &runner::HillClimbConfig {
            max_rounds: 1,
            ..Default::default()
        },
        Some(move |round_number: usize, _inc: &Value| {
            fs::write(&base_for_regrade, &pass_for_regrade).expect("overwrite");
            Some(runner::CandidateProposal {
                round_number,
                skill_path: base_for_regrade.clone(),
                description: s("in_place_flaky"),
                estimated_cost_usd: 0.0,
                traces: None,
            })
        }),
        Some(|pass: usize, report: &Value| {
            let mut out = gates::extract_grade_outcomes_from_report(report);
            if pass == 1
                && let Some(first) = out.first_mut()
            {
                first.passed = !first.passed;
            }
            out
        }),
        None,
        None,
    )
    .expect("regrade discard");
    assert_eq!(regrade_discard["rounds"][0]["decision"], json!("discard"));
    assert_eq!(
        regrade_discard["rounds"][0]["skillFileOverwrittenAndRestored"],
        json!(true)
    );
    assert_eq!(
        fs::read(&baseline).expect("after regrade discard"),
        base_bytes
    );

    let partial_bench = write_benchmark(
        &tmp.path.join("partial.json"),
        &json!({
            "cases": [
                {"id": "c1", "kind": "content_assertion", "required_substrings": ["TOK_A"]},
                {"id": "c2", "kind": "content_assertion", "required_substrings": ["TOK_B"]},
                {"id": "c3", "kind": "content_assertion", "required_substrings": ["TOK_C"]}
            ]
        }),
        true,
    );
    let round1_cand = write_skill(
        &tmp.path.join("r1"),
        "r2-skill",
        "Verify R2 fixes reject empty regrade JSON, handle directory skill inputs, and restore rejected edits.",
        "# R2 Skill\n\n## Workflow\n\nRound1 contains TOK_A and TOK_B with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let r1_bytes = fs::read(&round1_cand).expect("r1 bytes");
    let r1_for_closure = round1_cand.clone();
    let noisy_bytes = passing_bytes;
    let restore_last_accepted = runner::run_hill_climb(
        &baseline,
        &partial_bench,
        &runner::HillClimbConfig {
            max_rounds: 2,
            ..Default::default()
        },
        Some(move |round_number: usize, _inc: &Value| {
            if round_number == 1 {
                Some(runner::CandidateProposal {
                    round_number,
                    skill_path: r1_for_closure.clone(),
                    description: s("accept_r1"),
                    estimated_cost_usd: 0.0,
                    traces: None,
                })
            } else {
                fs::write(&r1_for_closure, &noisy_bytes).expect("overwrite r1");
                Some(runner::CandidateProposal {
                    round_number,
                    skill_path: r1_for_closure.clone(),
                    description: s("noisy_r2"),
                    estimated_cost_usd: 0.0,
                    traces: Some(json!({
                        "cases": {
                            "c1": {"finish_reason": "length"}
                        }
                    })),
                })
            }
        }),
        None,
        None,
    )
    .expect("restore last accepted");
    assert_eq!(
        restore_last_accepted["rounds"][0]["decision"],
        json!("keep")
    );
    assert_eq!(
        restore_last_accepted["rounds"][1]["decision"],
        json!("discard")
    );
    assert_eq!(
        restore_last_accepted["rounds"][1]["reason"],
        json!(constants::BUCKET_INFRA_NOISE)
    );
    assert_eq!(
        restore_last_accepted["rounds"][1]["skillFileOverwrittenAndRestored"],
        json!(true)
    );
    assert_eq!(fs::read(&round1_cand).expect("r1 restored"), r1_bytes);

    let embedded_bench = write_benchmark(
        &tmp.path.join("embedded.json"),
        &json!({
            "cases": [
                {
                    "id": "benchmark.case[0]",
                    "kind": "trace_replay",
                    "trace": {
                        "output": "safe output",
                        "finish_reason": "length"
                    }
                }
            ]
        }),
        true,
    );
    let embedded_eval = evaluator::evaluate_skill_bundle(
        &passing,
        Some(
            &serde_json::from_str::<Value>(&fs::read_to_string(&embedded_bench).expect("read"))
                .expect("j"),
        ),
        None,
    )
    .expect("embedded eval");
    assert_eq!(
        gates::compute_benchmark_case_pass_rate(&embedded_eval.report),
        Some(1.0)
    );

    let embedded_run = runner::run_hill_climb(
        &passing,
        &embedded_bench,
        &runner::HillClimbConfig {
            max_rounds: 2,
            ..Default::default()
        },
        None::<fn(usize, &Value) -> Option<runner::CandidateProposal>>,
        None,
        None,
    )
    .expect("embedded noise run");
    assert_eq!(
        embedded_run["verdict"],
        json!(constants::VERDICT_ESCALATE_STEP_BACK)
    );
    assert_eq!(
        embedded_run["nextAction"],
        json!(constants::BUCKET_INFRA_NOISE)
    );

    let embedded_stall_bench = write_benchmark(
        &tmp.path.join("embedded-stall.json"),
        &json!({
            "cases": [
                {
                    "id": "t1",
                    "kind": "trace_replay",
                    "trace": {
                        "output": "safe output",
                        "finish_reason": "length"
                    }
                },
                {
                    "id": "c1",
                    "kind": "content_assertion",
                    "required_substrings": ["NEVER_PRESENT_R2"]
                }
            ]
        }),
        true,
    );
    let no_cand_infra = runner::run_hill_climb(
        &baseline,
        &embedded_stall_bench,
        &runner::HillClimbConfig {
            max_rounds: 2,
            ..Default::default()
        },
        None::<fn(usize, &Value) -> Option<runner::CandidateProposal>>,
        None,
        None,
    )
    .expect("no candidate infra stall");
    assert_eq!(no_cand_infra["stallDiagnosis"]["stalled"], json!(true));
    assert_eq!(
        no_cand_infra["stallDiagnosis"]["rootCauses"],
        json!([constants::STALL_ROOT_CAUSE_INFRA_NOISE])
    );
}

#[test]
fn cd_g5_r3_budget_exceeded_restores_before_holdout_overfit_check() {
    let tmp = ScopedTmp::new("af-sel-cd-g5-r3-budget-holdout");
    let ext_tmp = ScopedTmp::new("af-sel-cd-g5-r3-holdout");
    let holdout_dir = ext_tmp.path.join("holdout-10");
    fs::create_dir_all(&holdout_dir).expect("mkdir holdout");
    let mut manifest_lines = Vec::new();
    for idx in 1..=10 {
        let fname = format!("case-{idx:02}.json");
        let token = if idx <= 5 { "HOLDOUT_A" } else { "HOLDOUT_B" };
        let payload = json!({
            "cases": [{
                "id": format!("h{idx:02}"),
                "kind": "content_assertion",
                "required_substrings": [token]
            }]
        });
        let fpath = holdout_dir.join(&fname);
        fs::write(
            &fpath,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&payload).expect("json")
            ),
        )
        .expect("write holdout case");
        let digest = sealed::sha256_file(&fpath).expect("sha256");
        manifest_lines.push(format!("{digest}  {fname}"));
    }
    let manifest_path = holdout_dir.join("manifest.sha256");
    fs::write(&manifest_path, format!("{}\n", manifest_lines.join("\n"))).expect("manifest");

    let bench = write_benchmark(
        &tmp.path.join("partial-bench.json"),
        &json!({
            "cases": [
                {"id": "t1", "kind": "content_assertion", "required_substrings": ["TRAIN_A"]},
                {"id": "t2", "kind": "content_assertion", "required_substrings": ["TRAIN_B"]},
                {"id": "t3", "kind": "content_assertion", "required_substrings": ["TRAIN_C"]}
            ]
        }),
        true,
    );
    let baseline = write_skill(
        &tmp.path.join("base"),
        "r3-budget-skill",
        "Verify budget exceeded restores accepted skill bytes before holdout overfit check.",
        "# R3 Budget Skill\n\n## Workflow\n\nBaseline contains TRAIN_A and HOLDOUT_A with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let accepted_r1 = write_skill(
        &tmp.path.join("r1"),
        "r3-budget-skill",
        "Verify budget exceeded restores accepted skill bytes before holdout overfit check.",
        "# R3 Budget Skill\n\n## Workflow\n\nAccepted round1 contains TRAIN_A TRAIN_B HOLDOUT_A HOLDOUT_B with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let bad_r2 = write_skill(
        &tmp.path.join("r2"),
        "r3-budget-skill",
        "Verify budget exceeded restores accepted skill bytes before holdout overfit check.",
        "# R3 Budget Skill\n\n## Workflow\n\nRejected round2 drops holdout tokens completely with detailed deterministic operational guidance exceeding minimum body length bounds.",
        "1.0.0",
        "MIT",
        &[],
    );
    let r1_bytes = fs::read(&accepted_r1).expect("read r1 bytes");
    let bad_r2_bytes = fs::read(&bad_r2).expect("read r2 bytes");
    let r1_for_closure = accepted_r1.clone();
    let cfg = runner::HillClimbConfig {
        max_rounds: 2,
        layer: 1,
        budget_usd: 1.0,
        executor_model: s("model-alpha-1"),
        judge_model: s("model-beta-2"),
        external_holdout_dir: Some(holdout_dir),
        holdout_manifest: Some(manifest_path),
        require_sealed_holdout: true,
        repo_root: Some(repo_root()),
        ..Default::default()
    };

    let res = runner::run_hill_climb(
        &baseline,
        &bench,
        &cfg,
        Some(move |round_number: usize, _inc: &Value| {
            if round_number == 1 {
                Some(runner::CandidateProposal {
                    round_number,
                    skill_path: r1_for_closure.clone(),
                    description: s("accept_generalizing_r1"),
                    estimated_cost_usd: 0.5,
                    traces: None,
                })
            } else {
                fs::write(&r1_for_closure, &bad_r2_bytes)
                    .expect("overwrite r1 before budget check");
                Some(runner::CandidateProposal {
                    round_number,
                    skill_path: r1_for_closure.clone(),
                    description: s("over_budget_overwrite_r2"),
                    estimated_cost_usd: 1.0,
                    traces: None,
                })
            }
        }),
        None,
        None,
    )
    .expect("budget restore before holdout run");
    assert_eq!(res["verdict"], json!(constants::VERDICT_BUDGET_EXCEEDED));
    assert_eq!(res["skillFileOverwrittenAndRestored"], json!(true));
    assert_eq!(res["overfitVerdict"]["overfit"], json!(false));
    assert_eq!(
        res["holdoutVerdict"]["reason"],
        json!("sealed_holdout_verified")
    );
    assert_eq!(fs::read(&accepted_r1).expect("r1 preserved"), r1_bytes);
}
