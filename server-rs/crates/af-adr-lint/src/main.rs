#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use af_adr_lint::diff::DiffSource;
use af_adr_lint::{LintConfig, run_lint};

enum CliAction {
    Help,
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
    let mut allow_legacy_ts = env::var("ADR_ALLOW_LEGACY_TS").as_deref() == Ok("1");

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
            "--allow-legacy-ts" => {
                allow_legacy_ts = true;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
        i += 1;
    }

    if diff_source.is_none() && !check_manifests {
        return Err("missing mode flag".to_string());
    }

    let resolved_root = match repo_root {
        Some(path) => path,
        None => env::current_dir()
            .map_err(|err| format!("failed to resolve current directory: {err}"))?,
    };

    Ok(CliAction::Run(LintConfig {
        repo_root: resolved_root,
        diff_source,
        check_manifests,
        allow_legacy_ts,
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
    "Usage: af-adr-lint [--staged | --base <git-ref> | --diff <range> | --diff-file <path>] [--repo-root <dir>] [--check-manifests] [--allow-legacy-ts]"
}
