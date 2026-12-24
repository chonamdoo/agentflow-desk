use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_tools::skill_eval::{blind, constants, evaluator, runner, sealed};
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

    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden_tokens = [
        "std::net",
        "TcpStream",
        "UdpSocket",
        "tokio::net",
        "reqwest",
    ];
    let mut stack = vec![src_root];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read_dir").flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                let text = fs::read_to_string(&p).expect("read rs");
                for tok in forbidden_tokens {
                    assert!(
                        !text.contains(tok),
                        "Layer-0 crate must not reference network symbol '{tok}' in {}",
                        p.display()
                    );
                }
            }
        }
    }
}
