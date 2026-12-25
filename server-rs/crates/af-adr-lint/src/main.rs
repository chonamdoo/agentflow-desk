#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use af_adr_lint::dead_write::{
    DEAD_WRITE_BASELINE_PATH, DeadWriteFormat, DeadWriteMode, check_dead_writes,
    render_dead_write_baseline, scan_dead_writes,
};
use af_adr_lint::diff::DiffSource;
use af_adr_lint::rules::{
    collect_doc_ref_findings, render_doc_ref_pending, render_provider_names_pending,
    scan_provider_names, tracked_files,
};
use af_adr_lint::token_baseline::{Snapshot, count_tree, nonzero_counts, render_baseline};
use af_adr_lint::{LintConfig, run_lint};

enum CliAction {
    Help,
    PrintDesignTokenBaseline(PathBuf),
    PrintDocRefPending(PathBuf),
    PrintProviderNamePending(PathBuf),
    PrintDeadWriteBaseline(PathBuf),
    CheckDeadWritesStandalone {
        repo_root: PathBuf,
        mode: DeadWriteMode,
        format: DeadWriteFormat,
        baseline: String,
        base_ref: Option<String>,
    },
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
        CliAction::PrintProviderNamePending(repo_root) => {
            return match scan_provider_names(&repo_root) {
                Ok(uses) => {
                    print!("{}", render_provider_names_pending(&uses));
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("af-adr-lint: {err}");
                    ExitCode::from(2)
                }
            };
        }
        CliAction::PrintDeadWriteBaseline(repo_root) => {
            return match scan_dead_writes(&repo_root) {
                Ok(findings) => {
                    print!("{}", render_dead_write_baseline(&findings));
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("af-adr-lint: {err}");
                    ExitCode::from(2)
                }
            };
        }
        CliAction::CheckDeadWritesStandalone {
            repo_root,
            mode,
            format,
            baseline,
            base_ref,
        } => {
            return match check_dead_writes(&repo_root, mode, &baseline, base_ref.as_deref()) {
                Ok(report) => {
                    match format {
                        DeadWriteFormat::Json => {
                            println!("{}", report.render_json());
                        }
                        DeadWriteFormat::Text => {
                            if mode == DeadWriteMode::Ratchet && !report.violations.is_empty() {
                                eprint!("{}", report.render_text());
                            } else {
                                print!("{}", report.render_text());
                            }
                        }
                    }
                    if mode == DeadWriteMode::Ratchet && !report.violations.is_empty() {
                        ExitCode::from(1)
                    } else {
                        ExitCode::SUCCESS
                    }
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
    let mut print_provider_name_pending = false;
    let mut print_dead_write_baseline = false;
    let mut allow_legacy_ts = env::var("ADR_ALLOW_LEGACY_TS").as_deref() == Ok("1");
    let mut check_pending_zero = false;
    let mut check_vertical_slice = false;
    let mut skip_vertical_slice_dod = false;
    let mut check_dead_writes = false;
    let mut dead_write_base = None;
    let mut dead_write_mode = DeadWriteMode::Ratchet;
    let mut dead_write_format = DeadWriteFormat::Text;
    let mut dead_write_baseline: Option<String> = None;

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
            "--print-provider-name-pending" => {
                print_provider_name_pending = true;
            }
            "--print-dead-write-baseline" => {
                print_dead_write_baseline = true;
            }
            "--check-dead-writes" => {
                check_dead_writes = true;
            }
            "--dead-write-base" => {
                let base = take_value(args, &mut i, "--dead-write-base")?;
                dead_write_base = Some(base);
            }
            "--dead-write-mode" => {
                let val = take_value(args, &mut i, "--dead-write-mode")?;
                dead_write_mode = DeadWriteMode::parse(&val)?;
            }
            "--dead-write-format" => {
                let val = take_value(args, &mut i, "--dead-write-format")?;
                dead_write_format = DeadWriteFormat::parse(&val)?;
            }
            "--dead-write-baseline" => {
                let val = take_value(args, &mut i, "--dead-write-baseline")?;
                dead_write_baseline = Some(val);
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
            "--no-vertical-slice-dod" => {
                skip_vertical_slice_dod = true;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
        i += 1;
    }

    if skip_vertical_slice_dod {
        if check_vertical_slice {
            return Err(
                "--no-vertical-slice-dod cannot be combined with --check-vertical-slice"
                    .to_string(),
            );
        }
        if !matches!(diff_source, Some(DiffSource::DiffFile(_))) {
            return Err("--no-vertical-slice-dod requires --diff-file".to_string());
        }
    }

    if diff_source.is_none()
        && !check_manifests
        && !check_design_tokens
        && !check_repo_guards
        && !check_pending_zero
        && !check_dead_writes
        && !print_design_token_baseline
        && !print_doc_ref_pending
        && !print_provider_name_pending
        && !print_dead_write_baseline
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
        || skip_vertical_slice_dod
        || repo_guards_base.is_some();

    if dead_write_base.is_some() && (!check_dead_writes || other_modes) {
        return Err("--dead-write-base requires standalone --check-dead-writes".to_string());
    }

    if print_provider_name_pending {
        if other_modes
            || print_design_token_baseline
            || print_doc_ref_pending
            || print_dead_write_baseline
            || check_dead_writes
        {
            return Err(
                "--print-provider-name-pending cannot be combined with other modes".to_string(),
            );
        }
        return Ok(CliAction::PrintProviderNamePending(resolved_root));
    }

    if print_doc_ref_pending {
        if other_modes
            || print_design_token_baseline
            || print_dead_write_baseline
            || check_dead_writes
        {
            return Err("--print-doc-ref-pending cannot be combined with other modes".to_string());
        }
        return Ok(CliAction::PrintDocRefPending(resolved_root));
    }

    if print_design_token_baseline {
        if other_modes || check_dead_writes || print_dead_write_baseline {
            return Err(
                "--print-design-token-baseline cannot be combined with other modes".to_string(),
            );
        }
        return Ok(CliAction::PrintDesignTokenBaseline(resolved_root));
    }

    if print_dead_write_baseline {
        if other_modes || check_dead_writes {
            return Err(
                "--print-dead-write-baseline cannot be combined with other modes".to_string(),
            );
        }
        return Ok(CliAction::PrintDeadWriteBaseline(resolved_root));
    }

    if check_dead_writes && !other_modes {
        return Ok(CliAction::CheckDeadWritesStandalone {
            repo_root: resolved_root,
            mode: dead_write_mode,
            format: dead_write_format,
            baseline: dead_write_baseline.unwrap_or_else(|| DEAD_WRITE_BASELINE_PATH.to_string()),
            base_ref: dead_write_base,
        });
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
        skip_vertical_slice_dod,
        check_dead_writes,
        dead_write_mode,
        dead_write_format,
        dead_write_baseline,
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
    "Usage: af-adr-lint [--staged | --base <git-ref> | --diff <range> | --diff-file <path>] [--repo-root <dir>] [--check-manifests] [--check-design-tokens] [--check-repo-guards] [--repo-guards-base <git-ref>] [--check-pending-zero] [--check-vertical-slice] [--no-vertical-slice-dod] [--check-dead-writes] [--dead-write-mode count|ratchet] [--dead-write-format text|json] [--dead-write-baseline <path>] [--allow-legacy-ts]\n       af-adr-lint --check-dead-writes [--dead-write-base <git-ref>] [--dead-write-mode count|ratchet] [--dead-write-format text|json] [--dead-write-baseline <path>] [--repo-root <dir>]\n       af-adr-lint --print-design-token-baseline [--repo-root <dir>]\n       af-adr-lint --print-doc-ref-pending [--repo-root <dir>]\n       af-adr-lint --print-provider-name-pending [--repo-root <dir>]\n       af-adr-lint --print-dead-write-baseline [--repo-root <dir>]"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn no_vertical_slice_dod_requires_diff_file_only() {
        for bad in [
            vec!["--no-vertical-slice-dod"],
            vec!["--staged", "--no-vertical-slice-dod"],
            vec!["--base", "origin/main", "--no-vertical-slice-dod"],
            vec!["--diff", "HEAD~1..HEAD", "--no-vertical-slice-dod"],
            vec![
                "--diff-file",
                "patch.diff",
                "--check-vertical-slice",
                "--no-vertical-slice-dod",
            ],
        ] {
            let err = match parse_args(&args(&bad)) {
                Ok(_) => panic!("expected error for {bad:?}"),
                Err(err) => err,
            };
            assert!(
                err.contains("--no-vertical-slice-dod"),
                "unexpected error for {bad:?}: {err}"
            );
        }

        let ok = parse_args(&args(&[
            "--diff-file",
            "patch.diff",
            "--no-vertical-slice-dod",
        ]))
        .expect("diff-file with --no-vertical-slice-dod should parse");
        match ok {
            CliAction::Run(cfg) => assert!(cfg.skip_vertical_slice_dod),
            _ => panic!("expected CliAction::Run"),
        }
    }
}
