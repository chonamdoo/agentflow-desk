use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::constants::{
    DEFAULT_MIN_HOLDOUT_CASES, EXIT_ARCH_OR_CI_GAP, EXIT_BENCHMARK_TAMPERED, EXIT_FAILED, EXIT_OK,
    EXIT_USAGE_ERROR, MAX_HILL_ROUNDS, VERDICT_BENCHMARK_TAMPERED,
};
use super::evaluator::{evaluate_skill_bundle, load_json_object};
use super::runner::{
    CandidateProposal, HillClimbConfig, make_candidate_list_proposer,
    make_candidate_list_proposer_with_traces, run_hill_climb,
};
use super::sealed::{
    HoldoutValidationError, ReceiptError, build_layer2_pass_receipt, capture_benchmark_seal,
    capture_external_holdout_dir, holdout_verdict_from_dir_seal, holdout_verdict_from_error,
    validate_external_holdout_path, validate_single_holdout_min_cases, verify_benchmark_seal,
    verify_external_holdout_dir_seal, write_seal_file,
};

fn format_report(payload: &Value, fmt: &str) -> String {
    if fmt == "json" {
        return serde_json::to_string_pretty(payload).unwrap_or_default();
    }
    let mut lines = Vec::new();
    if let Some(verdict) = payload.get("verdict").and_then(Value::as_str) {
        let rounds_exec = payload
            .get("roundsExecuted")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let max_rounds = payload
            .get("maxRounds")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cumulative = payload
            .get("cumulativeRoundsUsed")
            .and_then(Value::as_u64)
            .unwrap_or(rounds_exec);
        let exit_code = payload.get("exitCode").and_then(Value::as_i64).unwrap_or(0);
        lines.push(format!(
            "verdict={verdict} exit={exit_code} rounds={rounds_exec}/{max_rounds} cumulative={cumulative}/{MAX_HILL_ROUNDS}"
        ));
        if let (Some(base), Some(fin)) = (
            payload.get("baselineScore").and_then(Value::as_f64),
            payload.get("finalScore").and_then(Value::as_f64),
        ) {
            lines.push(format!("score={base:.4}->{fin:.4}"));
        }
    } else {
        let skill_id = payload.get("skillId").and_then(Value::as_str).unwrap_or("");
        let skill_ver = payload
            .get("skillVersion")
            .and_then(Value::as_str)
            .unwrap_or("");
        let passed = payload
            .get("passed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let score = payload.get("score").and_then(Value::as_f64).unwrap_or(0.0);
        let passed_checks = payload
            .get("passedChecks")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total_checks = payload
            .get("totalChecks")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        lines.push(format!(
            "skill={skill_id}@{skill_ver} passed={passed} score={score:.4} checks={passed_checks}/{total_checks}"
        ));
        if let Some(failures) = payload.get("failures").and_then(Value::as_array) {
            for f in failures {
                lines.push(format!(
                    "  - [{} | {}] {}::{}: {}",
                    f.get("signal").and_then(Value::as_str).unwrap_or(""),
                    f.get("taxonomyClass").and_then(Value::as_str).unwrap_or(""),
                    f.get("caseId").and_then(Value::as_str).unwrap_or(""),
                    f.get("checkId").and_then(Value::as_str).unwrap_or(""),
                    f.get("message").and_then(Value::as_str).unwrap_or(""),
                ));
            }
        }
    }
    lines.join("\n")
}

fn emit_output(
    payload: &Value,
    fmt: &str,
    output_path: Option<&Path>,
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let rendered = format_report(payload, fmt);
    let _ = writeln!(stdout, "{rendered}");
    if let Some(out) = output_path {
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
        }
        let body =
            serde_json::to_string_pretty(payload).map_err(|err| format!("JSON error: {err}"))?;
        fs::write(out, format!("{body}\n"))
            .map_err(|err| format!("Failed to write {}: {err}", out.display()))?;
    }
    Ok(())
}

fn require_arg<'a>(args: &'a [String], idx: usize, flag: &str) -> Result<&'a str, String> {
    args.get(idx)
        .map(String::as_str)
        .ok_or_else(|| format!("Missing value for {flag}"))
}

fn validate_format(val: &str) -> Result<String, String> {
    match val {
        "json" | "text" => Ok(val.to_string()),
        other => Err(format!(
            "Invalid --format '{other}' (expected json or text)"
        )),
    }
}

fn handle_evaluate(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut skill: Option<PathBuf> = None;
    let mut benchmark: Option<PathBuf> = None;
    let mut seal_path: Option<PathBuf> = None;
    let mut traces: Option<PathBuf> = None;
    let mut fmt = "json".to_string();
    let mut output: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        let res: Result<(), String> = match args[i].as_str() {
            "--skill" => {
                i += 1;
                require_arg(args, i, "--skill").map(|v| skill = Some(PathBuf::from(v)))
            }
            "--benchmark" => {
                i += 1;
                require_arg(args, i, "--benchmark").map(|v| benchmark = Some(PathBuf::from(v)))
            }
            "--seal" => {
                i += 1;
                require_arg(args, i, "--seal").map(|v| seal_path = Some(PathBuf::from(v)))
            }
            "--traces" => {
                i += 1;
                require_arg(args, i, "--traces").map(|v| traces = Some(PathBuf::from(v)))
            }
            "--format" => {
                i += 1;
                require_arg(args, i, "--format")
                    .and_then(validate_format)
                    .map(|v| fmt = v)
            }
            "--output" => {
                i += 1;
                require_arg(args, i, "--output").map(|v| output = Some(PathBuf::from(v)))
            }
            other => Err(format!("Unknown argument for evaluate: {other}")),
        };
        if let Err(err) = res {
            let _ = writeln!(stderr, "ERROR: {err}");
            return EXIT_USAGE_ERROR;
        }
        i += 1;
    }

    let Some(skill_path) = skill else {
        let _ = writeln!(stderr, "ERROR: evaluate requires --skill");
        return EXIT_USAGE_ERROR;
    };

    let mut captured_seal = None;
    if let Some(ref bpath) = benchmark {
        match capture_benchmark_seal(bpath, seal_path.as_deref(), seal_path.is_some()) {
            Ok(s) => captured_seal = Some(s),
            Err(exc) => {
                let payload = json!({
                    "verdict": VERDICT_BENCHMARK_TAMPERED,
                    "exitCode": EXIT_BENCHMARK_TAMPERED,
                    "detail": exc.to_string(),
                    "reason": exc.reason,
                });
                let _ = emit_output(&payload, &fmt, output.as_deref(), stdout);
                return EXIT_BENCHMARK_TAMPERED;
            }
        }
    }

    let traces_doc = match traces {
        Some(ref tp) => match load_json_object(tp) {
            Ok(doc) => Some(doc),
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: {err}");
                return EXIT_FAILED;
            }
        },
        None => None,
    };

    let outcome = match evaluate_skill_bundle(
        &skill_path,
        captured_seal.as_ref().map(|s| &s.benchmark_doc),
        traces_doc.as_ref(),
    ) {
        Ok(res) => res,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            return EXIT_FAILED;
        }
    };

    let mut public_report = outcome.report;
    if let Some(ref seal) = captured_seal {
        if let Err(exc) = verify_benchmark_seal(seal) {
            let payload = json!({
                "verdict": VERDICT_BENCHMARK_TAMPERED,
                "exitCode": EXIT_BENCHMARK_TAMPERED,
                "detail": exc.to_string(),
                "reason": exc.reason,
            });
            let _ = emit_output(&payload, &fmt, output.as_deref(), stdout);
            return EXIT_BENCHMARK_TAMPERED;
        }
        if let Some(obj) = public_report.as_object_mut() {
            obj.insert(
                "benchmarkPath".to_string(),
                json!(seal.benchmark_path.display().to_string()),
            );
            obj.insert("benchmarkSha256".to_string(), json!(seal.digest_sha256));
        }
    }

    if let Err(err) = emit_output(&public_report, &fmt, output.as_deref(), stdout) {
        let _ = writeln!(stderr, "ERROR: {err}");
        return EXIT_FAILED;
    }

    if public_report
        .get("passed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return EXIT_OK;
    }
    if public_report
        .get("taxonomySummary")
        .and_then(|s| s.get("hasArchOrCiGap"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return EXIT_ARCH_OR_CI_GAP;
    }
    EXIT_FAILED
}

fn handle_hill_climb(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut skill: Option<PathBuf> = None;
    let mut benchmark: Option<PathBuf> = None;
    let mut seal_path: Option<PathBuf> = None;
    let mut traces: Option<PathBuf> = None;
    let mut candidate_trace_paths: Vec<PathBuf> = Vec::new();
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut config = HillClimbConfig::default();
    let mut fmt = "json".to_string();
    let mut output: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        let res: Result<(), String> = match args[i].as_str() {
            "--skill" => {
                i += 1;
                require_arg(args, i, "--skill").map(|v| skill = Some(PathBuf::from(v)))
            }
            "--benchmark" => {
                i += 1;
                require_arg(args, i, "--benchmark").map(|v| benchmark = Some(PathBuf::from(v)))
            }
            "--seal" => {
                i += 1;
                require_arg(args, i, "--seal").map(|v| seal_path = Some(PathBuf::from(v)))
            }
            "--traces" => {
                i += 1;
                require_arg(args, i, "--traces").map(|v| traces = Some(PathBuf::from(v)))
            }
            "--candidate-traces" => {
                while let Some(nxt) = args.get(i + 1) {
                    if nxt.starts_with("--") {
                        break;
                    }
                    i += 1;
                    candidate_trace_paths.push(PathBuf::from(nxt));
                }
                Ok(())
            }
            "--candidates" => {
                while let Some(nxt) = args.get(i + 1) {
                    if nxt.starts_with("--") {
                        break;
                    }
                    i += 1;
                    candidates.push(PathBuf::from(nxt));
                }
                Ok(())
            }
            "--max-rounds" => {
                i += 1;
                require_arg(args, i, "--max-rounds")
                    .and_then(|v| {
                        v.parse::<isize>()
                            .map_err(|_| format!("Invalid integer for --max-rounds: '{v}'"))
                    })
                    .map(|v| config.max_rounds = v)
            }
            "--rounds-used" => {
                i += 1;
                require_arg(args, i, "--rounds-used")
                    .and_then(|v| {
                        v.parse::<isize>()
                            .map_err(|_| format!("Invalid integer for --rounds-used: '{v}'"))
                    })
                    .map(|v| config.rounds_used = v)
            }
            "--ledger" => {
                i += 1;
                require_arg(args, i, "--ledger")
                    .map(|v| config.ledger_path = Some(PathBuf::from(v)))
            }
            "--layer" => {
                i += 1;
                require_arg(args, i, "--layer")
                    .and_then(|v| {
                        v.parse::<i32>()
                            .map_err(|_| format!("Invalid integer for --layer: '{v}'"))
                    })
                    .map(|v| config.layer = v)
            }
            "--live-llm" => {
                config.live_llm = true;
                Ok(())
            }
            "--budget-usd" => {
                i += 1;
                require_arg(args, i, "--budget-usd")
                    .and_then(|v| {
                        v.parse::<f64>()
                            .map_err(|_| format!("Invalid float for --budget-usd: '{v}'"))
                    })
                    .map(|v| config.budget_usd = v)
            }
            "--cost-parity" => {
                config.enforce_cost_parity = true;
                Ok(())
            }
            "--max-cost-ratio" => {
                i += 1;
                require_arg(args, i, "--max-cost-ratio")
                    .and_then(|v| {
                        v.parse::<f64>()
                            .map_err(|_| format!("Invalid float for --max-cost-ratio: '{v}'"))
                    })
                    .map(|v| {
                        config.enforce_cost_parity = true;
                        config.max_cost_ratio = Some(v);
                    })
            }
            "--min-delta" => {
                i += 1;
                require_arg(args, i, "--min-delta")
                    .and_then(|v| {
                        v.parse::<f64>()
                            .map_err(|_| format!("Invalid float for --min-delta: '{v}'"))
                    })
                    .map(|v| config.min_delta = Some(v))
            }
            "--noise-floor-multiplier" => {
                i += 1;
                require_arg(args, i, "--noise-floor-multiplier")
                    .and_then(|v| {
                        v.parse::<f64>().map_err(|_| {
                            format!("Invalid float for --noise-floor-multiplier: '{v}'")
                        })
                    })
                    .map(|v| config.noise_floor_multiplier = Some(v))
            }
            "--external-holdout-dir" => {
                i += 1;
                require_arg(args, i, "--external-holdout-dir")
                    .map(|v| config.external_holdout_dir = Some(PathBuf::from(v)))
            }
            "--holdout-manifest" => {
                i += 1;
                require_arg(args, i, "--holdout-manifest")
                    .map(|v| config.holdout_manifest = Some(PathBuf::from(v)))
            }
            "--require-sealed-holdout" => {
                config.require_sealed_holdout = true;
                Ok(())
            }
            "--min-holdout-cases" => {
                i += 1;
                require_arg(args, i, "--min-holdout-cases")
                    .and_then(|v| {
                        v.parse::<usize>()
                            .map_err(|_| format!("Invalid integer for --min-holdout-cases: '{v}'"))
                    })
                    .map(|v| config.min_holdout_cases = Some(v))
            }
            "--regrade-traces-dir" => {
                i += 1;
                require_arg(args, i, "--regrade-traces-dir")
                    .map(|v| config.regrade_traces_dir = Some(PathBuf::from(v)))
            }
            "--repo-root" => {
                i += 1;
                require_arg(args, i, "--repo-root")
                    .map(|v| config.repo_root = Some(PathBuf::from(v)))
            }
            "--executor-model" => {
                i += 1;
                require_arg(args, i, "--executor-model")
                    .map(|v| config.executor_model = v.to_string())
            }
            "--judge-model" => {
                i += 1;
                require_arg(args, i, "--judge-model").map(|v| config.judge_model = v.to_string())
            }
            "--format" => {
                i += 1;
                require_arg(args, i, "--format")
                    .and_then(validate_format)
                    .map(|v| fmt = v)
            }
            "--output" => {
                i += 1;
                require_arg(args, i, "--output").map(|v| output = Some(PathBuf::from(v)))
            }
            other => Err(format!("Unknown argument for hill-climb: {other}")),
        };
        if let Err(err) = res {
            let _ = writeln!(stderr, "ERROR: {err}");
            return EXIT_USAGE_ERROR;
        }
        i += 1;
    }

    let (Some(skill_path), Some(benchmark_path)) = (skill, benchmark) else {
        let _ = writeln!(stderr, "ERROR: hill-climb requires --skill and --benchmark");
        return EXIT_USAGE_ERROR;
    };

    if let Err(exc) = config.validate() {
        let _ = writeln!(stderr, "ERROR: {exc}");
        return EXIT_USAGE_ERROR;
    }

    let baseline_traces = match traces {
        Some(ref tp) => match load_json_object(tp) {
            Ok(doc) => Some(doc),
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: {err}");
                return EXIT_FAILED;
            }
        },
        None => None,
    };

    let mut loaded_candidate_traces: Vec<Option<Value>> = Vec::new();
    for tp in &candidate_trace_paths {
        match load_json_object(tp) {
            Ok(doc) => loaded_candidate_traces.push(Some(doc)),
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: {err}");
                return EXIT_FAILED;
            }
        }
    }

    let result = if candidates.is_empty() {
        run_hill_climb::<fn(usize, &Value) -> Option<CandidateProposal>>(
            &skill_path,
            &benchmark_path,
            &config,
            None,
            seal_path.as_deref(),
            baseline_traces.as_ref(),
        )
    } else if !loaded_candidate_traces.is_empty() {
        let proposer =
            make_candidate_list_proposer_with_traces(candidates, loaded_candidate_traces);
        run_hill_climb(
            &skill_path,
            &benchmark_path,
            &config,
            Some(proposer),
            seal_path.as_deref(),
            baseline_traces.as_ref(),
        )
    } else {
        let proposer = make_candidate_list_proposer(candidates);
        run_hill_climb(
            &skill_path,
            &benchmark_path,
            &config,
            Some(proposer),
            seal_path.as_deref(),
            baseline_traces.as_ref(),
        )
    };

    match result {
        Ok(payload) => {
            if let Err(err) = emit_output(&payload, &fmt, output.as_deref(), stdout) {
                let _ = writeln!(stderr, "ERROR: {err}");
                return EXIT_FAILED;
            }
            payload
                .get("exitCode")
                .and_then(Value::as_i64)
                .and_then(|c| i32::try_from(c).ok())
                .unwrap_or(EXIT_FAILED)
        }
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            EXIT_FAILED
        }
    }
}

fn handle_verify_sealed(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut skill: Option<PathBuf> = None;
    let mut holdout: Option<PathBuf> = None;
    let mut external_holdout_dir: Option<PathBuf> = None;
    let mut seal_path: Option<PathBuf> = None;
    let mut holdout_manifest: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut receipt_out: Option<PathBuf> = None;
    let mut require_sealed_holdout = false;
    let mut min_holdout_cases: Option<usize> = None;
    let mut fmt = "json".to_string();

    let mut i = 0usize;
    while i < args.len() {
        let res: Result<(), String> = match args[i].as_str() {
            "--skill" => {
                i += 1;
                require_arg(args, i, "--skill").map(|v| skill = Some(PathBuf::from(v)))
            }
            "--holdout" => {
                i += 1;
                require_arg(args, i, "--holdout").map(|v| holdout = Some(PathBuf::from(v)))
            }
            "--external-holdout-dir" => {
                i += 1;
                require_arg(args, i, "--external-holdout-dir")
                    .map(|v| external_holdout_dir = Some(PathBuf::from(v)))
            }
            "--seal" => {
                i += 1;
                require_arg(args, i, "--seal").map(|v| seal_path = Some(PathBuf::from(v)))
            }
            "--holdout-manifest" => {
                i += 1;
                require_arg(args, i, "--holdout-manifest")
                    .map(|v| holdout_manifest = Some(PathBuf::from(v)))
            }
            "--repo-root" => {
                i += 1;
                require_arg(args, i, "--repo-root").map(|v| repo_root = Some(PathBuf::from(v)))
            }
            "--receipt-out" => {
                i += 1;
                require_arg(args, i, "--receipt-out").map(|v| receipt_out = Some(PathBuf::from(v)))
            }
            "--require-sealed-holdout" => {
                require_sealed_holdout = true;
                Ok(())
            }
            "--min-holdout-cases" => {
                i += 1;
                require_arg(args, i, "--min-holdout-cases")
                    .and_then(|v| {
                        v.parse::<usize>()
                            .map_err(|_| format!("Invalid integer for --min-holdout-cases: '{v}'"))
                    })
                    .map(|v| min_holdout_cases = Some(v))
            }
            "--format" => {
                i += 1;
                require_arg(args, i, "--format")
                    .and_then(validate_format)
                    .map(|v| fmt = v)
            }
            other => Err(format!("Unknown argument for verify-sealed: {other}")),
        };
        if let Err(err) = res {
            let _ = writeln!(stderr, "ERROR: {err}");
            return EXIT_USAGE_ERROR;
        }
        i += 1;
    }

    if let Some(min_c) = min_holdout_cases
        && min_c == 0
    {
        let _ = writeln!(stderr, "ERROR: min_holdout_cases must be >= 1");
        return EXIT_USAGE_ERROR;
    }

    let Some(skill_path) = skill else {
        let _ = writeln!(stderr, "ERROR: verify-sealed requires --skill");
        return EXIT_USAGE_ERROR;
    };

    if holdout.is_some() && external_holdout_dir.is_some() {
        let _ = writeln!(
            stderr,
            "ERROR: verify-sealed accepts either --holdout or --external-holdout-dir, not both"
        );
        return EXIT_USAGE_ERROR;
    }

    if holdout_manifest.is_some() && external_holdout_dir.is_none() {
        let _ = writeln!(
            stderr,
            "ERROR: --holdout-manifest requires --external-holdout-dir"
        );
        return EXIT_USAGE_ERROR;
    }

    if let Some(holdout_dir) = external_holdout_dir {
        let min_cases = min_holdout_cases.unwrap_or(DEFAULT_MIN_HOLDOUT_CASES);
        let dir_manifest = holdout_manifest.as_deref().or(seal_path.as_deref());
        let dir_seal = match capture_external_holdout_dir(
            &holdout_dir,
            dir_manifest,
            repo_root.as_deref(),
            true,
            min_cases,
        ) {
            Ok(s) => s,
            Err(err) => {
                let exit_code = match err {
                    HoldoutValidationError::Tampered(_) => EXIT_BENCHMARK_TAMPERED,
                    _ => EXIT_USAGE_ERROR,
                };
                let verdict = holdout_verdict_from_error(&holdout_dir, &err, min_cases);
                let payload = json!({
                    "verdict": if exit_code == EXIT_BENCHMARK_TAMPERED { VERDICT_BENCHMARK_TAMPERED } else { "holdout_rejected" },
                    "exitCode": exit_code,
                    "reason": err.reason(),
                    "detail": err.to_string(),
                    "holdoutVerdict": verdict,
                });
                let _ = writeln!(stderr, "ERROR: {err}");
                let _ = emit_output(&payload, &fmt, None, stdout);
                return exit_code;
            }
        };

        let outcome = match evaluate_skill_bundle(&skill_path, Some(&dir_seal.benchmark_doc), None)
        {
            Ok(o) => o,
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: {err}");
                return EXIT_FAILED;
            }
        };

        if let Err(err) = verify_external_holdout_dir_seal(&dir_seal) {
            let verdict = holdout_verdict_from_error(
                &holdout_dir,
                &HoldoutValidationError::Tampered(err.clone()),
                min_cases,
            );
            let payload = json!({
                "verdict": VERDICT_BENCHMARK_TAMPERED,
                "exitCode": EXIT_BENCHMARK_TAMPERED,
                "detail": err.to_string(),
                "reason": err.reason,
                "holdoutVerdict": verdict,
            });
            let _ = emit_output(&payload, &fmt, None, stdout);
            return EXIT_BENCHMARK_TAMPERED;
        }

        let eval_passed = outcome
            .report
            .get("passed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let eval_score = outcome.report.get("score").and_then(Value::as_f64);
        let holdout_verdict =
            holdout_verdict_from_dir_seal(&dir_seal, min_cases, Some(eval_passed), eval_score);

        if !eval_passed {
            let mut report = outcome.report;
            if let Some(obj) = report.as_object_mut() {
                obj.insert("holdoutVerdict".to_string(), holdout_verdict);
            }
            let _ = emit_output(&report, &fmt, None, stdout);
            let has_arch = report
                .get("taxonomySummary")
                .and_then(|s| s.get("hasArchOrCiGap"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            return if has_arch {
                EXIT_ARCH_OR_CI_GAP
            } else {
                EXIT_FAILED
            };
        }

        let bundle = match super::skill_bundle::load_skill_bundle(&skill_path) {
            Ok(b) => b,
            Err(err) => {
                let _ = writeln!(stderr, "ERROR: {err}");
                return EXIT_FAILED;
            }
        };
        let passed_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let receipt = json!({
            "schemaVersion": super::constants::RECEIPT_SCHEMA_VERSION,
            "skillId": bundle.name(),
            "version": bundle.version(),
            "bundleSha256": bundle.bundle_sha256,
            "sealedSuiteSha256": dir_seal.digest_sha256,
            "score": outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
            "totalChecks": outcome.report.get("totalChecks").cloned().unwrap_or(json!(0)),
            "passedChecks": outcome.report.get("passedChecks").cloned().unwrap_or(json!(0)),
            "holdoutCaseCount": dir_seal.case_count,
            "holdoutVerdict": holdout_verdict,
            "passedAt": passed_at,
        });
        if let Err(err) = emit_output(&receipt, &fmt, receipt_out.as_deref(), stdout) {
            let _ = writeln!(stderr, "ERROR: {err}");
            return EXIT_FAILED;
        }
        return EXIT_OK;
    }

    let Some(holdout_path) = holdout else {
        let _ = writeln!(
            stderr,
            "ERROR: verify-sealed requires --skill and --holdout or --external-holdout-dir"
        );
        return EXIT_USAGE_ERROR;
    };

    if let Err(exc) = validate_external_holdout_path(&holdout_path, repo_root.as_deref()) {
        let _ = writeln!(stderr, "ERROR: {exc}");
        return EXIT_USAGE_ERROR;
    }

    let seal = match capture_benchmark_seal(&holdout_path, seal_path.as_deref(), true) {
        Ok(s) => s,
        Err(exc) => {
            let payload = json!({
                "verdict": VERDICT_BENCHMARK_TAMPERED,
                "exitCode": EXIT_BENCHMARK_TAMPERED,
                "detail": exc.to_string(),
                "reason": exc.reason,
            });
            let _ = emit_output(&payload, &fmt, None, stdout);
            return EXIT_BENCHMARK_TAMPERED;
        }
    };

    if require_sealed_holdout || min_holdout_cases.is_some() {
        let min_cases = min_holdout_cases.unwrap_or(DEFAULT_MIN_HOLDOUT_CASES);
        if let Err(err) =
            validate_single_holdout_min_cases(&seal.benchmark_doc, &holdout_path, min_cases)
        {
            let verdict = holdout_verdict_from_error(&holdout_path, &err, min_cases);
            let payload = json!({
                "verdict": "holdout_rejected",
                "exitCode": EXIT_USAGE_ERROR,
                "reason": err.reason(),
                "detail": err.to_string(),
                "holdoutVerdict": verdict,
            });
            let _ = writeln!(stderr, "ERROR: {err}");
            let _ = emit_output(&payload, &fmt, None, stdout);
            return EXIT_USAGE_ERROR;
        }
    }

    let outcome = match evaluate_skill_bundle(&skill_path, Some(&seal.benchmark_doc), None) {
        Ok(o) => o,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            return EXIT_FAILED;
        }
    };

    if !outcome
        .report
        .get("passed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let _ = emit_output(&outcome.report, &fmt, None, stdout);
        let has_arch = outcome
            .report
            .get("taxonomySummary")
            .and_then(|s| s.get("hasArchOrCiGap"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        return if has_arch {
            EXIT_ARCH_OR_CI_GAP
        } else {
            EXIT_FAILED
        };
    }

    let receipt = match build_layer2_pass_receipt(
        &skill_path,
        &holdout_path,
        repo_root.as_deref(),
        &outcome.report,
        &seal,
    ) {
        Ok(r) => r,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            return match err {
                ReceiptError::Tampered(_) => EXIT_BENCHMARK_TAMPERED,
                ReceiptError::Boundary(_) => EXIT_USAGE_ERROR,
                ReceiptError::Invalid(_) => EXIT_FAILED,
            };
        }
    };

    if let Err(err) = emit_output(&receipt, &fmt, receipt_out.as_deref(), stdout) {
        let _ = writeln!(stderr, "ERROR: {err}");
        return EXIT_FAILED;
    }
    EXIT_OK
}

fn handle_seal_benchmark(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let mut benchmark: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        let res: Result<(), String> = match args[i].as_str() {
            "--benchmark" => {
                i += 1;
                require_arg(args, i, "--benchmark").map(|v| benchmark = Some(PathBuf::from(v)))
            }
            "--output" => {
                i += 1;
                require_arg(args, i, "--output").map(|v| output = Some(PathBuf::from(v)))
            }
            other => Err(format!("Unknown argument for seal-benchmark: {other}")),
        };
        if let Err(err) = res {
            let _ = writeln!(stderr, "ERROR: {err}");
            return EXIT_USAGE_ERROR;
        }
        i += 1;
    }

    let Some(benchmark_path) = benchmark else {
        let _ = writeln!(stderr, "ERROR: seal-benchmark requires --benchmark");
        return EXIT_USAGE_ERROR;
    };

    match write_seal_file(&benchmark_path, output.as_deref()) {
        Ok((seal_path, digest)) => {
            let out = json!({
                "sealPath": seal_path.display().to_string(),
                "sha256": digest,
            });
            let rendered = serde_json::to_string_pretty(&out).unwrap_or_default();
            let _ = writeln!(stdout, "{rendered}");
            EXIT_OK
        }
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            EXIT_FAILED
        }
    }
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        let _ = writeln!(
            stderr,
            "Usage: af-skill-eval-loop <evaluate|hill-climb|verify-sealed|seal-benchmark|ablation|review-plan|review-score> [OPTIONS]"
        );
        return EXIT_USAGE_ERROR;
    };
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "review-plan" | "review-score" => super::review_ablation::run(cmd, rest, stdout, stderr),
        "ablation" => super::ablation::run(rest, stdout, stderr),
        "evaluate" => handle_evaluate(rest, stdout, stderr),
        "hill-climb" => handle_hill_climb(rest, stdout, stderr),
        "verify-sealed" => handle_verify_sealed(rest, stdout, stderr),
        "seal-benchmark" => handle_seal_benchmark(rest, stdout, stderr),
        "-h" | "--help" => {
            let _ = writeln!(
                stdout,
                "Usage: af-skill-eval-loop <evaluate|hill-climb|verify-sealed|seal-benchmark|ablation|review-plan|review-score> [OPTIONS]"
            );
            EXIT_OK
        }
        other => {
            let _ = writeln!(stderr, "ERROR: unknown subcommand '{other}'");
            EXIT_USAGE_ERROR
        }
    }
}
