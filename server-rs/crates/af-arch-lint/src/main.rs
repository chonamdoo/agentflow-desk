#![forbid(unsafe_code)]

mod modal_close;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use af_adr_lint::diff::DiffSource;
use af_arch_lint::agy_terms::{AgyCheckMode, run_agy_terms_check};
use af_arch_lint::backtest::{
    BacktestOptions, DEFAULT_BACKTEST_COMMITS, DEFAULT_MAX_PER_COMMIT_DIFF_BYTES,
    DEFAULT_MAX_TOTAL_DIFF_BYTES, DismissalStats, run_backtest,
};
use af_arch_lint::baseline::load_baseline;
use af_arch_lint::bootstrap::{build_bootstrap_plan_with_fixtures_rel, write_bootstrap_files};
use af_arch_lint::check::{
    CheckOptions, collect_active_full_violations, resolve_contained_baseline_path, run_check,
};
use af_arch_lint::glob::normalize_posix_path;
use af_arch_lint::routing_boundary::{ROUTING_BOUNDARY_RULE_ID, run_routing_boundary_check};
use af_arch_lint::rust_module_graph::{build_rust_module_graph, format_graph_payload_sorted_json};
use af_arch_lint::schema::validate_config;
use af_arch_lint::toml_io::parse_rules_toml;
use serde_json::json;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        print_usage();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "bootstrap" => cmd_bootstrap(&args[1..]),
        "check" => cmd_check(&args[1..]),
        "backtest" => cmd_backtest(&args[1..]),
        "baseline" => cmd_baseline(&args[1..]),
        "agy-check" => cmd_agy_check(&args[1..]),
        "gpui-modal-ids" if args.len() == 1 => modal_close::run(),
        "routing-check" => cmd_routing_check(&args[1..]),
        "rust-module-graph" => cmd_rust_module_graph(&args[1..]),
        other => {
            eprintln!("af-arch-lint: unknown subcommand '{other}'");
            print_usage();
            ExitCode::from(2)
        }
    }
}

fn cmd_bootstrap(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut dry_run = false;
    let mut out_path: Option<PathBuf> = None;
    let mut baseline_out: Option<PathBuf> = None;
    let mut fixtures_dir: Option<PathBuf> = None;
    let mut format = "text".to_string();

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            "--out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint: --out requires a path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--baseline-out" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint: --baseline-out requires a path");
                    return ExitCode::from(2);
                };
                baseline_out = Some(PathBuf::from(val));
                i += 2;
            }
            "--fixtures-dir" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint: --fixtures-dir requires a path");
                    return ExitCode::from(2);
                };
                fixtures_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--format" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint: --format requires text or json");
                    return ExitCode::from(2);
                };
                format = val.clone();
                i += 2;
            }
            other => {
                eprintln!("af-arch-lint bootstrap: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let repo_root = fs::canonicalize(&repo_root).unwrap_or(repo_root);
    let fixtures_rel = match &fixtures_dir {
        Some(dir) if dir.is_absolute() => {
            let stripped = dir
                .strip_prefix(&repo_root)
                .ok()
                .map(|p| normalize_posix_path(&p.to_string_lossy()))
                .filter(|s| !s.is_empty());
            match stripped {
                Some(s) => s,
                None => {
                    eprintln!(
                        "af-arch-lint bootstrap: --fixtures-dir must reside inside --repo-root"
                    );
                    return ExitCode::from(2);
                }
            }
        }
        Some(dir) => {
            let candidate = if let Ok(canon) = fs::canonicalize(dir)
                && let Ok(stripped) = canon.strip_prefix(&repo_root)
            {
                stripped.to_path_buf()
            } else {
                dir.clone()
            };
            normalize_posix_path(&candidate.to_string_lossy())
        }
        None => ".agent-flow/fixtures".to_string(),
    };

    let plan = match build_bootstrap_plan_with_fixtures_rel(&repo_root, &fixtures_rel) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("af-arch-lint bootstrap: {err}");
            return ExitCode::from(2);
        }
    };

    let config_target = out_path.unwrap_or_else(|| repo_root.join(".agent-flow/arch-rules.toml"));
    let baseline_target =
        baseline_out.unwrap_or_else(|| repo_root.join(".agent-flow/arch-baseline.json"));
    let fixtures_target = fixtures_dir.unwrap_or_else(|| repo_root.join(&fixtures_rel));

    if !dry_run
        && let Err(err) = write_bootstrap_files(
            &repo_root,
            &plan,
            &config_target,
            &baseline_target,
            &fixtures_target,
        )
    {
        eprintln!("af-arch-lint bootstrap: {err}");
        return ExitCode::from(2);
    }

    if format == "json" {
        let payload = json!({
            "dryRun": dry_run,
            "configPath": config_target.display().to_string(),
            "baselinePath": baseline_target.display().to_string(),
            "fixturesDir": fixtures_target.display().to_string(),
            "discovery": plan.discovery,
            "configToml": plan.config_toml,
            "baseline": plan.baseline,
            "ciWorkflowYaml": plan.ci_workflow_yaml,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        println!(
            "af-arch-lint bootstrap ({}): default_branch={}, ecosystems={}, rules={}, baseline_entries={}",
            if dry_run { "dry-run" } else { "written" },
            plan.discovery.default_branch,
            plan.discovery.ecosystems.len(),
            plan.config.rules.len(),
            plan.baseline.entries.len()
        );
        for eco in &plan.discovery.ecosystems {
            println!(
                "  ecosystem={} manifests={} suggested_slot={} protocol={}",
                eco.ecosystem,
                eco.manifests.len(),
                eco.suggested_slot,
                eco.suggested_protocol
            );
        }
    }

    ExitCode::SUCCESS
}

fn cmd_check(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut config_path: Option<PathBuf> = None;
    let mut diff_source: Option<DiffSource> = None;
    let mut allow_policy_update = false;
    let mut format = "text".to_string();

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint check: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--config" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint check: --config requires a path");
                    return ExitCode::from(2);
                };
                config_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--base" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint check: --base requires a git ref");
                    return ExitCode::from(2);
                };
                diff_source = Some(DiffSource::Base(val.clone()));
                i += 2;
            }
            "--diff" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint check: --diff requires a git range");
                    return ExitCode::from(2);
                };
                diff_source = Some(DiffSource::Range(val.clone()));
                i += 2;
            }
            "--staged" => {
                diff_source = Some(DiffSource::Staged);
                i += 1;
            }
            "--diff-file" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint check: --diff-file requires a path");
                    return ExitCode::from(2);
                };
                diff_source = Some(DiffSource::DiffFile(PathBuf::from(val)));
                i += 2;
            }
            "--allow-policy-update" => {
                allow_policy_update = true;
                i += 1;
            }
            "--format" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint check: --format requires text or json");
                    return ExitCode::from(2);
                };
                format = val.clone();
                i += 2;
            }
            other => {
                eprintln!("af-arch-lint check: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let resolved_config =
        config_path.unwrap_or_else(|| repo_root.join(".agent-flow/arch-rules.toml"));

    match run_check(&CheckOptions {
        repo_root,
        config_path: resolved_config,
        diff_source,
        allow_policy_update,
    }) {
        Ok(report) => {
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string())
                );
            } else {
                for v in &report.violations {
                    println!("{v}");
                }
                if report.blocking_count == 0 {
                    println!(
                        "af-arch-lint: PASS (fixtures_verified={}, blocking=0, shadow={}, baselined={})",
                        report.fixture_verification.verified_rules,
                        report.shadow_count,
                        report.baselined_count
                    );
                } else {
                    eprintln!(
                        "af-arch-lint: FAIL (blocking={}, shadow={}, baselined={})",
                        report.blocking_count, report.shadow_count, report.baselined_count
                    );
                }
            }
            ExitCode::from(report.exit_code as u8)
        }
        Err(err) => {
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "error": { "code": err.code, "message": err.message },
                        "exitCode": 2,
                    }))
                    .unwrap_or_else(|_| "{}".to_string())
                );
            } else {
                eprintln!("af-arch-lint: {err}");
            }
            ExitCode::from(2)
        }
    }
}

fn cmd_backtest(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut config_path: Option<PathBuf> = None;
    let mut commits = DEFAULT_BACKTEST_COMMITS;
    let mut max_total_diff_bytes = DEFAULT_MAX_TOTAL_DIFF_BYTES;
    let mut max_per_commit_diff_bytes = DEFAULT_MAX_PER_COMMIT_DIFF_BYTES;
    let mut branch: Option<String> = None;
    let mut dismissals_path: Option<PathBuf> = None;
    let mut format = "json".to_string();

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint backtest: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--config" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint backtest: --config requires a path");
                    return ExitCode::from(2);
                };
                config_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--commits" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint backtest: --commits requires an integer");
                    return ExitCode::from(2);
                };
                commits = match val.parse::<usize>() {
                    Ok(n) if n > 0 => n,
                    _ => {
                        eprintln!("af-arch-lint backtest: invalid --commits '{val}'");
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--max-total-diff-bytes" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint backtest: --max-total-diff-bytes requires an integer");
                    return ExitCode::from(2);
                };
                max_total_diff_bytes = match val.parse::<usize>() {
                    Ok(n) if n > 0 => n,
                    _ => {
                        eprintln!("af-arch-lint backtest: invalid --max-total-diff-bytes '{val}'");
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--max-per-commit-diff-bytes" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!(
                        "af-arch-lint backtest: --max-per-commit-diff-bytes requires an integer"
                    );
                    return ExitCode::from(2);
                };
                max_per_commit_diff_bytes = match val.parse::<usize>() {
                    Ok(n) if n > 0 => n,
                    _ => {
                        eprintln!(
                            "af-arch-lint backtest: invalid --max-per-commit-diff-bytes '{val}'"
                        );
                        return ExitCode::from(2);
                    }
                };
                i += 2;
            }
            "--branch" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint backtest: --branch requires a ref");
                    return ExitCode::from(2);
                };
                branch = Some(val.clone());
                i += 2;
            }
            "--dismissals-json" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint backtest: --dismissals-json requires a path");
                    return ExitCode::from(2);
                };
                dismissals_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--format" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint backtest: --format requires json or text");
                    return ExitCode::from(2);
                };
                format = val.clone();
                i += 2;
            }
            other => {
                eprintln!("af-arch-lint backtest: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    let resolved_config =
        config_path.unwrap_or_else(|| repo_root.join(".agent-flow/arch-rules.toml"));
    let raw_toml = match fs::read_to_string(&resolved_config) {
        Ok(s) => s,
        Err(err) => {
            eprintln!(
                "af-arch-lint backtest: failed to read {}: {err}",
                resolved_config.display()
            );
            return ExitCode::from(2);
        }
    };
    let config = match parse_rules_toml(&raw_toml) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("af-arch-lint backtest: {err}");
            return ExitCode::from(2);
        }
    };
    if let Err(err) = validate_config(&config) {
        eprintln!("af-arch-lint backtest: {err}");
        return ExitCode::from(2);
    }

    let dismissal_counts: BTreeMap<String, DismissalStats> = if let Some(path) = dismissals_path {
        let raw = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) => {
                eprintln!(
                    "af-arch-lint backtest: failed to read {}: {err}",
                    path.display()
                );
                return ExitCode::from(2);
            }
        };
        match serde_json::from_str(&raw) {
            Ok(m) => m,
            Err(err) => {
                eprintln!("af-arch-lint backtest: invalid dismissals JSON: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        BTreeMap::new()
    };

    let options = BacktestOptions {
        branch,
        max_commits: commits,
        max_total_diff_bytes,
        max_per_commit_diff_bytes,
        provenance: "git_history",
        dismissal_counts,
    };

    match run_backtest(&repo_root, &config, &options) {
        Ok(report) => {
            if format == "text" {
                println!(
                    "af-arch-lint backtest: commits={}/{}, diffBytes={}/{}, truncated={}, llmCallsUsed={}, proposals={}",
                    report.commits_analyzed,
                    report.commits_requested,
                    report.total_diff_bytes_scanned,
                    report.max_total_diff_bytes,
                    report.truncated,
                    report.llm_calls_used,
                    report.proposals.len()
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string())
                );
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("af-arch-lint backtest: {err}");
            ExitCode::from(2)
        }
    }
}

fn cmd_baseline(args: &[String]) -> ExitCode {
    let mut repo_root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut config_path: Option<PathBuf> = None;
    let mut prune = false;
    let mut dry_run = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint baseline: --repo-root requires a path");
                    return ExitCode::from(2);
                };
                repo_root = PathBuf::from(val);
                i += 2;
            }
            "--config" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint baseline: --config requires a path");
                    return ExitCode::from(2);
                };
                config_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--prune" => {
                prune = true;
                i += 1;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            other => {
                eprintln!("af-arch-lint baseline: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
    }

    if !prune {
        eprintln!("af-arch-lint baseline: specify --prune");
        return ExitCode::from(2);
    }

    let resolved_config =
        config_path.unwrap_or_else(|| repo_root.join(".agent-flow/arch-rules.toml"));
    let raw_toml = match fs::read_to_string(&resolved_config) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("af-arch-lint baseline: failed to read config: {err}");
            return ExitCode::from(2);
        }
    };
    let config = match parse_rules_toml(&raw_toml) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("af-arch-lint baseline: {err}");
            return ExitCode::from(2);
        }
    };
    if let Err(err) = validate_config(&config) {
        eprintln!("af-arch-lint baseline: {err}");
        return ExitCode::from(2);
    }

    let baseline_path = match resolve_contained_baseline_path(&repo_root, &config) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("af-arch-lint baseline: {err}");
            return ExitCode::from(2);
        }
    };
    let current = match load_baseline(&baseline_path) {
        Ok(b) => b,
        Err(err) => {
            eprintln!("af-arch-lint baseline: {err}");
            return ExitCode::from(2);
        }
    };
    let active = match collect_active_full_violations(&repo_root, &config) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("af-arch-lint baseline: {err}");
            return ExitCode::from(2);
        }
    };

    let (pruned, removed) = current.prune(&active);
    let serialized = match pruned.to_pretty_json() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("af-arch-lint baseline: {err}");
            return ExitCode::from(2);
        }
    };

    if !dry_run && let Err(err) = fs::write(&baseline_path, &serialized) {
        eprintln!(
            "af-arch-lint baseline: failed to write {}: {err}",
            baseline_path.display()
        );
        return ExitCode::from(2);
    }

    println!(
        "af-arch-lint baseline prune ({}): removed={}, remaining={}, sha256={}",
        if dry_run { "dry-run" } else { "written" },
        removed,
        pruned.entries.len(),
        pruned.sha256
    );
    ExitCode::SUCCESS
}

fn cmd_agy_check(args: &[String]) -> ExitCode {
    let (mut group, mut mode_raw, mut rule_id, mut target, mut i) = (None, None, None, None, 0);
    while i < args.len() {
        match args[i].as_str() {
            f @ ("--group" | "--mode" | "--rule") => {
                let Some(val) = args.get(i + 1) else {
                    return fail_agy_check(&format!("{f} requires a value"));
                };
                match f {
                    "--group" => group = Some(val.as_str()),
                    "--mode" => mode_raw = Some(val.as_str()),
                    _ => rule_id = Some(val.as_str()),
                }
                i += 2;
            }
            o if o.starts_with('-') => return fail_agy_check(&format!("unknown option '{o}'")),
            a if target.is_none() => {
                target = Some(PathBuf::from(a));
                i += 1;
            }
            extra => return fail_agy_check(&format!("unexpected argument '{extra}'")),
        }
    }
    let res = mode_raw
        .ok_or_else(|| "--mode is required".to_string())
        .and_then(|m| AgyCheckMode::parse(m, group))
        .and_then(|mode| {
            let rule = rule_id
                .map(str::to_string)
                .or_else(|| env::var("AF_ARCH_RULE_ID").ok())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| mode.default_rule_id().to_string());
            let dir = target.unwrap_or_else(|| PathBuf::from("."));
            let payload = run_agy_terms_check(&dir, &rule, mode)?;
            serde_json::to_string(&payload).map_err(|e| format!("serialize payload: {e}"))
        });
    match res {
        Ok(json) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err(err) => fail_agy_check(&err),
    }
}

fn fail_agy_check(msg: &str) -> ExitCode {
    eprintln!("af-arch-lint agy-check: {msg}");
    ExitCode::from(2)
}

fn cmd_routing_check(args: &[String]) -> ExitCode {
    let mut rule_id: Option<&str> = None;
    let mut target: Option<PathBuf> = None;
    let mut strict = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rule" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("af-arch-lint routing-check: --rule requires a value");
                    return ExitCode::from(2);
                };
                rule_id = Some(val.as_str());
                i += 2;
            }
            "--strict" => {
                strict = true;
                i += 1;
            }
            o if o.starts_with('-') => {
                eprintln!("af-arch-lint routing-check: unknown option '{o}'");
                return ExitCode::from(2);
            }
            a if target.is_none() => {
                target = Some(PathBuf::from(a));
                i += 1;
            }
            extra => {
                eprintln!("af-arch-lint routing-check: unexpected argument '{extra}'");
                return ExitCode::from(2);
            }
        }
    }
    let rule = rule_id
        .map(str::to_string)
        .or_else(|| env::var("AF_ARCH_RULE_ID").ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| ROUTING_BOUNDARY_RULE_ID.to_string());
    let dir = target.unwrap_or_else(|| PathBuf::from("."));
    let payload = match run_routing_boundary_check(&dir, &rule) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("af-arch-lint routing-check: {err}");
            return ExitCode::from(2);
        }
    };
    let json = match serde_json::to_string(&payload) {
        Ok(j) => j,
        Err(err) => {
            eprintln!("af-arch-lint routing-check: serialize payload: {err}");
            return ExitCode::from(2);
        }
    };
    println!("{json}");
    if strict && !payload.violations.is_empty() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn cmd_rust_module_graph(args: &[String]) -> ExitCode {
    let (target_dir, extra_roots) = if let Some((last, rest)) = args.split_last() {
        (PathBuf::from(last), rest.to_vec())
    } else {
        let dir = env::var("AF_ARCH_TARGET_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ".".to_string());
        (PathBuf::from(dir), Vec::new())
    };
    match build_rust_module_graph(&target_dir, &extra_roots) {
        Ok(payload) => {
            println!("{}", format_graph_payload_sorted_json(&payload));
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("af-arch-lint rust-module-graph: {err}");
            ExitCode::from(2)
        }
    }
}

fn print_usage() {
    eprintln!("Usage:");
    eprintln!(
        "  af-arch-lint bootstrap --repo-root <dir> [--dry-run] [--out <toml>] [--baseline-out <json>] [--fixtures-dir <dir>] [--format text|json]"
    );
    eprintln!(
        "  af-arch-lint check --repo-root <dir> --config <toml> [--base <ref> | --diff <range> | --staged | --diff-file <path>] [--allow-policy-update] [--format text|json]"
    );
    eprintln!(
        "  af-arch-lint backtest --repo-root <dir> --config <toml> [--commits <N>] [--max-total-diff-bytes <B>] [--max-per-commit-diff-bytes <B>] [--branch <ref>] [--dismissals-json <path>] [--format json|text]"
    );
    eprintln!("  af-arch-lint baseline --repo-root <dir> --config <toml> --prune [--dry-run]");
    eprintln!(
        "  af-arch-lint agy-check --mode <fs|keychain|launch-site|subcommand|forbidden-flags> [--group <argv|credential>] [--rule <id>] [<target_dir>]"
    );
    eprintln!("  af-arch-lint gpui-modal-ids < sources.json");
    eprintln!("  af-arch-lint routing-check [--rule <id>] [--strict] [<target_dir>]");
    eprintln!("  af-arch-lint rust-module-graph [<extra_root>...] [<target_dir>]");
}
