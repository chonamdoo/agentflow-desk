#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_review_gate::attribute::{AttributeOptions, attribute_repo, is_class_b_disabled_from_env};
use af_review_gate::breaker::{
    BreakerEvent, BreakerGuards, BreakerState, evaluate_breaker, parse_breaker_events_json,
};
use af_review_gate::calibrate::{CalibrateOptions, calibrate_repo};
use af_review_gate::conform::{ConformGuards, check_trace_conformance_with_policy_rounds};
use af_review_gate::eligibility::{
    EligibilityGuards, EligibilityInput, HumanSlotEvidence, MergeEligibility, evaluate_eligibility,
    parse_principal,
};
use af_review_gate::eval::{
    DEFAULT_LIVE_BUDGET_CASES, EVAL_RECEIPT_SCHEMA, EVAL_SCORE_REPORT_SCHEMA, EvalCase,
    EvalCaseKind, EvalCassette, EvalError, EvalGuards, EvalReceipt, EvalScoreReport,
    LiveRunRequest, MAX_DEFECT_CASE_FINDINGS, check_eval_config_change, check_live_case_budget,
    compute_cases_bytes_seal, is_ci_env_blocking, is_safe_case_id, parse_eval_case_json,
    parse_eval_cassette_json, parse_eval_receipt_json, score_corpus, validate_iso_date,
    validate_live_run_request, verify_cases_manifest_sha256,
};
use af_review_gate::git_io::{
    LoadedBasePolicy, load_blob_bytes_at_ref, load_git_diff_and_paths, load_policy_from_base_blob,
    resolve_commit_sha, validate_relative_policy_path,
};
use af_review_gate::judge::{GateDecision, GateGuards, judge};
use af_review_gate::manifest::{
    HunkRange, MANIFEST_SCHEMA, ManifestBuildInput, ReviewManifest, build_manifest,
};
use af_review_gate::metrics::{compute_metrics, parse_metrics_input_json};
use af_review_gate::policy::{DEFAULT_POLICY_REL_PATH, GateMode};
use af_review_gate::rounds::{
    DEFAULT_REVIEW_ROUNDS, RoundStage, RoundState, validate_review_max_rounds,
};
use af_review_gate::sha256_hex;
use af_review_gate::shadow::{
    ShadowLinkOptions, ShadowRecordOptions, append_shadow_record_from_eligibility,
    link_shadow_ledger, parse_reviewers_csv, record_shadow_eval,
};
use af_review_gate::submission::{
    ReviewSubmission, ReviewerRef, Verdict, parse_submission_json, text_fallback,
};
use af_review_gate::tier::{TierGuards, apply_raise, classify_tier_with_policy_sha};

mod outer_loop;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        print_usage();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "manifest" => cmd_manifest(&args[1..]),
        "judge" => cmd_judge(&args[1..]),
        "tier" => cmd_tier(&args[1..]),
        "eligibility" => cmd_eligibility(&args[1..]),
        "metrics" => cmd_metrics(&args[1..]),
        "breaker" => cmd_breaker(&args[1..]),
        "conform" => cmd_conform(&args[1..]),
        "eval" => cmd_eval(&args[1..]),
        "outer-loop" => outer_loop::run(&args[1..]),
        "attribute" => cmd_attribute(&args[1..]),
        "calibrate" => cmd_calibrate(&args[1..]),
        "shadow-record" => cmd_shadow_record(&args[1..]),
        "shadow-link" => cmd_shadow_link(&args[1..]),
        other => {
            eprintln!("af-review-gate: unknown subcommand '{other}'");
            print_usage();
            ExitCode::from(2)
        }
    }
}

fn cmd_manifest(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut base_ref: Option<String> = None;
    let mut head_ref = "HEAD".to_string();
    let mut range_base_ref: Option<String> = None;
    let mut round = 1u8;
    let mut policy_rel_path = DEFAULT_POLICY_REL_PATH.to_string();
    let mut max_diff_bytes: Option<usize> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate manifest: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate manifest: --base requires a git ref");
                    return ExitCode::from(2);
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate manifest: --head requires a git ref");
                    return ExitCode::from(2);
                };
                head_ref = val.clone();
                i += 2;
            }
            "--range-base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate manifest: --range-base requires a git ref");
                    return ExitCode::from(2);
                };
                range_base_ref = Some(val.clone());
                i += 2;
            }
            "--round" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate manifest: --round requires an integer >= 1");
                    return ExitCode::from(2);
                };
                round = match val.parse::<u8>() {
                    Ok(n) if n >= 1 => n,
                    _ => {
                        eprintln!("af-review-gate manifest: invalid --round '{val}'");
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--policy-path" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate manifest: --policy-path requires a repo-relative path"
                    );
                    return ExitCode::from(2);
                };
                policy_rel_path = val.clone();
                i += 2;
            }
            "--max-diff-bytes" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate manifest: --max-diff-bytes requires an integer");
                    return ExitCode::from(2);
                };
                max_diff_bytes = match val.parse::<usize>() {
                    Ok(n) if n > 0 => Some(n),
                    _ => {
                        eprintln!("af-review-gate manifest: invalid --max-diff-bytes '{val}'");
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate manifest: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate manifest: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(base_ref) = base_ref else {
        eprintln!("af-review-gate manifest: --base is required");
        return ExitCode::from(2);
    };

    let base_sha = match resolve_commit_sha(&repo_root, &base_ref) {
        Ok(sha) => sha,
        Err(err) => {
            eprintln!("af-review-gate manifest: {err}");
            return ExitCode::from(2);
        }
    };
    let head_sha = match resolve_commit_sha(&repo_root, &head_ref) {
        Ok(sha) => sha,
        Err(err) => {
            eprintln!("af-review-gate manifest: {err}");
            return ExitCode::from(2);
        }
    };
    let range_base_sha = match range_base_ref {
        Some(ref r) => match resolve_commit_sha(&repo_root, r) {
            Ok(sha) => sha,
            Err(err) => {
                eprintln!("af-review-gate manifest: {err}");
                return ExitCode::from(2);
            }
        },
        None => base_sha.clone(),
    };
    let loaded_policy = match load_policy_from_base_blob(&repo_root, &base_sha, &policy_rel_path) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("af-review-gate manifest: {err}");
            return ExitCode::from(2);
        }
    };
    let loaded_diff = match load_git_diff_and_paths(
        &repo_root,
        &base_sha,
        &range_base_sha,
        &head_sha,
        max_diff_bytes,
    ) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("af-review-gate manifest: {err}");
            return ExitCode::from(2);
        }
    };

    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: &base_sha,
        head_sha: &head_sha,
        range_base_sha: &range_base_sha,
        round,
        diff_text: &loaded_diff.diff_text,
        expected_paths: Some(&loaded_diff.expected_paths),
        diff_truncated: loaded_diff.truncated,
        policy: &loaded_policy.policy,
        policy_sha256: Some(&loaded_policy.policy_sha256),
    });

    write_json_output(&manifest, out_path.as_ref())
}

fn cmd_judge(args: &[String]) -> ExitCode {
    let mut manifest_path: Option<PathBuf> = None;
    let mut submission_path: Option<PathBuf> = None;
    let mut submission_format = "json".to_string();
    let mut round_state_path: Option<PathBuf> = None;
    let mut max_rounds_override: Option<u8> = None;
    let mut provider = "local-reviewer".to_string();
    let mut model = "unknown".to_string();
    let mut session = "cli".to_string();
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--manifest" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --manifest requires a path");
                    return ExitCode::from(2);
                };
                manifest_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--submission" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --submission requires a path");
                    return ExitCode::from(2);
                };
                submission_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--submission-format" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate judge: --submission-format requires json or review-md"
                    );
                    return ExitCode::from(2);
                };
                submission_format = val.clone();
                i += 2;
            }
            "--round-state" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --round-state requires a path");
                    return ExitCode::from(2);
                };
                round_state_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--max-rounds" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --max-rounds requires an integer 1..=3");
                    return ExitCode::from(2);
                };
                match parse_max_rounds_arg(val, "judge") {
                    Ok(cap) => max_rounds_override = Some(cap),
                    Err(code) => return code,
                }
                i += 2;
            }
            "--provider" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --provider requires a value");
                    return ExitCode::from(2);
                };
                provider = val.clone();
                i += 2;
            }
            "--model" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --model requires a value");
                    return ExitCode::from(2);
                };
                model = val.clone();
                i += 2;
            }
            "--session" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --session requires a value");
                    return ExitCode::from(2);
                };
                session = val.clone();
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate judge: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate judge: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(manifest_path) = manifest_path else {
        eprintln!("af-review-gate judge: --manifest is required");
        return ExitCode::from(2);
    };
    let Some(submission_path) = submission_path else {
        eprintln!("af-review-gate judge: --submission is required");
        return ExitCode::from(2);
    };

    let manifest = match read_manifest_file(&manifest_path, "judge") {
        Ok(m) => m,
        Err(code) => return code,
    };

    let round_state = match load_round_state(
        round_state_path.as_deref(),
        max_rounds_override,
        &manifest,
        "judge",
    ) {
        Ok(st) => st,
        Err(code) => return code,
    };

    let submission = match load_submission_file(
        &submission_path,
        &submission_format,
        ReviewerRef {
            provider,
            model,
            session,
        },
        &manifest,
        "judge",
    ) {
        Ok(s) => s,
        Err(code) => return code,
    };

    let report = judge(&manifest, &submission, &round_state, &GateGuards::default());
    let write_code = write_json_output(&report, out_path.as_ref());
    if write_code != ExitCode::SUCCESS {
        return write_code;
    }

    match report.decision {
        GateDecision::Accept => ExitCode::SUCCESS,
        GateDecision::Reject => ExitCode::from(1),
        GateDecision::NeedsHuman => ExitCode::from(3),
    }
}

fn cmd_tier(args: &[String]) -> ExitCode {
    let mut manifest_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut base_ref: Option<String> = None;
    let mut submission_path: Option<PathBuf> = None;
    let mut submission_format = "json".to_string();
    let mut provider = "local-reviewer".to_string();
    let mut model = "unknown".to_string();
    let mut session = "cli".to_string();
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--manifest" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --manifest requires a path");
                    return ExitCode::from(2);
                };
                manifest_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = Some(PathBuf::from(val));
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --base requires a git ref");
                    return ExitCode::from(2);
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--submission" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --submission requires a path");
                    return ExitCode::from(2);
                };
                submission_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--submission-format" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate tier: --submission-format requires json or review-md"
                    );
                    return ExitCode::from(2);
                };
                submission_format = val.clone();
                i += 2;
            }
            "--provider" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --provider requires a value");
                    return ExitCode::from(2);
                };
                provider = val.clone();
                i += 2;
            }
            "--model" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --model requires a value");
                    return ExitCode::from(2);
                };
                model = val.clone();
                i += 2;
            }
            "--session" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --session requires a value");
                    return ExitCode::from(2);
                };
                session = val.clone();
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate tier: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate tier: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(manifest_path) = manifest_path else {
        eprintln!("af-review-gate tier: --manifest is required");
        return ExitCode::from(2);
    };
    let Some(repo_root) = repo_root else {
        eprintln!("af-review-gate tier: --repo-root is required");
        return ExitCode::from(2);
    };

    let manifest = match read_manifest_file(&manifest_path, "tier") {
        Ok(m) => m,
        Err(code) => return code,
    };

    let loaded_policy = match verify_manifest_and_load_base_policy(
        &repo_root,
        &manifest,
        base_ref.as_deref(),
        "tier",
    ) {
        Ok(p) => p,
        Err(code) => return code,
    };

    let escalate = if let Some(sub_path) = submission_path {
        let sub = match load_submission_file(
            &sub_path,
            &submission_format,
            ReviewerRef {
                provider,
                model,
                session,
            },
            &manifest,
            "tier",
        ) {
            Ok(s) => s,
            Err(code) => return code,
        };
        if sub.head_sha != manifest.head_sha {
            eprintln!(
                "af-review-gate tier: submission head_sha ({}) does not match manifest head_sha ({})",
                sub.head_sha, manifest.head_sha
            );
            return ExitCode::from(2);
        }
        sub.escalate
    } else {
        None
    };

    let outcome = apply_raise(
        classify_tier_with_policy_sha(
            &manifest,
            &loaded_policy.policy,
            &loaded_policy.policy_sha256,
        ),
        escalate.as_ref(),
        &TierGuards::default(),
    );
    write_json_output(&outcome, out_path.as_ref())
}

fn cmd_eligibility(args: &[String]) -> ExitCode {
    let mut manifest_path: Option<PathBuf> = None;
    let mut submission_path: Option<PathBuf> = None;
    let mut submission_format = "json".to_string();
    let mut round_state_path: Option<PathBuf> = None;
    let mut max_rounds_override: Option<u8> = None;
    let mut provider = "local-reviewer".to_string();
    let mut model = "unknown".to_string();
    let mut session = "cli".to_string();
    let mut current_head_ref: Option<String> = None;
    let mut requested_by_raw: Option<String> = None;
    let mut human_slot_principal_raw: Option<String> = None;
    let mut human_slot_record_ref: Option<String> = None;
    let mut human_slot_head_ref: Option<String> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut base_ref: Option<String> = None;
    let mut breaker_open = false;
    let mut breaker_events_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut shadow_ledger_path: Option<PathBuf> = None;
    let mut reviewers_csv: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--manifest" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --manifest requires a path");
                    return ExitCode::from(2);
                };
                manifest_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--submission" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --submission requires a path");
                    return ExitCode::from(2);
                };
                submission_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--submission-format" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate eligibility: --submission-format requires json or review-md"
                    );
                    return ExitCode::from(2);
                };
                submission_format = val.clone();
                i += 2;
            }
            "--round-state" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --round-state requires a path");
                    return ExitCode::from(2);
                };
                round_state_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--max-rounds" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --max-rounds requires an integer 1..=3");
                    return ExitCode::from(2);
                };
                match parse_max_rounds_arg(val, "eligibility") {
                    Ok(cap) => max_rounds_override = Some(cap),
                    Err(code) => return code,
                }
                i += 2;
            }
            "--provider" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --provider requires a value");
                    return ExitCode::from(2);
                };
                provider = val.clone();
                i += 2;
            }
            "--model" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --model requires a value");
                    return ExitCode::from(2);
                };
                model = val.clone();
                i += 2;
            }
            "--session" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --session requires a value");
                    return ExitCode::from(2);
                };
                session = val.clone();
                i += 2;
            }
            "--current-head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --current-head requires a git ref");
                    return ExitCode::from(2);
                };
                current_head_ref = Some(val.clone());
                i += 2;
            }
            "--requested-by" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --requested-by requires a principal");
                    return ExitCode::from(2);
                };
                requested_by_raw = Some(val.clone());
                i += 2;
            }
            "--human-slot-principal" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate eligibility: --human-slot-principal requires a principal"
                    );
                    return ExitCode::from(2);
                };
                human_slot_principal_raw = Some(val.clone());
                i += 2;
            }
            "--human-slot-record-ref" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate eligibility: --human-slot-record-ref requires a ledger record ref"
                    );
                    return ExitCode::from(2);
                };
                human_slot_record_ref = Some(val.clone());
                i += 2;
            }
            "--human-slot-head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --human-slot-head requires a git ref");
                    return ExitCode::from(2);
                };
                human_slot_head_ref = Some(val.clone());
                i += 2;
            }
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = Some(PathBuf::from(val));
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --base requires a git ref");
                    return ExitCode::from(2);
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--breaker-open" => {
                breaker_open = true;
                i += 1;
            }
            "--breaker-events" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --breaker-events requires a path");
                    return ExitCode::from(2);
                };
                breaker_events_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--shadow-ledger" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --shadow-ledger requires a path");
                    return ExitCode::from(2);
                };
                shadow_ledger_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--reviewers" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eligibility: --reviewers requires a csv value");
                    return ExitCode::from(2);
                };
                reviewers_csv = Some(val.clone());
                i += 2;
            }
            other => {
                eprintln!("af-review-gate eligibility: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(manifest_path) = manifest_path else {
        eprintln!("af-review-gate eligibility: --manifest is required");
        return ExitCode::from(2);
    };
    let Some(submission_path) = submission_path else {
        eprintln!("af-review-gate eligibility: --submission is required");
        return ExitCode::from(2);
    };
    let Some(repo_root) = repo_root else {
        eprintln!("af-review-gate eligibility: --repo-root is required");
        return ExitCode::from(2);
    };
    let Some(current_head_ref) = current_head_ref else {
        eprintln!("af-review-gate eligibility: --current-head is required");
        return ExitCode::from(2);
    };
    let Some(requested_by_raw) = requested_by_raw else {
        eprintln!("af-review-gate eligibility: --requested-by is required");
        return ExitCode::from(2);
    };

    let requested_by = match parse_principal(&requested_by_raw) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("af-review-gate eligibility: {err}");
            return ExitCode::from(2);
        }
    };

    let current_head_sha = match resolve_commit_sha(&repo_root, &current_head_ref) {
        Ok(sha) => sha,
        Err(err) => {
            eprintln!("af-review-gate eligibility: failed to resolve --current-head: {err}");
            return ExitCode::from(2);
        }
    };

    let human_slot_evidence = match (
        human_slot_principal_raw,
        human_slot_record_ref,
        human_slot_head_ref,
    ) {
        (None, None, None) => None,
        (Some(p_raw), Some(record_ref), Some(head_ref)) => {
            let principal = match parse_principal(&p_raw) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("af-review-gate eligibility: {err}");
                    return ExitCode::from(2);
                }
            };
            let head_sha = match resolve_commit_sha(&repo_root, &head_ref) {
                Ok(sha) => sha,
                Err(err) => {
                    eprintln!(
                        "af-review-gate eligibility: failed to resolve --human-slot-head: {err}"
                    );
                    return ExitCode::from(2);
                }
            };
            Some(HumanSlotEvidence {
                principal,
                record_ref,
                head_sha,
            })
        }
        _ => {
            eprintln!(
                "af-review-gate eligibility: --human-slot-principal, --human-slot-record-ref, and --human-slot-head must all be provided together"
            );
            return ExitCode::from(2);
        }
    };

    let manifest = match read_manifest_file(&manifest_path, "eligibility") {
        Ok(m) => m,
        Err(code) => return code,
    };

    let loaded_policy = match verify_manifest_and_load_base_policy(
        &repo_root,
        &manifest,
        base_ref.as_deref(),
        "eligibility",
    ) {
        Ok(p) => p,
        Err(code) => return code,
    };

    let round_state = match load_round_state(
        round_state_path.as_deref(),
        max_rounds_override,
        &manifest,
        "eligibility",
    ) {
        Ok(st) => st,
        Err(code) => return code,
    };

    let submission = match load_submission_file(
        &submission_path,
        &submission_format,
        ReviewerRef {
            provider,
            model,
            session,
        },
        &manifest,
        "eligibility",
    ) {
        Ok(s) => s,
        Err(code) => return code,
    };

    let gate_report = judge(&manifest, &submission, &round_state, &GateGuards::default());
    let tier_outcome = apply_raise(
        classify_tier_with_policy_sha(
            &manifest,
            &loaded_policy.policy,
            &loaded_policy.policy_sha256,
        ),
        submission.escalate.as_ref(),
        &TierGuards::default(),
    );

    let mut effective_breaker_open = breaker_open;
    let mut breaker_causes = Vec::new();
    let mut breaker_inputs_sha256 = None;
    let mut breaker_trip_id = None;
    if let Some(events_path) = breaker_events_path.as_ref() {
        let events = match read_breaker_events_file(events_path, "eligibility") {
            Ok(ev) => ev,
            Err(code) => return code,
        };
        let breaker_report = evaluate_breaker(
            &events,
            &loaded_policy.policy.breaker,
            loaded_policy.policy.breaker_ack.as_deref(),
            &BreakerGuards::default(),
        );
        breaker_inputs_sha256 = Some(breaker_report.inputs_sha256.clone());
        breaker_trip_id = breaker_report.trip_id.clone();
        if breaker_report.is_open() {
            effective_breaker_open = true;
            breaker_causes = breaker_report.cause_summaries();
        } else if breaker_open {
            breaker_causes.push("CLI: explicit --breaker-open".to_string());
        }
    } else if breaker_open {
        breaker_causes.push("CLI: explicit --breaker-open".to_string());
    } else {
        effective_breaker_open = true;
        breaker_causes.push("R21: --breaker-events not supplied (fail-closed)".to_string());
    }

    let input = EligibilityInput {
        manifest_sha256: manifest.canonical_sha256(),
        manifest_policy_sha256: manifest.policy_sha256.clone(),
        manifest_head_sha: manifest.head_sha.clone(),
        current_head_sha,
        tier_outcome,
        requested_by,
        human_slot_evidence,
        gate_report,
        breaker_open: effective_breaker_open,
        breaker_causes,
        breaker_inputs_sha256,
        breaker_trip_id,
        allow_standard_human_requested: false,
        trusted_requesters: loaded_policy.policy.trusted_requesters.clone(),
    };

    let eligibility_report = evaluate_eligibility(&input, &EligibilityGuards::default());
    match loaded_policy.policy.mode {
        GateMode::Shadow => {
            if let Some(ledger_path) = shadow_ledger_path.as_ref()
                && !is_class_b_disabled_from_env()
            {
                let reviewers = match reviewers_csv.as_deref() {
                    Some(csv) => parse_reviewers_csv(csv),
                    None => vec![submission.reviewer.provider.clone()],
                };
                if let Err(err) = append_shadow_record_from_eligibility(
                    &repo_root,
                    &manifest,
                    &loaded_policy,
                    &eligibility_report,
                    &reviewers,
                    ledger_path,
                ) {
                    eprintln!(
                        "af-review-gate eligibility: warning: failed to record shadow ledger (non-fatal): {err}"
                    );
                }
            }
        }
        GateMode::Enforce => {}
    }
    let write_code = write_json_output(&eligibility_report, out_path.as_ref());
    if write_code != ExitCode::SUCCESS {
        return write_code;
    }

    match eligibility_report.eligibility {
        MergeEligibility::Auto => ExitCode::SUCCESS,
        MergeEligibility::HumanOnly => ExitCode::from(3),
    }
}

fn cmd_metrics(args: &[String]) -> ExitCode {
    let mut input_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--input" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate metrics: --input requires a path");
                    return ExitCode::from(2);
                };
                input_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate metrics: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate metrics: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(input_path) = input_path else {
        eprintln!("af-review-gate metrics: --input is required");
        return ExitCode::from(2);
    };

    let raw = match fs::read_to_string(&input_path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!(
                "af-review-gate metrics: failed to read input {}: {err}",
                input_path.display()
            );
            return ExitCode::from(2);
        }
    };

    let input = match parse_metrics_input_json(&raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("af-review-gate metrics: {err}");
            return ExitCode::from(2);
        }
    };

    let report = compute_metrics(&input);
    write_json_output(&report, out_path.as_ref())
}

fn cmd_breaker(args: &[String]) -> ExitCode {
    let mut events_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut base_ref: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--events" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate breaker: --events requires a path");
                    return ExitCode::from(2);
                };
                events_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate breaker: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = Some(PathBuf::from(val));
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate breaker: --base requires a git ref");
                    return ExitCode::from(2);
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate breaker: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate breaker: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(events_path) = events_path else {
        eprintln!("af-review-gate breaker: --events is required");
        return ExitCode::from(2);
    };
    let Some(repo_root) = repo_root else {
        eprintln!("af-review-gate breaker: --repo-root is required");
        return ExitCode::from(2);
    };
    let Some(base_ref) = base_ref else {
        eprintln!("af-review-gate breaker: --base is required");
        return ExitCode::from(2);
    };

    let base_sha = match resolve_commit_sha(&repo_root, &base_ref) {
        Ok(sha) => sha,
        Err(err) => {
            eprintln!("af-review-gate breaker: {err}");
            return ExitCode::from(2);
        }
    };
    let loaded = match load_policy_from_base_blob(&repo_root, &base_sha, DEFAULT_POLICY_REL_PATH) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("af-review-gate breaker: {err}");
            return ExitCode::from(2);
        }
    };

    let events = match read_breaker_events_file(&events_path, "breaker") {
        Ok(ev) => ev,
        Err(code) => return code,
    };

    let report = evaluate_breaker(
        &events,
        &loaded.policy.breaker,
        loaded.policy.breaker_ack.as_deref(),
        &BreakerGuards::default(),
    );
    let write_code = write_json_output(&report, out_path.as_ref());
    if write_code != ExitCode::SUCCESS {
        return write_code;
    }

    match report.state {
        BreakerState::Closed => ExitCode::SUCCESS,
        BreakerState::Open => ExitCode::from(3),
    }
}

fn cmd_conform(args: &[String]) -> ExitCode {
    let mut trace_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut base_ref: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut max_rounds = DEFAULT_REVIEW_ROUNDS;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--trace" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate conform: --trace requires a path");
                    return ExitCode::from(2);
                };
                trace_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate conform: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = Some(PathBuf::from(val));
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate conform: --base requires a git ref");
                    return ExitCode::from(2);
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate conform: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--max-rounds" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate conform: --max-rounds requires an integer 1..=3");
                    return ExitCode::from(2);
                };
                match parse_max_rounds_arg(val, "conform") {
                    Ok(cap) => max_rounds = cap,
                    Err(code) => return code,
                }
                i += 2;
            }
            other => {
                eprintln!("af-review-gate conform: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(trace_path) = trace_path else {
        eprintln!("af-review-gate conform: --trace is required");
        return ExitCode::from(2);
    };

    let loaded_policy = match (repo_root.as_ref(), base_ref.as_deref()) {
        (Some(root), Some(base)) => {
            let base_sha = match resolve_commit_sha(root, base) {
                Ok(sha) => sha,
                Err(err) => {
                    eprintln!("af-review-gate conform: {err}");
                    return ExitCode::from(2);
                }
            };
            match load_policy_from_base_blob(root, &base_sha, DEFAULT_POLICY_REL_PATH) {
                Ok(loaded) => Some(loaded),
                Err(err) => {
                    eprintln!("af-review-gate conform: {err}");
                    return ExitCode::from(2);
                }
            }
        }
        (None, None) => None,
        _ => {
            eprintln!("af-review-gate conform: --repo-root and --base must be provided together");
            return ExitCode::from(2);
        }
    };

    let raw_trace = match fs::read_to_string(&trace_path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!(
                "af-review-gate conform: failed to read trace {}: {err}",
                trace_path.display()
            );
            return ExitCode::from(2);
        }
    };

    let thresholds = loaded_policy.as_ref().map(|p| &p.policy.breaker);
    let policy_ack = loaded_policy
        .as_ref()
        .and_then(|p| p.policy.breaker_ack.as_deref());
    let report = check_trace_conformance_with_policy_rounds(
        &raw_trace,
        thresholds,
        policy_ack,
        &ConformGuards::default(),
        max_rounds,
    );
    let write_code = write_json_output(&report, out_path.as_ref());
    if write_code != ExitCode::SUCCESS {
        return write_code;
    }

    if report.parse_errors > 0 {
        ExitCode::from(2)
    } else if !report.valid {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn cmd_eval(args: &[String]) -> ExitCode {
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("af-review-gate eval: subcommand required (score, check, or run)");
        return ExitCode::from(2);
    };
    match sub {
        "score" => cmd_eval_score(&args[1..]),
        "check" => cmd_eval_check(&args[1..]),
        "run" => cmd_eval_run(&args[1..]),
        other => {
            eprintln!("af-review-gate eval: unknown subcommand '{other}'");
            ExitCode::from(2)
        }
    }
}

fn cmd_eval_score(args: &[String]) -> ExitCode {
    let mut cases_dir: Option<PathBuf> = None;
    let mut cassettes_dir: Option<PathBuf> = None;
    let mut seal_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--cases-dir" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval score: --cases-dir requires a path");
                    return ExitCode::from(2);
                };
                cases_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--cassettes-dir" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval score: --cassettes-dir requires a path");
                    return ExitCode::from(2);
                };
                cassettes_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--seal" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval score: --seal requires a path");
                    return ExitCode::from(2);
                };
                seal_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval score: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate eval score: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(cases_dir) = cases_dir else {
        eprintln!("af-review-gate eval score: --cases-dir is required");
        return ExitCode::from(2);
    };
    let Some(cassettes_dir) = cassettes_dir else {
        eprintln!("af-review-gate eval score: --cassettes-dir is required");
        return ExitCode::from(2);
    };

    let (cases_with_paths, cases_sha256) =
        match load_and_verify_cases_dir(&cases_dir, seal_path.as_deref(), "eval score") {
            Ok(loaded) => loaded,
            Err(code) => return code,
        };

    let cassettes = match load_cassettes_dir(&cassettes_dir, "eval score") {
        Ok(loaded) => loaded,
        Err(code) => return code,
    };

    let cases: Vec<EvalCase> = cases_with_paths.into_iter().map(|(_, c)| c).collect();
    let (results, score) = match score_corpus(&cases, &cassettes, None, &EvalGuards::default()) {
        Ok(scored) => scored,
        Err(err) => {
            eprintln!("af-review-gate eval score: {err}");
            return ExitCode::from(2);
        }
    };

    let report = EvalScoreReport {
        schema: EVAL_SCORE_REPORT_SCHEMA.to_string(),
        cases_sha256,
        results,
        score,
    };
    let noise_capped: Vec<&str> = report
        .results
        .iter()
        .filter(|r| r.noise_cap_exceeded)
        .map(|r| r.case_id.as_str())
        .collect();
    let write_code = write_json_output(&report, out_path.as_ref());
    if write_code != ExitCode::SUCCESS {
        return write_code;
    }
    if !noise_capped.is_empty() {
        eprintln!(
            "af-review-gate eval score: defect noise cap ({MAX_DEFECT_CASE_FINDINGS}) exceeded on case(s): {}",
            noise_capped.join(", ")
        );
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn cmd_eval_check(args: &[String]) -> ExitCode {
    let mut repo_root: Option<PathBuf> = None;
    let mut base_ref: Option<String> = None;
    let mut head_ref: Option<String> = None;
    let mut config_path: Option<String> = None;
    let mut cases_dir: Option<PathBuf> = None;
    let mut seal_path: Option<PathBuf> = None;
    let mut receipts_dir: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval check: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = Some(PathBuf::from(val));
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval check: --base requires a git ref");
                    return ExitCode::from(2);
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval check: --head requires a git ref");
                    return ExitCode::from(2);
                };
                head_ref = Some(val.clone());
                i += 2;
            }
            "--config-path" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate eval check: --config-path requires a repo-relative path"
                    );
                    return ExitCode::from(2);
                };
                config_path = Some(val.clone());
                i += 2;
            }
            "--cases-dir" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval check: --cases-dir requires a path");
                    return ExitCode::from(2);
                };
                cases_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--seal" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval check: --seal requires a path");
                    return ExitCode::from(2);
                };
                seal_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--receipts-dir" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate eval check: --receipts-dir requires a repo-relative path"
                    );
                    return ExitCode::from(2);
                };
                receipts_dir = Some(val.clone());
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval check: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate eval check: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(repo_root) = repo_root else {
        eprintln!("af-review-gate eval check: --repo-root is required");
        return ExitCode::from(2);
    };
    let Some(base_ref) = base_ref else {
        eprintln!("af-review-gate eval check: --base is required");
        return ExitCode::from(2);
    };
    let Some(config_path) = config_path else {
        eprintln!("af-review-gate eval check: --config-path is required");
        return ExitCode::from(2);
    };
    let Some(cases_dir) = cases_dir else {
        eprintln!("af-review-gate eval check: --cases-dir is required");
        return ExitCode::from(2);
    };
    let Some(receipts_dir) = receipts_dir else {
        eprintln!("af-review-gate eval check: --receipts-dir is required");
        return ExitCode::from(2);
    };

    let clean_config_rel = match validate_relative_policy_path(&config_path) {
        Ok(rel) => rel,
        Err(err) => {
            eprintln!("af-review-gate eval check: {err}");
            return ExitCode::from(2);
        }
    };
    let clean_receipts_rel = match validate_relative_policy_path(&receipts_dir) {
        Ok(rel) => rel,
        Err(err) => {
            eprintln!("af-review-gate eval check: {err}");
            return ExitCode::from(2);
        }
    };

    let base_bytes = match load_blob_bytes_at_ref(&repo_root, &base_ref, &clean_config_rel) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            eprintln!(
                "af-review-gate eval check: config path '{clean_config_rel}' not found at base '{base_ref}'"
            );
            return ExitCode::from(2);
        }
        Err(err) => {
            eprintln!("af-review-gate eval check: {err}");
            return ExitCode::from(2);
        }
    };
    let base_config_sha = sha256_hex(&base_bytes);

    let head_bytes = if let Some(ref href) = head_ref {
        match load_blob_bytes_at_ref(&repo_root, href, &clean_config_rel) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                eprintln!(
                    "af-review-gate eval check: config path '{clean_config_rel}' not found at head '{href}'"
                );
                return ExitCode::from(2);
            }
            Err(err) => {
                eprintln!("af-review-gate eval check: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        let candidate_path = repo_root.join(&clean_config_rel);
        match read_contained_regular_file(&repo_root, &candidate_path) {
            Ok(bytes) => bytes,
            Err(err) => {
                eprintln!("af-review-gate eval check: {err}");
                return ExitCode::from(2);
            }
        }
    };
    let head_config_sha = sha256_hex(&head_bytes);

    if base_config_sha == head_config_sha {
        let result = check_eval_config_change(
            &base_config_sha,
            &head_config_sha,
            None,
            None,
            "",
            None,
            &EvalGuards::default(),
        );
        let write_code = write_json_output(&result, out_path.as_ref());
        if write_code != ExitCode::SUCCESS {
            return write_code;
        }
        return ExitCode::SUCCESS;
    }

    let (cases_with_paths, cases_sha256) =
        match load_and_verify_cases_dir(&cases_dir, seal_path.as_deref(), "eval check") {
            Ok(loaded) => loaded,
            Err(code) => return code,
        };
    let expected_case_ids: BTreeSet<String> = cases_with_paths
        .into_iter()
        .map(|(_, case)| case.id)
        .collect();

    let base_receipt_rel = format!("{clean_receipts_rel}/{base_config_sha}.json");
    let baseline_receipt =
        match read_optional_blob_receipt(&repo_root, &base_ref, &base_receipt_rel, "baseline") {
            Ok(rec) => rec,
            Err(code) => return code,
        };

    let head_receipt_rel = format!("{clean_receipts_rel}/{head_config_sha}.json");
    let candidate_receipt = if let Some(ref href) = head_ref {
        match read_optional_blob_receipt(&repo_root, href, &head_receipt_rel, "candidate") {
            Ok(rec) => rec,
            Err(code) => return code,
        }
    } else {
        match read_optional_contained_receipt(
            &repo_root,
            &repo_root.join(&head_receipt_rel),
            "candidate",
        ) {
            Ok(rec) => rec,
            Err(code) => return code,
        }
    };

    let result = check_eval_config_change(
        &base_config_sha,
        &head_config_sha,
        baseline_receipt.as_ref(),
        candidate_receipt.as_ref(),
        &cases_sha256,
        Some(&expected_case_ids),
        &EvalGuards::default(),
    );
    let write_code = write_json_output(&result, out_path.as_ref());
    if write_code != ExitCode::SUCCESS {
        return write_code;
    }

    if result.passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn read_optional_blob_receipt(
    repo_root: &Path,
    git_ref: &str,
    rel_path: &str,
    label: &str,
) -> Result<Option<EvalReceipt>, ExitCode> {
    match load_blob_bytes_at_ref(repo_root, git_ref, rel_path) {
        Ok(Some(bytes)) => {
            let raw = String::from_utf8(bytes).map_err(|err| {
                eprintln!(
                    "af-review-gate eval check: {label} receipt {rel_path} at '{git_ref}' is not valid UTF-8: {err}"
                );
                ExitCode::from(2)
            })?;
            parse_eval_receipt_json(&raw).map(Some).map_err(|err| {
                eprintln!("af-review-gate eval check: {label} {err}");
                ExitCode::from(2)
            })
        }
        Ok(None) => Ok(None),
        Err(err) => {
            eprintln!(
                "af-review-gate eval check: failed to load {label} receipt from '{git_ref}': {err}"
            );
            Err(ExitCode::from(2))
        }
    }
}

fn read_optional_contained_receipt(
    repo_root: &Path,
    path: &Path,
    label: &str,
) -> Result<Option<EvalReceipt>, ExitCode> {
    if let Err(err) = fs::symlink_metadata(path) {
        if err.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        eprintln!(
            "af-review-gate eval check: failed to stat {label} receipt {}: {err}",
            path.display()
        );
        return Err(ExitCode::from(2));
    }
    let bytes = read_contained_regular_file(repo_root, path).map_err(|err| {
        eprintln!("af-review-gate eval check: {label} receipt: {err}");
        ExitCode::from(2)
    })?;
    let raw = String::from_utf8(bytes).map_err(|err| {
        eprintln!(
            "af-review-gate eval check: {label} receipt {} is not valid UTF-8: {err}",
            path.display()
        );
        ExitCode::from(2)
    })?;
    parse_eval_receipt_json(&raw).map(Some).map_err(|err| {
        eprintln!("af-review-gate eval check: {label} {err}");
        ExitCode::from(2)
    })
}

fn cmd_eval_run(args: &[String]) -> ExitCode {
    let mut live = false;
    let mut config_path: Option<PathBuf> = None;
    let mut cases_dir: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut seal_path: Option<PathBuf> = None;
    let mut budget = DEFAULT_LIVE_BUDGET_CASES;
    let mut runner_cmd: Option<PathBuf> = None;
    let mut cassettes_out: Option<PathBuf> = None;
    let mut run_date: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--live" => {
                live = true;
                i += 1;
            }
            "--config" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --config requires a path");
                    return ExitCode::from(2);
                };
                config_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--cases-dir" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --cases-dir requires a path");
                    return ExitCode::from(2);
                };
                cases_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = Some(PathBuf::from(val));
                i += 2;
            }
            "--seal" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --seal requires a path");
                    return ExitCode::from(2);
                };
                seal_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--budget" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --budget requires an integer");
                    return ExitCode::from(2);
                };
                budget = match val.parse::<u32>() {
                    Ok(n) => n,
                    Err(_) => {
                        eprintln!("af-review-gate eval run: invalid --budget '{val}'");
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--runner-cmd" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --runner-cmd requires a binary path");
                    return ExitCode::from(2);
                };
                runner_cmd = Some(PathBuf::from(val));
                i += 2;
            }
            "--cassettes-out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --cassettes-out requires a directory");
                    return ExitCode::from(2);
                };
                cassettes_out = Some(PathBuf::from(val));
                i += 2;
            }
            "--run-date" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --run-date requires a YYYY-MM-DD value");
                    return ExitCode::from(2);
                };
                run_date = Some(val.clone());
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate eval run: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate eval run: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    if !live {
        eprintln!("af-review-gate eval run: --live is required");
        return ExitCode::from(2);
    }

    let ci_env_blocks = is_ci_env_blocking(env::var_os("CI").as_deref());
    let guards = EvalGuards::default();
    if ci_env_blocks {
        eprintln!("af-review-gate eval run: {}", EvalError::LiveRunBlockedInCi);
        return ExitCode::from(2);
    }

    let Some(config_path) = config_path else {
        eprintln!("af-review-gate eval run: --config is required");
        return ExitCode::from(2);
    };
    let Some(run_date) = run_date else {
        eprintln!("af-review-gate eval run: --run-date YYYY-MM-DD is required");
        return ExitCode::from(2);
    };
    if let Err(err) = validate_iso_date(&run_date) {
        eprintln!("af-review-gate eval run: {err}");
        return ExitCode::from(2);
    }

    let Some(runner_cmd) = runner_cmd else {
        eprintln!(
            "af-review-gate eval run: {}",
            EvalError::MissingRunnerCommand
        );
        return ExitCode::from(2);
    };
    if runner_cmd.as_os_str().is_empty()
        || !fs::metadata(&runner_cmd).is_ok_and(|meta| meta.is_file())
    {
        eprintln!(
            "af-review-gate eval run: --runner-cmd '{}' must be an existing file",
            runner_cmd.display()
        );
        return ExitCode::from(2);
    }
    let Some(cases_dir) = cases_dir else {
        eprintln!("af-review-gate eval run: --cases-dir is required");
        return ExitCode::from(2);
    };

    let config_bytes = match fs::read(&config_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!(
                "af-review-gate eval run: failed to read config {}: {err}",
                config_path.display()
            );
            return ExitCode::from(2);
        }
    };
    let config_sha256 = sha256_hex(&config_bytes);

    let (mut cases_with_paths, cases_sha256) =
        match load_and_verify_cases_dir(&cases_dir, seal_path.as_deref(), "eval run") {
            Ok(loaded) => loaded,
            Err(code) => return code,
        };
    cases_with_paths.sort_by(|a, b| a.1.id.cmp(&b.1.id));

    let total_cases = u32::try_from(cases_with_paths.len()).unwrap_or(u32::MAX);
    let req = LiveRunRequest {
        ci_env_blocks,
        budget_cases: budget,
        total_cases,
        has_runner_cmd: true,
    };
    let budget_limit = match validate_live_run_request(&req, &guards) {
        Ok(limit) => limit,
        Err(err @ EvalError::BudgetExceeded { .. }) => {
            eprintln!("af-review-gate eval run: {err}");
            return ExitCode::from(6);
        }
        Err(err) => {
            eprintln!("af-review-gate eval run: {err}");
            return ExitCode::from(2);
        }
    };

    let mut case_hunks: Vec<BTreeMap<String, Vec<HunkRange>>> =
        Vec::with_capacity(cases_with_paths.len());
    for (_, case) in &cases_with_paths {
        let hunks = match derive_trusted_case_hunks(case, repo_root.as_deref()) {
            Ok(map) => map,
            Err(err) => {
                eprintln!("af-review-gate eval run: {err}");
                return ExitCode::from(2);
            }
        };
        if case.kind == EvalCaseKind::Clean && hunks.is_empty() {
            eprintln!(
                "af-review-gate eval run: clean case '{}' requires --repo-root and base_sha/head_sha to derive trusted diff hunks",
                case.id
            );
            return ExitCode::from(2);
        }
        case_hunks.push(hunks);
    }

    let canonical_cassettes_out = if let Some(ref dir) = cassettes_out {
        if let Err(err) = fs::create_dir_all(dir) {
            eprintln!(
                "af-review-gate eval run: failed to create cassettes dir {}: {err}",
                dir.display()
            );
            return ExitCode::from(2);
        }
        match fs::canonicalize(dir) {
            Ok(canon) => Some(canon),
            Err(err) => {
                eprintln!(
                    "af-review-gate eval run: failed to canonicalize cassettes dir {}: {err}",
                    dir.display()
                );
                return ExitCode::from(2);
            }
        }
    } else {
        None
    };

    let blind_dir = match BlindCaseTempDir::new() {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("af-review-gate eval run: {err}");
            return ExitCode::from(2);
        }
    };

    let mut budget_used = 0u32;
    let mut cassettes = Vec::with_capacity(cases_with_paths.len());

    for ((_, case), hunks) in cases_with_paths.iter().zip(case_hunks.into_iter()) {
        if let Err(err) = check_live_case_budget(budget_used, budget_limit, total_cases, &guards) {
            eprintln!("af-review-gate eval run: {err}");
            return ExitCode::from(6);
        }

        let blind_case_path = match write_blind_case_file(blind_dir.path(), case) {
            Ok(path) => path,
            Err(err) => {
                eprintln!("af-review-gate eval run: {err}");
                return ExitCode::from(2);
            }
        };

        let output = match Command::new(&runner_cmd)
            .arg(&blind_case_path)
            .arg(&config_path)
            .output()
        {
            Ok(out) => out,
            Err(err) => {
                eprintln!(
                    "af-review-gate eval run: failed to spawn runner {}: {err}",
                    runner_cmd.display()
                );
                return ExitCode::from(2);
            }
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            eprintln!(
                "af-review-gate eval run: runner exited with {} on case '{}': {}",
                output.status,
                case.id,
                stderr.trim()
            );
            return ExitCode::from(2);
        }

        budget_used = budget_used.saturating_add(1);
        let stdout_str = String::from_utf8_lossy(&output.stdout).into_owned();
        let cassette = build_trusted_runner_cassette(&case.id, stdout_str, hunks);

        if let Some(ref canon_dir) = canonical_cassettes_out
            && let Err(err) = write_contained_cassette(canon_dir, &case.id, &cassette)
        {
            eprintln!("af-review-gate eval run: {err}");
            return ExitCode::from(2);
        }

        cassettes.push(cassette);
    }

    drop(blind_dir);

    let cases: Vec<EvalCase> = cases_with_paths.into_iter().map(|(_, c)| c).collect();
    let (results, score) = match score_corpus(&cases, &cassettes, None, &guards) {
        Ok(scored) => scored,
        Err(err) => {
            eprintln!("af-review-gate eval run: {err}");
            return ExitCode::from(2);
        }
    };

    let receipt = EvalReceipt {
        schema: EVAL_RECEIPT_SCHEMA.to_string(),
        config_sha256,
        cases_sha256,
        results,
        score,
        budget_used,
        budget_limit,
        run_date,
    };
    let noise_capped: Vec<&str> = receipt
        .results
        .iter()
        .filter(|r| r.noise_cap_exceeded)
        .map(|r| r.case_id.as_str())
        .collect();
    let write_code = write_json_output(&receipt, out_path.as_ref());
    if write_code != ExitCode::SUCCESS {
        return write_code;
    }
    if !noise_capped.is_empty() {
        eprintln!(
            "af-review-gate eval run: defect noise cap ({MAX_DEFECT_CASE_FINDINGS}) exceeded on case(s): {}",
            noise_capped.join(", ")
        );
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn build_trusted_runner_cassette(
    case_id: &str,
    stdout_str: String,
    hunks: BTreeMap<String, Vec<HunkRange>>,
) -> EvalCassette {
    if let Ok(submission) = parse_submission_json(&stdout_str) {
        return EvalCassette {
            case_id: case_id.to_string(),
            submission,
            format_valid: true,
            hunks,
            raw_submission: Some(stdout_str),
        };
    }
    let raw_sha256 = sha256_hex(stdout_str.as_bytes());
    EvalCassette {
        case_id: case_id.to_string(),
        submission: ReviewSubmission {
            reviewer: ReviewerRef {
                provider: "runner".to_string(),
                model: "unknown".to_string(),
                session: "eval-live".to_string(),
            },
            head_sha: "unknown".to_string(),
            round: 1,
            verdict: Verdict::RequestChanges,
            coverage: Vec::new(),
            findings: Vec::new(),
            responses: Vec::new(),
            escalate: None,
            requested_at: None,
            submitted_at: None,
            raw_sha256,
        },
        format_valid: false,
        hunks,
        raw_submission: Some(stdout_str),
    }
}

fn derive_trusted_case_hunks(
    case: &EvalCase,
    repo_root: Option<&Path>,
) -> Result<BTreeMap<String, Vec<HunkRange>>, String> {
    let (Some(root), Some(base_ref), Some(head_ref)) = (
        repo_root,
        case.base_sha.as_deref(),
        case.head_sha.as_deref(),
    ) else {
        return Ok(BTreeMap::new());
    };
    let base_sha = resolve_commit_sha(root, base_ref)?;
    let head_sha = resolve_commit_sha(root, head_ref)?;
    let loaded_policy = load_policy_from_base_blob(root, &base_sha, DEFAULT_POLICY_REL_PATH)?;
    let loaded_diff = load_git_diff_and_paths(root, &base_sha, &base_sha, &head_sha, None)?;
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: &base_sha,
        head_sha: &head_sha,
        range_base_sha: &base_sha,
        round: 1,
        diff_text: &loaded_diff.diff_text,
        expected_paths: Some(&loaded_diff.expected_paths),
        diff_truncated: loaded_diff.truncated,
        policy: &loaded_policy.policy,
        policy_sha256: Some(&loaded_policy.policy_sha256),
    });
    let mut hunks = BTreeMap::new();
    for item in manifest.items {
        if !item.hunks.is_empty() {
            hunks.insert(item.path, item.hunks);
        }
    }
    Ok(hunks)
}

static BLIND_CASE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct BlindCaseTempDir {
    path: PathBuf,
}

impl BlindCaseTempDir {
    fn new() -> Result<Self, String> {
        let base = env::temp_dir();
        for _ in 0..16 {
            let seq = BLIND_CASE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let nonce_src = format!("{}-{seq}-{nanos}", std::process::id());
            let nonce = &sha256_hex(nonce_src.as_bytes())[..16];
            let path = base.join(format!(
                "af-review-gate-blind-{}-{seq}-{nonce}",
                std::process::id()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(format!(
                        "failed to create blind case temp dir {}: {err}",
                        path.display()
                    ));
                }
            }
        }
        Err("failed to allocate unique blind case temp dir after 16 attempts".to_string())
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for BlindCaseTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_blind_case_file(dir: &Path, case: &EvalCase) -> Result<PathBuf, String> {
    if !is_safe_case_id(&case.id) {
        return Err(format!("refusing unsafe eval case id '{}'", case.id));
    }
    let blind = case.to_blind_case();
    let serialized = serde_json::to_string_pretty(&blind)
        .map_err(|err| format!("blind case serialization error: {err}"))?;
    let dest = dir.join(format!("{}.json", case.id));
    fs::write(&dest, format!("{serialized}\n"))
        .map_err(|err| format!("failed to write blind case {}: {err}", dest.display()))?;
    Ok(dest)
}

static CASSETTE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn write_contained_cassette(
    canon_dir: &Path,
    case_id: &str,
    cassette: &EvalCassette,
) -> Result<(), String> {
    if !is_safe_case_id(case_id) {
        return Err(format!("refusing unsafe cassette case_id '{case_id}'"));
    }
    let dest = canon_dir.join(format!("{case_id}.json"));
    if dest.parent() != Some(canon_dir) {
        return Err(format!(
            "refusing cassette write outside target directory: {}",
            dest.display()
        ));
    }
    if let Ok(meta) = fs::symlink_metadata(&dest)
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "refusing to overwrite symlink cassette path: {}",
            dest.display()
        ));
    }
    let serialized = serde_json::to_string_pretty(cassette)
        .map_err(|err| format!("cassette serialization error: {err}"))?;
    let seq = CASSETTE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = canon_dir.join(format!(".{case_id}.{}.{seq}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|err| {
            format!(
                "failed to create temp cassette {}: {err}",
                tmp_path.display()
            )
        })?;
    if let Err(err) = file
        .write_all(format!("{serialized}\n").as_bytes())
        .and_then(|()| file.sync_all())
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to write temp cassette {}: {err}",
            tmp_path.display()
        ));
    }
    drop(file);
    if let Ok(meta) = fs::symlink_metadata(&dest)
        && meta.file_type().is_symlink()
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "refusing to overwrite symlink cassette path: {}",
            dest.display()
        ));
    }
    if let Err(err) = fs::rename(&tmp_path, &dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to commit cassette {}: {err}",
            dest.display()
        ));
    }
    Ok(())
}

fn read_contained_regular_file(repo_root: &Path, candidate: &Path) -> Result<Vec<u8>, String> {
    let canon_root = fs::canonicalize(repo_root).map_err(|err| {
        format!(
            "failed to canonicalize repo root {}: {err}",
            repo_root.display()
        )
    })?;
    let meta = fs::symlink_metadata(candidate)
        .map_err(|err| format!("failed to stat {}: {err}", candidate.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "refusing symlink config path {}",
            candidate.display()
        ));
    }
    let canon_file = fs::canonicalize(candidate)
        .map_err(|err| format!("failed to canonicalize {}: {err}", candidate.display()))?;
    if !canon_file.starts_with(&canon_root) {
        return Err(format!(
            "config path {} escapes repo root {}",
            canon_file.display(),
            canon_root.display()
        ));
    }
    fs::read(&canon_file).map_err(|err| format!("failed to read {}: {err}", canon_file.display()))
}

fn load_and_verify_cases_dir(
    cases_dir: &Path,
    seal_override: Option<&Path>,
    cmd: &str,
) -> Result<(Vec<(PathBuf, EvalCase)>, String), ExitCode> {
    let entries = fs::read_dir(cases_dir).map_err(|err| {
        eprintln!(
            "af-review-gate {cmd}: failed to read cases dir {}: {err}",
            cases_dir.display()
        );
        ExitCode::from(2)
    })?;

    let mut json_paths: Vec<(String, PathBuf)> = Vec::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|err| {
            eprintln!("af-review-gate {cmd}: failed reading cases dir entry: {err}");
            ExitCode::from(2)
        })?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with(".json") {
            json_paths.push((name.to_string(), path));
        }
    }
    json_paths.sort_by(|a, b| a.0.cmp(&b.0));

    let mut byte_entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(json_paths.len());
    let mut raw_files: Vec<(PathBuf, Vec<u8>)> = Vec::with_capacity(json_paths.len());
    for (name, path) in json_paths {
        let bytes = fs::read(&path).map_err(|err| {
            eprintln!(
                "af-review-gate {cmd}: failed to read case {}: {err}",
                path.display()
            );
            ExitCode::from(2)
        })?;
        byte_entries.push((name, bytes.clone()));
        raw_files.push((path, bytes));
    }

    let computed_seal = compute_cases_bytes_seal(&byte_entries);
    let seal_file = seal_override
        .map(Path::to_path_buf)
        .unwrap_or_else(|| cases_dir.join("cases.sha256"));
    let expected_seal_raw = fs::read_to_string(&seal_file).map_err(|err| {
        eprintln!(
            "af-review-gate {cmd}: failed to read cases seal {}: {err}",
            seal_file.display()
        );
        ExitCode::from(2)
    })?;

    verify_cases_manifest_sha256(&computed_seal, &expected_seal_raw, &EvalGuards::default())
        .map_err(|err| {
            eprintln!("af-review-gate {cmd}: {err}");
            ExitCode::from(2)
        })?;

    let mut seen_case_ids = BTreeSet::new();
    let mut parsed_cases: Vec<(PathBuf, EvalCase)> = Vec::with_capacity(raw_files.len());
    for (path, bytes) in raw_files {
        let text = String::from_utf8(bytes).map_err(|err| {
            eprintln!(
                "af-review-gate {cmd}: case {} is not valid UTF-8: {err}",
                path.display()
            );
            ExitCode::from(2)
        })?;
        let case = parse_eval_case_json(&text).map_err(|err| {
            eprintln!("af-review-gate {cmd}: {}: {err}", path.display());
            ExitCode::from(2)
        })?;
        if !seen_case_ids.insert(case.id.clone()) {
            eprintln!("af-review-gate {cmd}: duplicate eval case id '{}'", case.id);
            return Err(ExitCode::from(2));
        }
        parsed_cases.push((path, case));
    }

    Ok((parsed_cases, computed_seal))
}

fn load_cassettes_dir(cassettes_dir: &Path, cmd: &str) -> Result<Vec<EvalCassette>, ExitCode> {
    let entries = fs::read_dir(cassettes_dir).map_err(|err| {
        eprintln!(
            "af-review-gate {cmd}: failed to read cassettes dir {}: {err}",
            cassettes_dir.display()
        );
        ExitCode::from(2)
    })?;

    let mut json_paths: Vec<PathBuf> = Vec::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|err| {
            eprintln!("af-review-gate {cmd}: failed reading cassettes dir entry: {err}");
            ExitCode::from(2)
        })?;
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".json"))
        {
            json_paths.push(path);
        }
    }
    json_paths.sort();

    let mut seen_ids = std::collections::BTreeSet::new();
    let mut cassettes = Vec::with_capacity(json_paths.len());
    for path in json_paths {
        let raw = fs::read_to_string(&path).map_err(|err| {
            eprintln!(
                "af-review-gate {cmd}: failed to read cassette {}: {err}",
                path.display()
            );
            ExitCode::from(2)
        })?;
        let cassette = parse_eval_cassette_json(&raw).map_err(|err| {
            eprintln!("af-review-gate {cmd}: {}: {err}", path.display());
            ExitCode::from(2)
        })?;
        if !seen_ids.insert(cassette.case_id.clone()) {
            eprintln!(
                "af-review-gate {cmd}: duplicate cassette case_id '{}'",
                cassette.case_id
            );
            return Err(ExitCode::from(2));
        }
        cassettes.push(cassette);
    }
    Ok(cassettes)
}

fn read_breaker_events_file(path: &Path, cmd: &str) -> Result<Vec<BreakerEvent>, ExitCode> {
    let raw = fs::read_to_string(path).map_err(|err| {
        eprintln!(
            "af-review-gate {cmd}: failed to read breaker events {}: {err}",
            path.display()
        );
        ExitCode::from(2)
    })?;
    parse_breaker_events_json(&raw).map_err(|err| {
        eprintln!("af-review-gate {cmd}: {err}");
        ExitCode::from(2)
    })
}

fn read_manifest_file(path: &Path, cmd: &str) -> Result<ReviewManifest, ExitCode> {
    let raw = fs::read_to_string(path).map_err(|err| {
        eprintln!(
            "af-review-gate {cmd}: failed to read manifest {}: {err}",
            path.display()
        );
        ExitCode::from(2)
    })?;
    let manifest: ReviewManifest = serde_json::from_str(&raw).map_err(|err| {
        eprintln!("af-review-gate {cmd}: invalid manifest JSON: {err}");
        ExitCode::from(2)
    })?;
    if manifest.schema != MANIFEST_SCHEMA {
        eprintln!(
            "af-review-gate {cmd}: unsupported manifest schema '{}': expected '{MANIFEST_SCHEMA}'",
            manifest.schema
        );
        return Err(ExitCode::from(2));
    }
    Ok(manifest)
}

fn load_submission_file(
    submission_path: &Path,
    submission_format: &str,
    reviewer: ReviewerRef,
    manifest: &ReviewManifest,
    cmd: &str,
) -> Result<ReviewSubmission, ExitCode> {
    let submission_raw = fs::read_to_string(submission_path).map_err(|err| {
        eprintln!(
            "af-review-gate {cmd}: failed to read submission {}: {err}",
            submission_path.display()
        );
        ExitCode::from(2)
    })?;
    match submission_format {
        "json" => parse_submission_json(&submission_raw).map_err(|err| {
            eprintln!("af-review-gate {cmd}: {err}");
            ExitCode::from(2)
        }),
        "review-md" => text_fallback::parse_review_md_text(
            &submission_raw,
            reviewer,
            &manifest.head_sha,
            manifest.round,
        )
        .map_err(|err| {
            eprintln!("af-review-gate {cmd}: {err}");
            ExitCode::from(2)
        }),
        other => {
            eprintln!(
                "af-review-gate {cmd}: unsupported --submission-format '{other}' (expected json or review-md)"
            );
            Err(ExitCode::from(2))
        }
    }
}

fn parse_max_rounds_arg(raw: &str, cmd: &str) -> Result<u8, ExitCode> {
    let parsed = raw.trim().parse::<u8>().map_err(|_| {
        eprintln!("af-review-gate {cmd}: invalid --max-rounds '{raw}': expected integer 1..=3");
        ExitCode::from(2)
    })?;
    validate_review_max_rounds(parsed).map_err(|err| {
        eprintln!("af-review-gate {cmd}: {err}");
        ExitCode::from(2)
    })
}

fn load_round_state(
    round_state_path: Option<&Path>,
    max_rounds_override: Option<u8>,
    manifest: &ReviewManifest,
    cmd: &str,
) -> Result<RoundState, ExitCode> {
    if manifest.round >= 2 && round_state_path.is_none() {
        eprintln!("af-review-gate {cmd}: --round-state is required when manifest.round >= 2");
        return Err(ExitCode::from(2));
    }

    let round_state = if let Some(path) = round_state_path {
        let raw = fs::read_to_string(path).map_err(|err| {
            eprintln!(
                "af-review-gate {cmd}: failed to read round state {}: {err}",
                path.display()
            );
            ExitCode::from(2)
        })?;
        let st = serde_json::from_str::<RoundState>(&raw).map_err(|err| {
            eprintln!("af-review-gate {cmd}: invalid round state JSON: {err}");
            ExitCode::from(2)
        })?;
        if let Some(expected_cap) = max_rounds_override
            && st.max_rounds != expected_cap
        {
            eprintln!(
                "af-review-gate {cmd}: --round-state max_rounds ({}) does not match --max-rounds ({expected_cap})",
                st.max_rounds
            );
            return Err(ExitCode::from(2));
        }
        let violations = st.check_invariants();
        if !violations.is_empty() {
            eprintln!(
                "af-review-gate {cmd}: --round-state violates invariants: {}",
                violations.join("; ")
            );
            return Err(ExitCode::from(2));
        }
        st
    } else if let Some(cap) = max_rounds_override {
        RoundState::with_max_rounds(cap).map_err(|err| {
            eprintln!("af-review-gate {cmd}: {err}");
            ExitCode::from(2)
        })?
    } else {
        RoundState::default()
    };

    if manifest.round >= 2
        && (round_state.stage != RoundStage::Reviewing
            || round_state.round != manifest.round
            || round_state.manifest_head_sha.as_deref() != Some(manifest.head_sha.as_str()))
    {
        eprintln!(
            "af-review-gate {cmd}: --round-state (stage={:?}, round={}, manifest_head={:?}) does not match manifest (round={}, head={})",
            round_state.stage,
            round_state.round,
            round_state.manifest_head_sha,
            manifest.round,
            manifest.head_sha
        );
        return Err(ExitCode::from(2));
    }

    Ok(round_state)
}

fn verify_manifest_and_load_base_policy(
    repo_root: &Path,
    manifest: &ReviewManifest,
    base_ref: Option<&str>,
    cmd: &str,
) -> Result<LoadedBasePolicy, ExitCode> {
    let resolved_manifest_base =
        resolve_commit_sha(repo_root, &manifest.base_sha).map_err(|err| {
            eprintln!("af-review-gate {cmd}: invalid manifest base_sha: {err}");
            ExitCode::from(2)
        })?;
    if resolved_manifest_base != manifest.base_sha {
        eprintln!(
            "af-review-gate {cmd}: manifest base_sha '{}' does not match canonical commit '{}'",
            manifest.base_sha, resolved_manifest_base
        );
        return Err(ExitCode::from(2));
    }

    let resolved_range_base =
        resolve_commit_sha(repo_root, &manifest.range_base_sha).map_err(|err| {
            eprintln!("af-review-gate {cmd}: invalid manifest range_base_sha: {err}");
            ExitCode::from(2)
        })?;
    if resolved_range_base != manifest.range_base_sha {
        eprintln!(
            "af-review-gate {cmd}: manifest range_base_sha '{}' does not match canonical commit '{}'",
            manifest.range_base_sha, resolved_range_base
        );
        return Err(ExitCode::from(2));
    }

    let resolved_head = resolve_commit_sha(repo_root, &manifest.head_sha).map_err(|err| {
        eprintln!("af-review-gate {cmd}: invalid manifest head_sha: {err}");
        ExitCode::from(2)
    })?;
    if resolved_head != manifest.head_sha {
        eprintln!(
            "af-review-gate {cmd}: manifest head_sha '{}' does not match canonical commit '{}'",
            manifest.head_sha, resolved_head
        );
        return Err(ExitCode::from(2));
    }

    if let Some(base_ref) = base_ref {
        let resolved_base = resolve_commit_sha(repo_root, base_ref).map_err(|err| {
            eprintln!("af-review-gate {cmd}: {err}");
            ExitCode::from(2)
        })?;
        if resolved_base != manifest.base_sha {
            eprintln!(
                "af-review-gate {cmd}: --base '{}' resolved to '{}' which differs from manifest base_sha '{}'",
                base_ref, resolved_base, manifest.base_sha
            );
            return Err(ExitCode::from(2));
        }
    }

    let loaded = load_policy_from_base_blob(repo_root, &manifest.base_sha, DEFAULT_POLICY_REL_PATH)
        .map_err(|err| {
            eprintln!("af-review-gate {cmd}: {err}");
            ExitCode::from(2)
        })?;

    if loaded.policy_sha256 != manifest.policy_sha256 {
        eprintln!(
            "af-review-gate {cmd}: base policy sha256 ({}) does not match manifest policy_sha256 ({})",
            loaded.policy_sha256, manifest.policy_sha256
        );
        return Err(ExitCode::from(2));
    }

    let loaded_diff = load_git_diff_and_paths(
        repo_root,
        &manifest.base_sha,
        &manifest.range_base_sha,
        &manifest.head_sha,
        None,
    )
    .map_err(|err| {
        eprintln!("af-review-gate {cmd}: failed to recompute manifest diff from git: {err}");
        ExitCode::from(2)
    })?;

    let recomputed = build_manifest(&ManifestBuildInput {
        base_sha: &manifest.base_sha,
        head_sha: &manifest.head_sha,
        range_base_sha: &manifest.range_base_sha,
        round: manifest.round,
        diff_text: &loaded_diff.diff_text,
        expected_paths: Some(&loaded_diff.expected_paths),
        diff_truncated: loaded_diff.truncated,
        policy: &loaded.policy,
        policy_sha256: Some(&loaded.policy_sha256),
    });

    let expected_sha = recomputed.canonical_sha256();
    let supplied_sha = manifest.canonical_sha256();
    if expected_sha != supplied_sha || recomputed != *manifest {
        eprintln!(
            "af-review-gate {cmd}: manifest does not match git diff at {}..{} (expected sha {expected_sha}, got {supplied_sha})",
            manifest.range_base_sha, manifest.head_sha
        );
        return Err(ExitCode::from(2));
    }

    Ok(loaded)
}

fn write_json_output<T: serde::Serialize>(value: &T, out_path: Option<&PathBuf>) -> ExitCode {
    let serialized = match serde_json::to_string_pretty(value) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("af-review-gate: serialization error: {err}");
            return ExitCode::from(2);
        }
    };
    if let Some(path) = out_path {
        if let Err(err) = fs::write(path, format!("{serialized}\n")) {
            eprintln!("af-review-gate: failed to write {}: {err}", path.display());
            return ExitCode::from(2);
        }
    } else {
        println!("{serialized}");
    }
    ExitCode::SUCCESS
}

fn cmd_attribute(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut opts = AttributeOptions {
        class_b_disabled: is_class_b_disabled_from_env(),
        ..AttributeOptions::default()
    };
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate attribute: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate attribute: --head requires a git ref");
                    return ExitCode::from(2);
                };
                opts.head_ref = val.clone();
                i += 2;
            }
            "--max-commits" => {
                let Some(val) = args
                    .get(i + 1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n >= 1)
                else {
                    eprintln!(
                        "af-review-gate attribute: --max-commits requires a positive integer"
                    );
                    return ExitCode::from(2);
                };
                opts.max_commits = val;
                i += 2;
            }
            "--window-days" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("af-review-gate attribute: --window-days requires an integer");
                    return ExitCode::from(2);
                };
                opts.window_days = val;
                i += 2;
            }
            "--null-window-days" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("af-review-gate attribute: --null-window-days requires an integer");
                    return ExitCode::from(2);
                };
                opts.null_window_days = val;
                i += 2;
            }
            "--seed" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("af-review-gate attribute: --seed requires an integer");
                    return ExitCode::from(2);
                };
                opts.seed = val;
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate attribute: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate attribute: unknown argument '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    match attribute_repo(&repo_root, &opts) {
        Ok(report) => write_json_output(&report, out_path.as_ref()),
        Err(err) => {
            eprintln!("af-review-gate attribute: {err}");
            ExitCode::from(2)
        }
    }
}

fn cmd_calibrate(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut opts = CalibrateOptions::default();
    opts.attribute.class_b_disabled = is_class_b_disabled_from_env();
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate calibrate: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate calibrate: --head requires a git ref");
                    return ExitCode::from(2);
                };
                opts.attribute.head_ref = val.clone();
                i += 2;
            }
            "--max-commits" => {
                let Some(val) = args
                    .get(i + 1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n >= 1)
                else {
                    eprintln!(
                        "af-review-gate calibrate: --max-commits requires a positive integer"
                    );
                    return ExitCode::from(2);
                };
                opts.attribute.max_commits = val;
                i += 2;
            }
            "--min-samples" => {
                let Some(val) = args
                    .get(i + 1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n >= 1)
                else {
                    eprintln!(
                        "af-review-gate calibrate: --min-samples requires a positive integer"
                    );
                    return ExitCode::from(2);
                };
                opts.min_samples = val;
                i += 2;
            }
            "--seed" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("af-review-gate calibrate: --seed requires an integer");
                    return ExitCode::from(2);
                };
                opts.attribute.seed = val;
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate calibrate: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate calibrate: unknown argument '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    match calibrate_repo(&repo_root, &opts) {
        Ok(report) => write_json_output(&report, out_path.as_ref()),
        Err(err) => {
            eprintln!("af-review-gate calibrate: {err}");
            ExitCode::from(2)
        }
    }
}

fn cmd_shadow_record(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut base_ref: Option<String> = None;
    let mut head_ref: Option<String> = None;
    let mut policy_rel_path: Option<String> = None;
    let mut ledger_path: Option<PathBuf> = None;
    let mut reviewers: Vec<String> = Vec::new();
    let mut unit_id: Option<String> = None;
    let mut requested_by_raw: Option<String> = None;
    let mut gate_decision: Option<GateDecision> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --base requires a git ref");
                    return ExitCode::from(2);
                };
                base_ref = Some(val.clone());
                i += 2;
            }
            "--head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --head requires a git ref");
                    return ExitCode::from(2);
                };
                head_ref = Some(val.clone());
                i += 2;
            }
            "--policy" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate shadow-record: --policy requires a repo-relative path"
                    );
                    return ExitCode::from(2);
                };
                policy_rel_path = Some(val.clone());
                i += 2;
            }
            "--ledger" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --ledger requires a path");
                    return ExitCode::from(2);
                };
                ledger_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--reviewers" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --reviewers requires a csv value");
                    return ExitCode::from(2);
                };
                reviewers = parse_reviewers_csv(val);
                i += 2;
            }
            "--unit-id" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --unit-id requires a value");
                    return ExitCode::from(2);
                };
                unit_id = Some(val.clone());
                i += 2;
            }
            "--requested-by" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --requested-by requires a principal");
                    return ExitCode::from(2);
                };
                requested_by_raw = Some(val.clone());
                i += 2;
            }
            "--gate-decision" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-review-gate shadow-record: --gate-decision requires accept, reject, or needs_human"
                    );
                    return ExitCode::from(2);
                };
                gate_decision = match val.as_str() {
                    "accept" => Some(GateDecision::Accept),
                    "reject" => Some(GateDecision::Reject),
                    "needs_human" => Some(GateDecision::NeedsHuman),
                    other => {
                        eprintln!(
                            "af-review-gate shadow-record: invalid --gate-decision '{other}'"
                        );
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-record: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate shadow-record: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(base_ref) = base_ref else {
        eprintln!("af-review-gate shadow-record: --base is required");
        return ExitCode::from(2);
    };
    let Some(head_ref) = head_ref else {
        eprintln!("af-review-gate shadow-record: --head is required");
        return ExitCode::from(2);
    };
    let Some(ledger_path) = ledger_path else {
        eprintln!("af-review-gate shadow-record: --ledger is required");
        return ExitCode::from(2);
    };
    let requested_by = match requested_by_raw {
        Some(raw) => match parse_principal(&raw) {
            Ok(principal) => Some(principal),
            Err(err) => {
                eprintln!("af-review-gate shadow-record: {err}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let opts = ShadowRecordOptions {
        repo_root,
        base_ref,
        head_ref,
        policy_rel_path,
        ledger_path,
        reviewers,
        unit_id,
        requested_by,
        gate_decision,
        class_b_disabled: is_class_b_disabled_from_env(),
    };
    match record_shadow_eval(&opts) {
        Ok(result) => write_json_output(&result, out_path.as_ref()),
        Err(err) => {
            eprintln!("af-review-gate shadow-record: {err}");
            ExitCode::from(2)
        }
    }
}

fn cmd_shadow_link(args: &[String]) -> ExitCode {
    let mut opts = ShadowLinkOptions {
        repo_root: env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        class_b_disabled: is_class_b_disabled_from_env(),
        ..ShadowLinkOptions::default()
    };
    let mut ledger_path: Option<PathBuf> = None;
    let mut out_units_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-link: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                opts.repo_root = PathBuf::from(val);
                i += 2;
            }
            "--ledger" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-link: --ledger requires a path");
                    return ExitCode::from(2);
                };
                ledger_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--out-units" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-link: --out-units requires a path");
                    return ExitCode::from(2);
                };
                out_units_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--base-ref" | "--head" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-link: {} requires a git ref", args[i]);
                    return ExitCode::from(2);
                };
                opts.base_ref = val.clone();
                i += 2;
            }
            "--max-commits" => {
                let Some(val) = args
                    .get(i + 1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n >= 1)
                else {
                    eprintln!(
                        "af-review-gate shadow-link: --max-commits requires a positive integer"
                    );
                    return ExitCode::from(2);
                };
                opts.max_commits = val;
                i += 2;
            }
            "--window-days" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("af-review-gate shadow-link: --window-days requires an integer");
                    return ExitCode::from(2);
                };
                opts.window_days = val;
                i += 2;
            }
            "--observed-at" => {
                let Some(val) = args.get(i + 1).and_then(|s| s.parse::<i64>().ok()) else {
                    eprintln!(
                        "af-review-gate shadow-link: --observed-at requires an epoch integer"
                    );
                    return ExitCode::from(2);
                };
                opts.observation_epoch_sec = Some(val);
                i += 2;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-review-gate shadow-link: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                eprintln!("af-review-gate shadow-link: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let Some(ledger_path) = ledger_path else {
        eprintln!("af-review-gate shadow-link: --ledger is required");
        return ExitCode::from(2);
    };
    let Some(out_units_path) = out_units_path else {
        eprintln!("af-review-gate shadow-link: --out-units is required");
        return ExitCode::from(2);
    };
    opts.ledger_path = ledger_path;
    opts.out_units_path = out_units_path;

    match link_shadow_ledger(&opts) {
        Ok(result) => write_json_output(&result, out_path.as_ref()),
        Err(err) => {
            eprintln!("af-review-gate shadow-link: {err}");
            ExitCode::from(2)
        }
    }
}

fn print_usage() {
    eprintln!("  af-review-gate outer-loop daily DIR REF | mcp DIR | label DIR ORIGIN FIX VERDICT");
    eprintln!(
        "  af-review-gate outer-loop build DIR OWNER DATE | grade DIR PROVIDER MODEL ANSWERS"
    );
    eprintln!("Usage:");
    eprintln!(
        "  af-review-gate manifest --base <ref> [--head <ref>] [--range-base <ref>] [--round <N>] [--repo-root <dir>] [--policy-path <rel>] [--max-diff-bytes <B>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate judge --manifest <json> --submission <path> [--submission-format json|review-md] [--round-state <json>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate tier --manifest <json> --repo-root <dir> [--base <ref>] [--submission <path>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate eligibility --manifest <json> --submission <path> --repo-root <dir> --current-head <ref> --requested-by <principal> [--round-state <json>] [--human-slot-principal <p> --human-slot-record-ref <ref> --human-slot-head <ref>] [--base <ref>] [--breaker-open] [--breaker-events <json>] [--out <json>]"
    );
    eprintln!("  af-review-gate metrics --input <json> [--out <json>]");
    eprintln!(
        "  af-review-gate breaker --events <json> --repo-root <dir> --base <ref> [--out <json>]"
    );
    eprintln!(
        "  af-review-gate conform --trace <jsonl> [--repo-root <dir> --base <ref>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate eval score --cases-dir <dir> --cassettes-dir <dir> [--seal <file>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate eval check --repo-root <dir> --base <ref> --config-path <rel> --cases-dir <dir> --receipts-dir <rel> [--head <ref>] [--seal <file>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate eval run --live --config <path> --cases-dir <dir> --runner-cmd <bin> --run-date <YYYY-MM-DD> [--repo-root <dir>] [--seal <file>] [--budget <N>] [--cassettes-out <dir>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate attribute [--repo-root <dir>] [--head <ref>] [--max-commits <N>] [--window-days <N>] [--null-window-days <N>] [--seed <N>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate calibrate [--repo-root <dir>] [--head <ref>] [--max-commits <N>] [--min-samples <N>] [--seed <N>] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate shadow-record --repo-root <dir> --base <ref> --head <ref> [--policy <rel>] --ledger <jsonl> [--reviewers <csv>] [--unit-id <id>] [--requested-by <principal>] [--gate-decision accept|reject|needs_human] [--out <json>]"
    );
    eprintln!(
        "  af-review-gate shadow-link --repo-root <dir> --ledger <jsonl> --out-units <jsonl> [--base-ref <ref>] [--max-commits <N>] [--window-days <N>] [--observed-at <epoch>] [--out <json>]"
    );
}

#[cfg(test)]
mod tests {
    use super::BlindCaseTempDir;

    #[test]
    fn blind_case_temp_dir_uses_unique_nonce_private_mode_and_cleans_up() {
        let d1 = BlindCaseTempDir::new().expect("d1");
        let d2 = BlindCaseTempDir::new().expect("d2");
        assert_ne!(d1.path(), d2.path());
        assert!(d1.path().is_dir());
        assert!(d2.path().is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d1.path())
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }
        let p1 = d1.path().to_path_buf();
        drop(d1);
        assert!(!p1.exists());
    }
}
