#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use af_adr_lint::diff::DiffSource;
use af_adr_lint::rules::{collect_doc_ref_findings, render_doc_ref_pending, tracked_files};
use af_adr_lint::token_baseline::{Snapshot, count_tree, nonzero_counts, render_baseline};
use af_adr_lint::{LintConfig, run_lint};

enum CliAction {
    Help,
    PrintDesignTokenBaseline(PathBuf),
    PrintDocRefPending(PathBuf),
    Run(LintConfig),
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let action = match parse_args(&args) {
        Ok(action) => action,
        Err(err) => {
            eprintln!("af-adr-lint: {err}");
            eprintln!("{}", usage());
            return ExitCode::from(2);
        }
    };

    let config = match action {
        CliAction::Help => {
            println!("{}", usage());
            return ExitCode::SUCCESS;
        }
        CliAction::PrintDesignTokenBaseline(repo_root) => {
            return match count_tree(&repo_root, Snapshot::WorkingTree) {
                Ok(counts) => {
                    print!("{}", render_baseline(&nonzero_counts(&counts)));
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("af-adr-lint: {err}");
                    ExitCode::from(2)
                }
            };
        }
        CliAction::PrintDocRefPending(repo_root) => {
            return match tracked_files(&repo_root) {
                Ok(tracked) => {
                    let findings = collect_doc_ref_findings(&repo_root, &tracked);
                    print!("{}", render_doc_ref_pending(&findings));
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("af-adr-lint: {err}");
                    ExitCode::from(2)
                }
            };
        }
        CliAction::Run(cfg) => cfg,
    };

    match run_lint(&config) {
        Ok(violations) if violations.is_empty() => ExitCode::SUCCESS,
        Ok(violations) => {
            for violation in &violations {
                eprintln!("{violation}");
            }
            eprintln!("af-adr-lint: {} violation(s) found", violations.len());
            ExitCode::from(1)
        }
        Err(err) => {
            eprintln!("af-adr-lint: {err}");
            ExitCode::from(2)
        }
    }
}

fn parse_args(args: &[String]) -> Result<CliAction, String> {
    let mut repo_root: Option<PathBuf> = None;
    let mut diff_source: Option<DiffSource> = None;
    let mut check_manifests = false;
    let mut check_design_tokens = false;
    let mut check_repo_guards = false;
    let mut repo_guards_base: Option<String> = None;
    let mut print_design_token_baseline = false;
    let mut print_doc_ref_pending = false;
    let mut allow_legacy_ts = env::var("ADR_ALLOW_LEGACY_TS").as_deref() == Ok("1");
    let mut check_pending_zero = false;
    let mut check_vertical_slice = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--staged" => {
                set_diff_source(&mut diff_source, DiffSource::Staged)?;
            }
            "--base" => {
                let val = take_value(args, &mut i, "--base")?;
                set_diff_source(&mut diff_source, DiffSource::Base(val))?;
            }
            "--diff" => {
                let val = take_value(args, &mut i, "--diff")?;
                set_diff_source(&mut diff_source, DiffSource::Range(val))?;
            }
            "--diff-file" => {
                let val = take_value(args, &mut i, "--diff-file")?;
                set_diff_source(&mut diff_source, DiffSource::DiffFile(PathBuf::from(val)))?;
            }
            "--repo-root" => {
                let val = take_value(args, &mut i, "--repo-root")?;
                repo_root = Some(PathBuf::from(val));
            }
            "--check-manifests" => {
                check_manifests = true;
            }
            "--check-design-tokens" => {
                check_design_tokens = true;
            }
            "--check-repo-guards" => {
                check_repo_guards = true;
            }
            "--repo-guards-base" => {
                let val = take_value(args, &mut i, "--repo-guards-base")?;
                repo_guards_base = Some(val);
            }
            "--print-design-token-baseline" => {
                print_design_token_baseline = true;
            }
            "--print-doc-ref-pending" => {
                print_doc_ref_pending = true;
            }
            "--allow-legacy-ts" => {
                allow_legacy_ts = true;
            }
            "--check-pending-zero" => {
                check_pending_zero = true;
            }
            "--check-vertical-slice" => {
                check_vertical_slice = true;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
        i += 1;
    }

    if diff_source.is_none()
        && !check_manifests
        && !check_design_tokens
        && !check_repo_guards
        && !check_pending_zero
        && !print_design_token_baseline
        && !print_doc_ref_pending
    {
        return Err("missing mode flag".to_string());
    }

    let resolved_root = match repo_root {
        Some(path) => path,
        None => env::current_dir()
            .map_err(|err| format!("failed to resolve current directory: {err}"))?,
    };

    let other_modes = diff_source.is_some()
        || check_manifests
        || check_design_tokens
        || check_repo_guards
        || check_pending_zero
        || check_vertical_slice
        || repo_guards_base.is_some();

    if print_doc_ref_pending {
        if other_modes || print_design_token_baseline {
            return Err("--print-doc-ref-pending cannot be combined with other modes".to_string());
        }
        return Ok(CliAction::PrintDocRefPending(resolved_root));
    }

    if print_design_token_baseline {
        if diff_source.is_some()
            || check_manifests
            || check_design_tokens
            || check_repo_guards
            || check_pending_zero
            || check_vertical_slice
            || repo_guards_base.is_some()
        {
            return Err(
                "--print-design-token-baseline cannot be combined with other modes".to_string(),
            );
        }
        return Ok(CliAction::PrintDesignTokenBaseline(resolved_root));
    }

    Ok(CliAction::Run(LintConfig {
        repo_root: resolved_root,
        diff_source,
        check_manifests,
        check_design_tokens,
        check_repo_guards,
        repo_guards_base,
        allow_legacy_ts,
        check_pending_zero,
        check_vertical_slice,
    }))
}

fn set_diff_source(slot: &mut Option<DiffSource>, source: DiffSource) -> Result<(), String> {
    if slot.is_some() {
        return Err("only one of --staged, --base, --diff, or --diff-file may be set".to_string());
    }
    *slot = Some(source);
    Ok(())
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    let Some(value) = args.get(*index) else {
        return Err(format!("{flag} requires a value"));
    };
    if value.is_empty() {
        return Err(format!("{flag} value must not be empty"));
    }
    Ok(value.clone())
}

fn usage() -> &'static str {
    "Usage: af-adr-lint [--staged | --base <git-ref> | --diff <range> | --diff-file <path>] [--repo-root <dir>] [--check-manifests] [--check-design-tokens] [--check-repo-guards] [--repo-guards-base <git-ref>] [--check-pending-zero] [--check-vertical-slice] [--allow-legacy-ts]\n       af-adr-lint --print-design-token-baseline [--repo-root <dir>]\n       af-adr-lint --print-doc-ref-pending [--repo-root <dir>]"
}
