#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use af_review_gate::git_io::{
    load_git_diff_and_paths, load_policy_from_base_blob, resolve_commit_sha,
};
use af_review_gate::judge::{GateDecision, GateGuards, judge};
use af_review_gate::manifest::{ManifestBuildInput, ReviewManifest, build_manifest};
use af_review_gate::policy::DEFAULT_POLICY_REL_PATH;
use af_review_gate::rounds::{RoundStage, RoundState};
use af_review_gate::submission::{ReviewerRef, parse_submission_json, text_fallback};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        print_usage();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "manifest" => cmd_manifest(&args[1..]),
        "judge" => cmd_judge(&args[1..]),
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

    let manifest_raw = match fs::read_to_string(&manifest_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!(
                "af-review-gate judge: failed to read manifest {}: {err}",
                manifest_path.display()
            );
            return ExitCode::from(2);
        }
    };
    let manifest: ReviewManifest = match serde_json::from_str(&manifest_raw) {
        Ok(m) => m,
        Err(err) => {
            eprintln!("af-review-gate judge: invalid manifest JSON: {err}");
            return ExitCode::from(2);
        }
    };

    if manifest.round >= 2 && round_state_path.is_none() {
        eprintln!("af-review-gate judge: --round-state is required when manifest.round >= 2");
        return ExitCode::from(2);
    }

    let submission_raw = match fs::read_to_string(&submission_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!(
                "af-review-gate judge: failed to read submission {}: {err}",
                submission_path.display()
            );
            return ExitCode::from(2);
        }
    };
    let submission = match submission_format.as_str() {
        "json" => match parse_submission_json(&submission_raw) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("af-review-gate judge: {err}");
                return ExitCode::from(2);
            }
        },
        "review-md" => match text_fallback::parse_review_md_text(
            &submission_raw,
            ReviewerRef {
                provider,
                model,
                session,
            },
            &manifest.head_sha,
            manifest.round,
        ) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("af-review-gate judge: {err}");
                return ExitCode::from(2);
            }
        },
        other => {
            eprintln!(
                "af-review-gate judge: unsupported --submission-format '{other}' (expected json or review-md)"
            );
            return ExitCode::from(2);
        }
    };

    let round_state = if let Some(path) = round_state_path {
        let raw = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) => {
                eprintln!(
                    "af-review-gate judge: failed to read round state {}: {err}",
                    path.display()
                );
                return ExitCode::from(2);
            }
        };
        let st = match serde_json::from_str::<RoundState>(&raw) {
            Ok(st) => st,
            Err(err) => {
                eprintln!("af-review-gate judge: invalid round state JSON: {err}");
                return ExitCode::from(2);
            }
        };
        let violations = st.check_invariants();
        if !violations.is_empty() {
            eprintln!(
                "af-review-gate judge: --round-state violates invariants: {}",
                violations.join("; ")
            );
            return ExitCode::from(2);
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
            "af-review-gate judge: --round-state (stage={:?}, round={}, manifest_head={:?}) does not match manifest (round={}, head={})",
            round_state.stage,
            round_state.round,
            round_state.manifest_head_sha,
            manifest.round,
            manifest.head_sha
        );
        return ExitCode::from(2);
    }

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
}
