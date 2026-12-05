#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use af_review_gate::breaker::{
    BreakerEvent, BreakerGuards, BreakerState, evaluate_breaker, parse_breaker_events_json,
};
use af_review_gate::eligibility::{
    EligibilityGuards, EligibilityInput, HumanSlotEvidence, MergeEligibility, evaluate_eligibility,
    parse_principal,
};
use af_review_gate::git_io::{
    LoadedBasePolicy, load_git_diff_and_paths, load_policy_from_base_blob, resolve_commit_sha,
};
use af_review_gate::judge::{GateDecision, GateGuards, judge};
use af_review_gate::manifest::{
    MANIFEST_SCHEMA, ManifestBuildInput, ReviewManifest, build_manifest,
};
use af_review_gate::metrics::{compute_metrics, parse_metrics_input_json};
use af_review_gate::policy::DEFAULT_POLICY_REL_PATH;
use af_review_gate::rounds::{RoundStage, RoundState};
use af_review_gate::submission::{
    ReviewSubmission, ReviewerRef, parse_submission_json, text_fallback,
};
use af_review_gate::tier::{TierGuards, apply_raise, classify_tier_with_policy_sha};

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

    let round_state = match load_round_state(round_state_path.as_deref(), &manifest, "judge") {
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

    let round_state = match load_round_state(round_state_path.as_deref(), &manifest, "eligibility")
    {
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

fn load_round_state(
    round_state_path: Option<&Path>,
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
        let violations = st.check_invariants();
        if !violations.is_empty() {
            eprintln!(
                "af-review-gate {cmd}: --round-state violates invariants: {}",
                violations.join("; ")
            );
            return Err(ExitCode::from(2));
        }
        st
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

fn print_usage() {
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
}
