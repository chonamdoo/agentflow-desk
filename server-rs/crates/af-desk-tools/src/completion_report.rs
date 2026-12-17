use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-tools/src/completion_report.rs and its completion-report subcommand in server-rs/crates/af-desk-tools/src/lib.rs and src/main.rs once hosted CI resumes and main branch protection enforces the same checks (ADR-0035 §6.5).";

pub const SCHEMA_VERSION: u32 = 2;
const DEFAULT_BASE_REF: &str = "origin/main";
const EMPTY_RANGE_LOG_PAYLOAD: &str = "status=empty_range\nreason=base_sha_equals_commit_sha\n";
const RUNNER_BIN_NAME: &str = "af-journey-runner";
const SERVER_BIN_NAME: &str = "af-desk-server";
const UNRUN_TESTS_PENDING_REL: &str = "tools/ci-unrun-tests-pending.txt";
const JOURNEYS_DIR_REL: &str = "tests/journeys";
const REDLIST_DIR_REL: &str = "tests/journeys-redlist";
const TEMPLATE_JOURNEY_FILE: &str = "TEMPLATE.journey.json";
const NOT_RUN_LOG_PAYLOAD: &str = "status=not_run\nreason=build_server_and_runner_failed\n";
const USAGE: &str = "Usage: af-desk-tools completion-report [--repo-root <dir>] [--base <git-ref>] [--out <file>] [--runner-bin <path>] [--server-bin <path>] [--strict]";

pub const NORMALIZATION_RULES: &[&str] = &[
    "hash_input=exit_code_plus_signal_plus_normalized_stdout_and_stderr",
    "line_endings=crlf_and_cr_to_lf",
    "strip_cargo_progress_lines_on_cargo_stderr_only",
    "replace_ephemeral_result_sha256_with_ordinal_placeholder_<ephemeral-sha256-N>",
    "replace_uuids_with_ordinal_placeholder_<uuid-N>",
    "replace_iso8601_timestamps_with_ordinal_placeholder_<ts-N>",
    "replace_loopback_ports_with_ordinal_placeholder_<port-N>",
    "replace_temp_paths_with_ordinal_placeholder_<tmp-path-N>",
    "trim_trailing_blank_lines",
    "cross_machine_diff_exclude=environment",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportOptions {
    pub repo_root: Option<PathBuf>,
    pub base_ref: String,
    pub out_path: Option<PathBuf>,
    pub runner_bin: Option<PathBuf>,
    pub server_bin: Option<PathBuf>,
    pub cargo_target_dir: Option<PathBuf>,
    pub strict: bool,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            repo_root: None,
            base_ref: DEFAULT_BASE_REF.to_string(),
            out_path: None,
            runner_bin: None,
            server_bin: None,
            cargo_target_dir: None,
            strict: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: String,
    pub display_command: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub is_cargo_command: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: i32,
    pub terminated_by_signal: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[cfg(test)]
impl CommandOutput {
    fn exited(exit_code: i32, stdout: impl Into<String>, stderr: impl Into<String>) -> Self {
        Self {
            exit_code,
            terminated_by_signal: None,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    fn signaled(signal: i32, stdout: impl Into<String>, stderr: impl Into<String>) -> Self {
        Self {
            exit_code: 128 + signal,
            terminated_by_signal: Some(signal),
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }
}

impl CommandOutput {
    pub fn succeeded(&self) -> bool {
        self.terminated_by_signal.is_none() && self.exit_code == 0
    }
}

pub trait CommandRunner {
    fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String>;
}

pub struct ProcessCommandRunner;

impl CommandRunner for ProcessCommandRunner {
    fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
        let output = Command::new(&spec.program)
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .output()
            .map_err(|err| format!("failed to execute {}: {err}", spec.display_command))?;
        let (exit_code, terminated_by_signal) = decode_exit_status(output.status);
        Ok(CommandOutput {
            exit_code,
            terminated_by_signal,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[cfg(unix)]
fn decode_exit_status(status: std::process::ExitStatus) -> (i32, Option<i32>) {
    use std::os::unix::process::ExitStatusExt;
    match status.code() {
        Some(code) => (code, None),
        None => {
            let signal = status.signal();
            (signal.map(|sig| 128 + sig).unwrap_or(2), signal)
        }
    }
}

#[cfg(not(unix))]
fn decode_exit_status(status: std::process::ExitStatus) -> (i32, Option<i32>) {
    match status.code() {
        Some(code) => (code, None),
        None => (2, None),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentInfo {
    pub os: String,
    pub arch: String,
    pub rustc_version: String,
    pub runner_bin: String,
    pub server_bin: String,
    pub runner_bin_sha256: Option<String>,
    pub server_bin_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRecord {
    pub id: String,
    pub command: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub log_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedlistRecord {
    pub path: String,
    pub command: String,
    pub exit_code: Option<i32>,
    pub outcome: String,
    pub log_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSummary {
    pub commands_total: usize,
    pub commands_passed: usize,
    pub commands_failed: usize,
    pub commands_not_run: usize,
    pub journeys_total: usize,
    pub journeys_passed: usize,
    pub journeys_failed: usize,
    pub journeys_not_run: usize,
    pub redlist_count: usize,
    pub redlist_still_red: usize,
    pub redlist_unexpected_pass: usize,
    pub redlist_harness_error: usize,
    pub redlist_not_run: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionReport {
    pub schema_version: u32,
    pub commit_sha: String,
    pub tree_sha: String,
    pub base_ref: String,
    pub base_sha: String,
    pub environment: EnvironmentInfo,
    pub runner_bin_override: Option<String>,
    pub server_bin_override: Option<String>,
    pub ci_unrun_tests_pending_lines: usize,
    pub policy_model_output_sha256: String,
    pub redlist_count: usize,
    pub normalization_rules: Vec<String>,
    pub commands: Vec<CommandRecord>,
    pub redlist: Vec<RedlistRecord>,
    pub summary: ReportSummary,
}

pub fn parse_args(args: &[String]) -> Result<Option<ReportOptions>, String> {
    let mut opts = ReportOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(None),
            "--repo-root" => {
                opts.repo_root = Some(PathBuf::from(take_value(args, &mut i, "--repo-root")?));
            }
            "--base" => {
                opts.base_ref = take_value(args, &mut i, "--base")?;
            }
            "--out" => {
                opts.out_path = Some(PathBuf::from(take_value(args, &mut i, "--out")?));
            }
            "--runner-bin" => {
                opts.runner_bin = Some(PathBuf::from(take_value(args, &mut i, "--runner-bin")?));
            }
            "--server-bin" => {
                opts.server_bin = Some(PathBuf::from(take_value(args, &mut i, "--server-bin")?));
            }
            "--strict" => {
                opts.strict = true;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    Ok(Some(opts))
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    let Some(val) = args.get(*index) else {
        return Err(format!("{flag} requires a value"));
    };
    if val.is_empty() {
        return Err(format!("{flag} value must not be empty"));
    }
    Ok(val.clone())
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let options = match parse_args(args) {
        Ok(Some(opts)) => opts,
        Ok(None) => {
            let _ = writeln!(stdout, "{USAGE}");
            let _ = writeln!(
                stdout,
                "Normalization rules: {}",
                NORMALIZATION_RULES.join(", ")
            );
            return 0;
        }
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            let _ = writeln!(stderr, "{USAGE}");
            return 2;
        }
    };

    let options = ReportOptions {
        cargo_target_dir: env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .filter(|dir| !dir.as_os_str().is_empty()),
        ..options
    };
    let mut runner = ProcessCommandRunner;
    run_cli_with_runner(&options, &mut runner, stdout, stderr)
}

pub fn run_cli_with_runner(
    options: &ReportOptions,
    runner: &mut dyn CommandRunner,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    match generate_and_write_report(options, runner) {
        Ok((report, out_path)) => {
            let _ = writeln!(
                stdout,
                "completion-report written: {} (commit={}, base_sha={}, commands={}/{}, not_run={}, journeys={}/{}, redlist={})",
                out_path.display(),
                report.commit_sha,
                report.base_sha,
                report.summary.commands_passed,
                report.summary.commands_total,
                report.summary.commands_not_run,
                report.summary.journeys_passed,
                report.summary.journeys_total,
                report.redlist_count,
            );
            if lint_range_empty(&report) {
                let _ = writeln!(
                    stderr,
                    "WARNING: lint diff range {}..HEAD is empty (base_sha == commit_sha); lint recorded as empty_range, not passed. For a merge commit already on the base branch, rerun with --base HEAD^1",
                    report.base_sha
                );
            }
            if build_failed(&report) {
                let _ = writeln!(
                    stderr,
                    "ERROR: build_server_and_runner failed; journeys and redlist were recorded as not_run"
                );
                return 1;
            }
            if options.strict && has_blocking_failure(&report) {
                let _ = writeln!(
                    stderr,
                    "ERROR: completion-report strict check failed (blocking command, regression journey floor, or redlist gate failed)"
                );
                return 1;
            }
            0
        }
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            2
        }
    }
}

pub fn lint_range_empty(report: &CompletionReport) -> bool {
    report
        .commands
        .iter()
        .any(|cmd| cmd.id == "lint" && cmd.status == "empty_range")
}

pub fn build_failed(report: &CompletionReport) -> bool {
    report
        .commands
        .iter()
        .any(|cmd| cmd.id == "build_server_and_runner" && cmd.exit_code != Some(0))
}

pub fn has_blocking_failure(report: &CompletionReport) -> bool {
    let core_failed = report.commands.iter().any(|cmd| {
        matches!(
            cmd.id.as_str(),
            "lint" | "policy_model" | "check_model_drift" | "build_server_and_runner"
        ) && cmd.exit_code != Some(0)
    });
    let regression_journey_failed = report.commands.iter().any(|cmd| {
        cmd.id.starts_with("journey:tests/journeys/regression/")
            && (cmd.status != "executed" || cmd.exit_code != Some(0))
    });
    let redlist_failed = report
        .redlist
        .iter()
        .any(|entry| entry.exit_code != Some(0));
    core_failed || regression_journey_failed || redlist_failed
}

pub fn default_output_path(commit_sha: &str) -> PathBuf {
    let short: String = commit_sha.chars().take(12).collect();
    let suffix = if short.is_empty() {
        "unknown".to_string()
    } else {
        short
    };
    env::temp_dir().join(format!("af-completion-report-{suffix}.json"))
}

pub fn generate_and_write_report(
    options: &ReportOptions,
    runner: &mut dyn CommandRunner,
) -> Result<(CompletionReport, PathBuf), String> {
    let report = generate_report(options, runner)?;
    let out_path = options
        .out_path
        .clone()
        .unwrap_or_else(|| default_output_path(&report.commit_sha));
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "failed to create output directory {}: {err}",
                parent.display()
            )
        })?;
    }
    let mut rendered =
        serde_json::to_string_pretty(&report).map_err(|err| format!("serialize report: {err}"))?;
    rendered.push('\n');
    fs::write(&out_path, rendered)
        .map_err(|err| format!("failed to write report to {}: {err}", out_path.display()))?;
    Ok((report, out_path))
}

pub fn generate_report(
    options: &ReportOptions,
    runner: &mut dyn CommandRunner,
) -> Result<CompletionReport, String> {
    generate_scoped_report(options, runner, None)
}

pub(crate) fn generate_scoped_report(
    options: &ReportOptions,
    runner: &mut dyn CommandRunner,
    regressions: Option<Vec<String>>,
) -> Result<CompletionReport, String> {
    let repo_root = resolve_repo_root(options.repo_root.as_deref())?;
    ensure_clean_working_tree(&repo_root)?;

    let commit_sha = run_git_trimmed(&repo_root, &["rev-parse", "HEAD"])?;
    let tree_sha = run_git_trimmed(&repo_root, &["rev-parse", "HEAD^{tree}"])?;
    let base_sha = run_git_trimmed(&repo_root, &["merge-base", &options.base_ref, "HEAD"])?;
    let rustc_version = collect_rustc_version(&repo_root)?;
    let ci_unrun_tests_pending_lines = count_file_lines(&repo_root.join(UNRUN_TESTS_PENDING_REL))?;

    let (journey_files, redlist_files) = match regressions {
        Some(paths) => (paths, Vec::new()),
        None => (
            collect_journey_rel_paths(&repo_root, JOURNEYS_DIR_REL)?,
            collect_journey_rel_paths(&repo_root, REDLIST_DIR_REL)?,
        ),
    };

    let runner_bin_override = options
        .runner_bin
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    let server_bin_override = options
        .server_bin
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());

    let runner_bin = resolve_bin_target(
        &repo_root,
        options.cargo_target_dir.as_deref(),
        options.runner_bin.as_deref(),
        RUNNER_BIN_NAME,
    );
    let server_bin = resolve_bin_target(
        &repo_root,
        options.cargo_target_dir.as_deref(),
        options.server_bin.as_deref(),
        SERVER_BIN_NAME,
    );

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut commands = Vec::new();

    let diff_range = format!("{base_sha}..HEAD");
    let lint_spec = CommandSpec {
        id: "lint".to_string(),
        display_command: format!("sh tools/lint-diff.sh --diff {diff_range}"),
        program: "sh".to_string(),
        args: vec![
            "tools/lint-diff.sh".to_string(),
            "--diff".to_string(),
            diff_range,
        ],
        cwd: repo_root.clone(),
        is_cargo_command: false,
    };
    if base_sha == commit_sha {
        commands.push(CommandRecord {
            id: lint_spec.id,
            command: lint_spec.display_command,
            status: "empty_range".to_string(),
            exit_code: None,
            log_sha256: sha256_hex(EMPTY_RANGE_LOG_PAYLOAD.as_bytes()),
        });
    } else {
        let lint_out = runner.run(&lint_spec)?;
        commands.push(record_command(&lint_spec, &lint_out));
    }

    let policy_spec = CommandSpec {
        id: "policy_model".to_string(),
        display_command:
            "cargo run --quiet --release --manifest-path design/model/Cargo.toml --bin policy_model"
                .to_string(),
        program: cargo.clone(),
        args: vec![
            "run".to_string(),
            "--quiet".to_string(),
            "--release".to_string(),
            "--manifest-path".to_string(),
            "design/model/Cargo.toml".to_string(),
            "--bin".to_string(),
            "policy_model".to_string(),
        ],
        cwd: repo_root.clone(),
        is_cargo_command: true,
    };
    let policy_out = runner.run(&policy_spec)?;
    let policy_model_output_sha256 = hash_policy_model_output(&policy_out);
    commands.push(record_command(&policy_spec, &policy_out));

    let drift_spec = CommandSpec {
        id: "check_model_drift".to_string(),
        display_command: "cargo run --quiet --release --manifest-path design/model/Cargo.toml --bin check_model_drift -- --repo-root . --strict".to_string(),
        program: cargo.clone(),
        args: vec![
            "run".to_string(),
            "--quiet".to_string(),
            "--release".to_string(),
            "--manifest-path".to_string(),
            "design/model/Cargo.toml".to_string(),
            "--bin".to_string(),
            "check_model_drift".to_string(),
            "--".to_string(),
            "--repo-root".to_string(),
            ".".to_string(),
            "--strict".to_string(),
        ],
        cwd: repo_root.clone(),
        is_cargo_command: true,
    };
    let drift_out = runner.run(&drift_spec)?;
    commands.push(record_command(&drift_spec, &drift_out));

    let build_spec = CommandSpec {
        id: "build_server_and_runner".to_string(),
        display_command: "cargo build --quiet --locked --manifest-path server-rs/Cargo.toml -p af-desk-server -p af-journey-runner".to_string(),
        program: cargo,
        args: vec![
            "build".to_string(),
            "--quiet".to_string(),
            "--locked".to_string(),
            "--manifest-path".to_string(),
            "server-rs/Cargo.toml".to_string(),
            "-p".to_string(),
            "af-desk-server".to_string(),
            "-p".to_string(),
            "af-journey-runner".to_string(),
        ],
        cwd: repo_root.clone(),
        is_cargo_command: true,
    };
    let build_out = runner.run(&build_spec)?;
    let build_ok = build_out.succeeded();
    commands.push(record_command(&build_spec, &build_out));
    let (runner_bin_sha256, server_bin_sha256) = if build_ok {
        (file_sha256(&runner_bin.path), file_sha256(&server_bin.path))
    } else {
        (None, None)
    };
    let environment = EnvironmentInfo {
        os: env::consts::OS.to_string(),
        arch: env::consts::ARCH.to_string(),
        rustc_version,
        runner_bin: runner_bin.path.to_string_lossy().into_owned(),
        server_bin: server_bin.path.to_string_lossy().into_owned(),
        runner_bin_sha256,
        server_bin_sha256,
    };

    let not_run_sha256 = sha256_hex(NOT_RUN_LOG_PAYLOAD.as_bytes());
    let mut journeys_passed = 0usize;
    let mut journeys_failed = 0usize;
    let mut journeys_not_run = 0usize;
    for rel_path in &journey_files {
        let display_command = format_journey_display_command(
            &runner_bin.display,
            &server_bin.display,
            false,
            rel_path,
        );
        let id = format!("journey:{rel_path}");
        if !build_ok {
            journeys_not_run += 1;
            commands.push(record_not_run_command(id, display_command, &not_run_sha256));
            continue;
        }
        let spec = CommandSpec {
            id,
            display_command,
            program: runner_bin.path.to_string_lossy().into_owned(),
            args: vec![
                "run".to_string(),
                "--tier".to_string(),
                "fake".to_string(),
                "--server-bin".to_string(),
                server_bin.path.to_string_lossy().into_owned(),
                "--only".to_string(),
                rel_path.clone(),
            ],
            cwd: repo_root.clone(),
            is_cargo_command: false,
        };
        let out = runner.run(&spec)?;
        if out.succeeded() {
            journeys_passed += 1;
        } else {
            journeys_failed += 1;
        }
        commands.push(record_command(&spec, &out));
    }

    let mut redlist = Vec::with_capacity(redlist_files.len());
    let mut redlist_still_red = 0usize;
    let mut redlist_unexpected_pass = 0usize;
    let mut redlist_harness_error = 0usize;
    let mut redlist_not_run = 0usize;
    for rel_path in &redlist_files {
        let display_command = format_journey_display_command(
            &runner_bin.display,
            &server_bin.display,
            true,
            rel_path,
        );
        let id = format!("redlist:{rel_path}");
        if !build_ok {
            redlist_not_run += 1;
            redlist.push(RedlistRecord {
                path: rel_path.clone(),
                command: display_command.clone(),
                exit_code: None,
                outcome: "not_run".to_string(),
                log_sha256: not_run_sha256.clone(),
            });
            commands.push(record_not_run_command(id, display_command, &not_run_sha256));
            continue;
        }
        let spec = CommandSpec {
            id,
            display_command,
            program: runner_bin.path.to_string_lossy().into_owned(),
            args: vec![
                "run".to_string(),
                "--tier".to_string(),
                "fake".to_string(),
                "--server-bin".to_string(),
                server_bin.path.to_string_lossy().into_owned(),
                "--expect-fail".to_string(),
                "--only".to_string(),
                rel_path.clone(),
            ],
            cwd: repo_root.clone(),
            is_cargo_command: false,
        };
        let out = runner.run(&spec)?;
        let record = record_command(&spec, &out);
        let outcome = classify_redlist_output(&out);
        match outcome {
            "still_red" => redlist_still_red += 1,
            "unexpected_pass" => redlist_unexpected_pass += 1,
            _ => redlist_harness_error += 1,
        }
        redlist.push(RedlistRecord {
            path: rel_path.clone(),
            command: record.command.clone(),
            exit_code: record.exit_code,
            outcome: outcome.to_string(),
            log_sha256: record.log_sha256.clone(),
        });
        commands.push(record);
    }

    ensure_clean_working_tree(&repo_root)?;
    let end_commit_sha = run_git_trimmed(&repo_root, &["rev-parse", "HEAD"])?;
    let end_tree_sha = run_git_trimmed(&repo_root, &["rev-parse", "HEAD^{tree}"])?;
    if end_commit_sha != commit_sha || end_tree_sha != tree_sha {
        return Err(format!(
            "repository HEAD or tree changed during completion report generation (start={commit_sha}/{tree_sha}, end={end_commit_sha}/{end_tree_sha})"
        ));
    }

    let commands_total = commands.len();
    let commands_not_run = commands.iter().filter(|c| c.status != "executed").count();
    let commands_passed = commands.iter().filter(|c| c.exit_code == Some(0)).count();
    let commands_failed = commands_total - commands_passed - commands_not_run;

    let summary = ReportSummary {
        commands_total,
        commands_passed,
        commands_failed,
        commands_not_run,
        journeys_total: journey_files.len(),
        journeys_passed,
        journeys_failed,
        journeys_not_run,
        redlist_count: redlist.len(),
        redlist_still_red,
        redlist_unexpected_pass,
        redlist_harness_error,
        redlist_not_run,
    };

    Ok(CompletionReport {
        schema_version: SCHEMA_VERSION,
        commit_sha,
        tree_sha,
        base_ref: options.base_ref.clone(),
        base_sha,
        environment,
        runner_bin_override,
        server_bin_override,
        ci_unrun_tests_pending_lines,
        policy_model_output_sha256,
        redlist_count: redlist.len(),
        normalization_rules: NORMALIZATION_RULES
            .iter()
            .map(|rule| (*rule).to_string())
            .collect(),
        commands,
        redlist,
        summary,
    })
}

struct BinTarget {
    path: PathBuf,
    display: String,
}

fn resolve_bin_target(
    repo_root: &Path,
    cargo_target_dir: Option<&Path>,
    override_path: Option<&Path>,
    name: &str,
) -> BinTarget {
    if let Some(path) = override_path {
        return BinTarget {
            path: repo_root.join(path),
            display: path.to_string_lossy().into_owned(),
        };
    }
    let target_dir = cargo_target_dir
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| repo_root.join(dir))
        .unwrap_or_else(|| repo_root.join("server-rs/target"));
    BinTarget {
        path: target_dir
            .join("debug")
            .join(format!("{name}{}", env::consts::EXE_SUFFIX)),
        display: name.to_string(),
    }
}

fn file_sha256(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).ok()?;
    Some(lower_hex(&hasher.finalize()))
}

fn format_journey_display_command(
    runner_display: &str,
    server_display: &str,
    expect_fail: bool,
    rel_path: &str,
) -> String {
    let mut parts = vec![
        runner_display.to_string(),
        "run".to_string(),
        "--tier".to_string(),
        "fake".to_string(),
        "--server-bin".to_string(),
        server_display.to_string(),
    ];
    if expect_fail {
        parts.push("--expect-fail".to_string());
    }
    parts.push("--only".to_string());
    parts.push(rel_path.to_string());
    parts.join(" ")
}

fn classify_redlist_output(output: &CommandOutput) -> &'static str {
    if output.terminated_by_signal.is_some() {
        return "harness_error";
    }
    match output.exit_code {
        0 => "still_red",
        1 => "unexpected_pass",
        _ => "harness_error",
    }
}

fn record_command(spec: &CommandSpec, output: &CommandOutput) -> CommandRecord {
    let normalized = normalize_command_log(
        output.exit_code,
        output.terminated_by_signal,
        &output.stdout,
        &output.stderr,
        spec.is_cargo_command,
    );
    CommandRecord {
        id: spec.id.clone(),
        command: spec.display_command.clone(),
        status: "executed".to_string(),
        exit_code: Some(output.exit_code),
        log_sha256: sha256_hex(normalized.as_bytes()),
    }
}

fn record_not_run_command(
    id: String,
    display_command: String,
    not_run_sha256: &str,
) -> CommandRecord {
    CommandRecord {
        id,
        command: display_command,
        status: "not_run".to_string(),
        exit_code: None,
        log_sha256: not_run_sha256.to_string(),
    }
}

fn hash_policy_model_output(output: &CommandOutput) -> String {
    let normalized_stdout = normalize_line_endings(&output.stdout);
    if output.succeeded() {
        sha256_hex(normalized_stdout.as_bytes())
    } else {
        let combined = normalize_command_log(
            output.exit_code,
            output.terminated_by_signal,
            &output.stdout,
            &output.stderr,
            true,
        );
        sha256_hex(combined.as_bytes())
    }
}

#[derive(Default)]
struct NormalizerState {
    ephemeral_sha256s: BTreeMap<String, usize>,
    uuids: BTreeMap<String, usize>,
    timestamps: BTreeMap<String, usize>,
    ports: BTreeMap<String, usize>,
    temp_paths: BTreeMap<String, usize>,
}

impl NormalizerState {
    fn ordinal(map: &mut BTreeMap<String, usize>, key: String) -> usize {
        if let Some(&idx) = map.get(&key) {
            return idx;
        }
        let next = map.len() + 1;
        map.insert(key, next);
        next
    }

    fn normalize_line(&mut self, line: &str) -> String {
        let step1 = self.replace_ephemeral_result_sha256(line);
        let step2 = self.replace_uuids(&step1);
        let step3 = self.replace_iso8601_timestamps(&step2);
        let step4 = self.replace_loopback_ports(&step3);
        self.replace_temp_paths(&step4)
    }

    fn replace_ephemeral_result_sha256(&mut self, input: &str) -> String {
        const MARKER: &str = "\"resultSha256\":\"";
        let mut out = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(pos) = rest.find(MARKER) {
            out.push_str(&rest[..pos]);
            out.push_str(MARKER);
            let after = &rest[pos + MARKER.len()..];
            let bytes = after.as_bytes();
            if bytes.len() >= 65
                && bytes[..64].iter().all(u8::is_ascii_hexdigit)
                && bytes[64] == b'"'
            {
                let ord = Self::ordinal(
                    &mut self.ephemeral_sha256s,
                    after[..64].to_ascii_lowercase(),
                );
                out.push_str(&format!("<ephemeral-sha256-{ord}>\""));
                rest = &after[65..];
            } else {
                rest = after;
            }
        }
        out.push_str(rest);
        out
    }

    fn replace_uuids(&mut self, input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = String::with_capacity(input.len());
        let mut i = 0usize;
        while i < bytes.len() {
            if i + 36 <= bytes.len()
                && is_uuid_slice(&bytes[i..i + 36])
                && (i == 0 || !bytes[i - 1].is_ascii_hexdigit())
                && (i + 36 == bytes.len() || !bytes[i + 36].is_ascii_hexdigit())
            {
                let ord = Self::ordinal(&mut self.uuids, input[i..i + 36].to_ascii_lowercase());
                out.push_str(&format!("<uuid-{ord}>"));
                i += 36;
            } else {
                let ch = input[i..].chars().next().unwrap_or('\0');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out
    }

    fn replace_iso8601_timestamps(&mut self, input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = String::with_capacity(input.len());
        let mut i = 0usize;
        while i < bytes.len() {
            if let Some(len) = match_iso8601_timestamp(&bytes[i..])
                && (i == 0 || !bytes[i - 1].is_ascii_digit())
            {
                let ord = Self::ordinal(&mut self.timestamps, input[i..i + len].to_string());
                out.push_str(&format!("<ts-{ord}>"));
                i += len;
            } else {
                let ch = input[i..].chars().next().unwrap_or('\0');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out
    }

    fn replace_loopback_ports(&mut self, input: &str) -> String {
        const HOSTS: &[&str] = &["127.0.0.1:", "localhost:", "[::1]:"];
        let bytes = input.as_bytes();
        let mut out = String::with_capacity(input.len());
        let mut i = 0usize;
        while i < bytes.len() {
            let mut matched = None;
            for host in HOSTS {
                if input[i..].starts_with(host) {
                    let digit_start = i + host.len();
                    let mut end = digit_start;
                    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                        end += 1;
                    }
                    if end > digit_start {
                        matched = Some((*host, digit_start, end));
                        break;
                    }
                }
            }
            if let Some((host, digit_start, end)) = matched {
                let ord = Self::ordinal(&mut self.ports, input[digit_start..end].to_string());
                out.push_str(host);
                out.push_str(&format!("<port-{ord}>"));
                i = end;
            } else {
                let ch = input[i..].chars().next().unwrap_or('\0');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out
    }

    fn replace_temp_paths(&mut self, input: &str) -> String {
        const PREFIXES: &[&str] = &["/private/var/folders/", "/var/folders/", "/tmp/af-"];
        let bytes = input.as_bytes();
        let mut out = String::with_capacity(input.len());
        let mut i = 0usize;
        while i < bytes.len() {
            let mut matched_len = None;
            for prefix in PREFIXES {
                if input[i..].starts_with(prefix) {
                    let mut end = i + prefix.len();
                    while end < bytes.len() && !is_path_delimiter(bytes[end]) {
                        end += 1;
                    }
                    if end > i + prefix.len() {
                        matched_len = Some(end - i);
                        break;
                    }
                }
            }
            if let Some(len) = matched_len {
                let ord = Self::ordinal(&mut self.temp_paths, input[i..i + len].to_string());
                out.push_str(&format!("<tmp-path-{ord}>"));
                i += len;
            } else {
                let ch = input[i..].chars().next().unwrap_or('\0');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out
    }
}

pub fn normalize_command_log(
    exit_code: i32,
    terminated_by_signal: Option<i32>,
    stdout: &str,
    stderr: &str,
    strip_cargo_progress: bool,
) -> String {
    let mut state = NormalizerState::default();
    let norm_stdout = normalize_stream(&mut state, stdout, false);
    let norm_stderr = normalize_stream(&mut state, stderr, strip_cargo_progress);
    let signal_line = match terminated_by_signal {
        Some(sig) => format!("signal={sig}\n"),
        None => String::new(),
    };
    format!(
        "exit_code={exit_code}\n{signal_line}---stdout---\n{norm_stdout}\n---stderr---\n{norm_stderr}\n"
    )
}

fn normalize_line_endings(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn normalize_stream(
    state: &mut NormalizerState,
    input: &str,
    strip_cargo_progress: bool,
) -> String {
    let normalized_nl = normalize_line_endings(input);
    let mut lines: Vec<String> = normalized_nl
        .split('\n')
        .filter(|line| !strip_cargo_progress || !is_cargo_progress_line(line))
        .map(|line| state.normalize_line(line))
        .collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn is_cargo_progress_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    const PREFIXES: &[&str] = &[
        "Compiling ",
        "Checking ",
        "Fresh ",
        "Updating ",
        "Downloading ",
        "Downloaded ",
        "Locking ",
        "Blocking waiting for file lock ",
        "Finished ",
        "Running ",
    ];
    PREFIXES.iter().any(|prefix| trimmed.starts_with(prefix))
}

fn is_uuid_slice(slice: &[u8]) -> bool {
    if slice.len() != 36 {
        return false;
    }
    for (idx, b) in slice.iter().enumerate() {
        let is_dash = matches!(idx, 8 | 13 | 18 | 23);
        if is_dash {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn match_iso8601_timestamp(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 20 {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    if !(digits(0..4)
        && bytes[4] == b'-'
        && digits(5..7)
        && bytes[7] == b'-'
        && digits(8..10)
        && bytes[10] == b'T'
        && digits(11..13)
        && bytes[13] == b':'
        && digits(14..16)
        && bytes[16] == b':'
        && digits(17..19))
    {
        return None;
    }
    let mut pos = 19usize;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let frac_start = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        if pos == frac_start {
            return None;
        }
    }
    match bytes.get(pos) {
        Some(&b'Z') => Some(pos + 1),
        Some(&b'+') | Some(&b'-') => {
            if pos + 6 <= bytes.len()
                && bytes[pos + 1..pos + 3].iter().all(u8::is_ascii_digit)
                && bytes[pos + 3] == b':'
                && bytes[pos + 4..pos + 6].iter().all(u8::is_ascii_digit)
            {
                Some(pos + 6)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_path_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'"' | b'\'' | b',' | b')' | b'(' | b']' | b'[' | b'}' | b'{' | b';' | b':'
        )
}

fn sha256_hex(bytes: &[u8]) -> String {
    lower_hex(&Sha256::digest(bytes))
}

fn lower_hex(digest: &[u8]) -> String {
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn resolve_rustc_program(rustc_env: Option<&str>, cargo_env: Option<&str>) -> PathBuf {
    if let Some(rustc) = rustc_env.filter(|v| !v.trim().is_empty()) {
        return PathBuf::from(rustc);
    }
    if let Some(cargo) = cargo_env.filter(|v| !v.trim().is_empty()) {
        let sibling = Path::new(cargo).with_file_name(format!("rustc{}", env::consts::EXE_SUFFIX));
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("rustc")
}

fn collect_rustc_version(repo_root: &Path) -> Result<String, String> {
    let rustc_path = resolve_rustc_program(
        env::var("RUSTC").ok().as_deref(),
        env::var("CARGO").ok().as_deref(),
    );
    let rustc = rustc_path.display().to_string();
    let output = Command::new(&rustc_path)
        .arg("--version")
        .current_dir(repo_root)
        .output()
        .map_err(|err| format!("failed to invoke {rustc} --version: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "{rustc} --version failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let rustc_version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if rustc_version.is_empty() {
        return Err(format!("{rustc} --version returned empty output"));
    }
    Ok(rustc_version)
}

fn resolve_repo_root(override_root: Option<&Path>) -> Result<PathBuf, String> {
    let raw = match override_root {
        Some(path) => path.to_path_buf(),
        None => env::current_dir().map_err(|err| format!("failed to read cwd: {err}"))?,
    };
    fs::canonicalize(&raw)
        .map_err(|err| format!("failed to resolve repo root {}: {err}", raw.display()))
}

pub(crate) fn ensure_clean_working_tree(repo_root: &Path) -> Result<(), String> {
    let status = run_git_raw(
        repo_root,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    )?;
    if !status.trim().is_empty() {
        return Err(format!(
            "refusing to generate completion report on dirty working tree:\n{}",
            status.trim_end()
        ));
    }
    Ok(())
}

pub(crate) fn run_git_trimmed(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let out = run_git_raw(repo_root, args)?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return Err(format!("git {} returned empty output", args.join(" ")));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn run_git_raw(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
        .map_err(|err| format!("failed to invoke git {}: {err}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed ({}): {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn count_file_lines(path: &Path) -> Result<usize, String> {
    let bytes =
        fs::read(path).map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    Ok(bytes.iter().filter(|&&b| b == b'\n').count())
}

fn collect_journey_rel_paths(repo_root: &Path, rel_dir: &str) -> Result<Vec<String>, String> {
    let root = repo_root.join(rel_dir);
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir)
            .map_err(|err| format!("failed to read directory {}: {err}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("read_dir entry failed: {err}"))?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.ends_with(".journey.json") && name != TEMPLATE_JOURNEY_FILE
                })
            {
                let rel = path
                    .strip_prefix(repo_root)
                    .map_err(|err| format!("strip prefix failed: {err}"))?;
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

    struct TempGitRepo(PathBuf);

    impl TempGitRepo {
        fn new() -> Self {
            let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
            let dir = env::temp_dir().join(format!(
                "af-completion-report-test-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp repo");
            let repo = Self(dir);
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["config", "user.name", "Test"]);
            repo.write(
                UNRUN_TESTS_PENDING_REL,
                "server-rs/crates/a/tests/t1.rs\nserver-rs/crates/a/tests/t2.rs\nserver-rs/crates/a/tests/t3.rs\n",
            );
            repo.write("tests/journeys/smoke/s01.journey.json", "{}\n");
            repo.write("tests/journeys/feature/j01.journey.json", "{}\n");
            repo.write("tests/journeys/TEMPLATE.journey.json", "{}\n");
            repo.write("tests/journeys-redlist/x01.journey.json", "{}\n");
            repo.write("tests/journeys-redlist/x02.journey.json", "{}\n");
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-q", "-m", "initial"]);
            repo.git(&["checkout", "-q", "-b", "feat"]);
            repo.write("extra.txt", "feature\n");
            repo.git(&["add", "extra.txt"]);
            repo.git(&["commit", "-q", "-m", "feat commit"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            let out = Command::new("git")
                .arg("-C")
                .arg(&self.0)
                .args(args)
                .output()
                .expect("run git");
            assert!(out.status.success(), "git {args:?} failed: {out:?}");
        }

        fn rev_parse(&self, rev: &str) -> String {
            run_git_trimmed(&self.0, &["rev-parse", rev]).expect("rev-parse")
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.0.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("mkdir");
            }
            fs::write(path, content).expect("write file");
        }
    }

    impl Drop for TempGitRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    type CommandHook = Box<dyn FnMut(&CommandSpec)>;

    struct FakeRunner {
        responses: BTreeMap<String, CommandOutput>,
        seen_specs: Vec<CommandSpec>,
        on_command: Option<CommandHook>,
    }

    impl FakeRunner {
        fn with_volatile_run(variant: u8) -> Self {
            let (uuid_a, uuid_b, ts_a, ts_b, sha, port_a, port_b, tmp, cargo_stderr) = if variant
                == 1
            {
                (
                    "5c9d55ce-3e4f-4717-8308-ca7b86797e1f",
                    "cb6ca0ed-3b57-4a1b-8d83-32e0c2be67a3",
                    "2026-12-09T16:47:44.851392+00:00",
                    "2026-12-09T16:47:45.100000+00:00",
                    "2a8df567ec79650865bdf98204afbd518f7f6191fa0c2f498fae1b4e5424b8b2",
                    "54321",
                    "54322",
                    "/var/folders/ab/cd123/T/af-journey-run-111",
                    "   Compiling af-design-model v0.1.0\n    Finished `release` profile in 1.62s\n",
                )
            } else {
                (
                    "0379c06e-8ba9-4ab7-9c2f-bd7567301442",
                    "b7d20c25-9dd9-4550-82f7-7dabfe7c1c1a",
                    "2026-12-09T16:48:19.446547+00:00",
                    "2026-12-09T16:48:20.999999+00:00",
                    "86d4250fd22c4406f6eb2bc1a9efa77c2b8cb8a2c5ab7789acac0e7f2c739c28",
                    "61234",
                    "61235",
                    "/private/var/folders/xy/zz999/T/af-journey-run-222",
                    "",
                )
            };

            let mut responses = BTreeMap::new();
            responses.insert("lint".to_string(), CommandOutput::exited(0, "", ""));
            responses.insert(
                "policy_model".to_string(),
                CommandOutput::exited(
                    0,
                    "설계(effective_policy) 입력 75497522 반례 0\n결과: 기대대로\n",
                    cargo_stderr,
                ),
            );
            responses.insert(
                "check_model_drift".to_string(),
                CommandOutput::exited(0, "OK policy_model\n", ""),
            );
            responses.insert(
                "build_server_and_runner".to_string(),
                CommandOutput::exited(0, "", cargo_stderr),
            );
            responses.insert(
                "journey:tests/journeys/feature/j01.journey.json".to_string(),
                CommandOutput::exited(0, "{\"t0\":\"pass\"}\n", ""),
            );
            responses.insert(
                "journey:tests/journeys/smoke/s01.journey.json".to_string(),
                CommandOutput::exited(
                    1,
                    "",
                    format!(
                        "ERROR: step1: http://127.0.0.1:{port_a} peer=127.0.0.1:{port_b} again=127.0.0.1:{port_a} id={uuid_a} workKey=auto:{uuid_a} at {ts_a}..{ts_b} dir={tmp}\n"
                    ),
                ),
            );
            responses.insert(
                "redlist:tests/journeys-redlist/x01.journey.json".to_string(),
                CommandOutput::exited(
                    0,
                    format!(
                        "x1: {{\"requestId\":\"{uuid_b}\",\"createdAt\":\"{ts_a}\",\"updatedAt\":\"{ts_b}\",\"resultSha256\":\"{sha}\"}}\nstill red (expected): x01\n"
                    ),
                    "",
                ),
            );
            responses.insert(
                "redlist:tests/journeys-redlist/x02.journey.json".to_string(),
                CommandOutput::exited(
                    0,
                    "db expected <= 0, got 1\nstill red (expected): x02\n",
                    "",
                ),
            );
            Self {
                responses,
                seen_specs: Vec::new(),
                on_command: None,
            }
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
            self.seen_specs.push(spec.clone());
            if let Some(hook) = self.on_command.as_mut() {
                hook(spec);
            }
            self.responses
                .get(&spec.id)
                .cloned()
                .ok_or_else(|| format!("unexpected command id in FakeRunner: {}", spec.id))
        }
    }

    #[test]
    fn rejects_dirty_working_tree_for_modified_staged_and_nested_untracked_files() {
        let repo = TempGitRepo::new();
        let out_file = env::temp_dir().join(format!(
            "af-cr-dirty-{}.json",
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_file(&out_file);
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            out_path: Some(out_file.clone()),
            ..ReportOptions::default()
        };

        repo.write("nested/dir/untracked.txt", "dirty\n");
        let mut runner = FakeRunner::with_volatile_run(1);
        let err = generate_and_write_report(&opts, &mut runner).expect_err("untracked dirty");
        assert!(err.contains("nested/dir/untracked.txt"), "{err}");
        assert!(!out_file.exists());

        repo.git(&["add", "nested/dir/untracked.txt"]);
        let err_staged = generate_and_write_report(&opts, &mut runner).expect_err("staged dirty");
        assert!(err_staged.contains("dirty working tree"), "{err_staged}");
        assert!(!out_file.exists());

        repo.git(&["reset", "-q", "HEAD", "nested/dir/untracked.txt"]);
        fs::remove_dir_all(repo.0.join("nested")).expect("remove nested");
        repo.write(
            "tests/journeys/smoke/s01.journey.json",
            "{\"modified\":true}\n",
        );
        let err_mod = generate_and_write_report(&opts, &mut runner).expect_err("modified dirty");
        assert!(err_mod.contains("dirty working tree"), "{err_mod}");
        assert!(!out_file.exists());
    }

    #[test]
    fn identical_json_across_two_runs_with_different_volatile_values_and_pinned_base_sha() {
        let repo = TempGitRepo::new();
        let base_sha = repo.rev_parse("main");

        let out1 = env::temp_dir().join(format!(
            "af-cr-det-1-{}.json",
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let out2 = env::temp_dir().join(format!(
            "af-cr-det-2-{}.json",
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let opts1 = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            out_path: Some(out1.clone()),
            ..ReportOptions::default()
        };
        let opts2 = ReportOptions {
            out_path: Some(out2.clone()),
            ..opts1.clone()
        };

        let mut r1 = FakeRunner::with_volatile_run(1);
        let mut r2 = FakeRunner::with_volatile_run(2);
        let (rep1, _) = generate_and_write_report(&opts1, &mut r1).expect("run 1");
        let (rep2, _) = generate_and_write_report(&opts2, &mut r2).expect("run 2");

        let raw1 = fs::read_to_string(&out1).expect("read out1");
        let raw2 = fs::read_to_string(&out2).expect("read out2");
        assert_eq!(raw1, raw2);
        assert_eq!(rep1, rep2);
        assert_eq!(rep1.base_sha, base_sha);
        assert_eq!(
            rep1.commands[0].command,
            format!("sh tools/lint-diff.sh --diff {base_sha}..HEAD")
        );
        assert_eq!(
            r1.seen_specs[0].args,
            vec!["tools/lint-diff.sh", "--diff", &format!("{base_sha}..HEAD")]
        );
        assert_eq!(rep1.environment.os, env::consts::OS);
        assert_eq!(rep1.environment.arch, env::consts::ARCH);
        assert!(rep1.environment.rustc_version.starts_with("rustc "));
        assert_eq!(rep1.ci_unrun_tests_pending_lines, 3);
        assert_eq!(rep1.redlist_count, 2);
        assert_eq!(rep1.summary.journeys_total, 2);
        assert_eq!(rep1.summary.journeys_passed, 1);
        assert_eq!(rep1.summary.journeys_failed, 1);
        assert_eq!(rep1.summary.journeys_not_run, 0);
        assert_eq!(rep1.summary.redlist_still_red, 2);
        assert!(!has_blocking_failure(&rep1));

        let _ = fs::remove_file(&out1);
        let _ = fs::remove_file(&out2);
    }

    #[test]
    fn build_failure_marks_journeys_and_redlist_not_run_and_cli_exits_nonzero() {
        let repo = TempGitRepo::new();
        let out_file = env::temp_dir().join(format!(
            "af-cr-build-fail-{}.json",
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            out_path: Some(out_file.clone()),
            runner_bin: Some(PathBuf::from("/custom/af-journey-runner")),
            server_bin: Some(PathBuf::from("/custom/af-desk-server")),
            cargo_target_dir: None,
            strict: false,
        };

        let mut runner = FakeRunner::with_volatile_run(1);
        runner.responses.insert(
            "build_server_and_runner".to_string(),
            CommandOutput::exited(101, "", "error[E0425]: build failed\n"),
        );

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let rc = run_cli_with_runner(&opts, &mut runner, &mut stdout, &mut stderr);
        assert_eq!(rc, 1);
        assert!(
            String::from_utf8_lossy(&stderr).contains("build_server_and_runner failed"),
            "{}",
            String::from_utf8_lossy(&stderr)
        );
        assert_eq!(runner.seen_specs.len(), 4);

        let report: CompletionReport =
            serde_json::from_str(&fs::read_to_string(&out_file).expect("read out"))
                .expect("parse report");
        assert_eq!(
            report.runner_bin_override.as_deref(),
            Some("/custom/af-journey-runner")
        );
        assert_eq!(
            report.server_bin_override.as_deref(),
            Some("/custom/af-desk-server")
        );
        assert_eq!(report.summary.journeys_not_run, 2);
        assert_eq!(report.summary.redlist_not_run, 2);
        assert_eq!(report.summary.commands_not_run, 4);
        assert!(
            report
                .redlist
                .iter()
                .all(|r| r.outcome == "not_run" && r.exit_code.is_none())
        );
        assert!(report.commands[4].command.starts_with(
            "/custom/af-journey-runner run --tier fake --server-bin /custom/af-desk-server --only "
        ));
        assert_eq!(report.commands[4].status, "not_run");
        assert_eq!(report.commands[4].exit_code, None);

        let _ = fs::remove_file(&out_file);
    }

    #[test]
    fn exit_code_and_content_changes_and_ordinal_relations_change_hash() {
        let same_id_log = normalize_command_log(
            1,
            None,
            "",
            "a=11111111-1111-1111-1111-111111111111 b=11111111-1111-1111-1111-111111111111 t=2026-12-09T01:02:03Z p=127.0.0.1:4000",
            false,
        );
        let renamed_same_id_log = normalize_command_log(
            1,
            None,
            "",
            "a=22222222-2222-2222-2222-222222222222 b=22222222-2222-2222-2222-222222222222 t=2026-12-09T09:08:07Z p=127.0.0.1:5000",
            false,
        );
        let distinct_id_log = normalize_command_log(
            1,
            None,
            "",
            "a=11111111-1111-1111-1111-111111111111 b=33333333-3333-3333-3333-333333333333 t=2026-12-09T01:02:03Z p=127.0.0.1:4000",
            false,
        );
        assert_eq!(same_id_log, renamed_same_id_log);
        assert!(same_id_log.contains("a=<uuid-1> b=<uuid-1> t=<ts-1> p=127.0.0.1:<port-1>"));
        assert!(distinct_id_log.contains("a=<uuid-1> b=<uuid-2>"));
        assert_ne!(
            sha256_hex(same_id_log.as_bytes()),
            sha256_hex(distinct_id_log.as_bytes())
        );

        let non_cargo_compiling =
            normalize_command_log(0, None, "", "Compiling foo v1.0.0\n", false);
        let cargo_compiling = normalize_command_log(0, None, "", "Compiling foo v1.0.0\n", true);
        assert!(non_cargo_compiling.contains("Compiling foo v1.0.0"));
        assert!(!cargo_compiling.contains("Compiling foo v1.0.0"));

        let same_rc_a = normalize_command_log(1, None, "", "ERROR: alpha failed\n", false);
        let same_rc_b = normalize_command_log(1, None, "", "ERROR: beta failed\n", false);
        assert_ne!(
            sha256_hex(same_rc_a.as_bytes()),
            sha256_hex(same_rc_b.as_bytes())
        );

        let repo = TempGitRepo::new();
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            ..ReportOptions::default()
        };

        let mut base_runner = FakeRunner::with_volatile_run(1);
        let base_report = generate_report(&opts, &mut base_runner).expect("base");

        let mut changed_runner = FakeRunner::with_volatile_run(1);
        changed_runner
            .responses
            .get_mut("redlist:tests/journeys-redlist/x02.journey.json")
            .expect("x02")
            .exit_code = 1;
        let changed_report = generate_report(&opts, &mut changed_runner).expect("changed");

        assert_ne!(base_report, changed_report);
        let base_x02 = &base_report.redlist[1];
        let changed_x02 = &changed_report.redlist[1];
        assert_eq!(base_x02.exit_code, Some(0));
        assert_eq!(base_x02.outcome, "still_red");
        assert_eq!(changed_x02.exit_code, Some(1));
        assert_eq!(changed_x02.outcome, "unexpected_pass");
        assert_ne!(base_x02.log_sha256, changed_x02.log_sha256);
        assert!(has_blocking_failure(&changed_report));
    }

    #[test]
    fn signal_terminated_redlist_is_classified_as_harness_error() {
        let repo = TempGitRepo::new();
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            ..ReportOptions::default()
        };
        let mut runner = FakeRunner::with_volatile_run(1);
        runner.responses.insert(
            "redlist:tests/journeys-redlist/x02.journey.json".to_string(),
            CommandOutput::signaled(9, "", "killed\n"),
        );

        let report = generate_report(&opts, &mut runner).expect("signal report");
        let x02 = &report.redlist[1];
        assert_eq!(x02.exit_code, Some(137));
        assert_eq!(x02.outcome, "harness_error");
        assert_eq!(report.summary.redlist_harness_error, 1);
        assert_eq!(report.summary.redlist_unexpected_pass, 0);
        assert!(has_blocking_failure(&report));
    }

    #[test]
    fn policy_model_output_sha256_matches_raw_stdout_and_tracks_changes() {
        let repo = TempGitRepo::new();
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            ..ReportOptions::default()
        };
        let stdout_v1 = "설계(effective_policy) 입력 75497522 반례 0\n결과: 기대대로\n";
        let stdout_v2 = "설계(effective_policy) 입력 75497522 반례 1\n결과: 실패\n";

        let mut r1 = FakeRunner::with_volatile_run(1);
        let rep1 = generate_report(&opts, &mut r1).expect("rep1");
        assert_eq!(
            rep1.policy_model_output_sha256,
            sha256_hex(stdout_v1.as_bytes())
        );

        let mut r2 = FakeRunner::with_volatile_run(2);
        let rep2 = generate_report(&opts, &mut r2).expect("rep2");
        assert_eq!(
            rep2.policy_model_output_sha256,
            rep1.policy_model_output_sha256
        );

        let mut r3 = FakeRunner::with_volatile_run(1);
        r3.responses.insert(
            "policy_model".to_string(),
            CommandOutput::exited(0, stdout_v2, ""),
        );
        let rep3 = generate_report(&opts, &mut r3).expect("rep3");
        assert_eq!(
            rep3.policy_model_output_sha256,
            sha256_hex(stdout_v2.as_bytes())
        );
        assert_ne!(
            rep3.policy_model_output_sha256,
            rep1.policy_model_output_sha256
        );
    }

    #[test]
    fn fails_if_working_tree_or_head_mutates_during_execution() {
        let repo = TempGitRepo::new();
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            ..ReportOptions::default()
        };

        let mut dirty_runner = FakeRunner::with_volatile_run(1);
        let repo_path = repo.0.clone();
        dirty_runner.on_command = Some(Box::new(move |spec| {
            if spec.id == "lint" {
                let p = repo_path.join("mutated-mid-run.txt");
                fs::write(p, "boom\n").expect("mutate");
            }
        }));
        let err = generate_report(&opts, &mut dirty_runner).expect_err("mid-run dirty");
        assert!(err.contains("dirty working tree"), "{err}");
        fs::remove_file(repo.0.join("mutated-mid-run.txt")).expect("cleanup");

        let mut head_runner = FakeRunner::with_volatile_run(1);
        let repo_path2 = repo.0.clone();
        head_runner.on_command = Some(Box::new(move |spec| {
            if spec.id == "lint" {
                let out = Command::new("git")
                    .arg("-C")
                    .arg(&repo_path2)
                    .args(["commit", "--allow-empty", "-q", "-m", "mid-run commit"])
                    .output()
                    .expect("git commit");
                assert!(out.status.success());
            }
        }));
        let err_head = generate_report(&opts, &mut head_runner).expect_err("mid-run head move");
        assert!(err_head.contains("HEAD or tree changed"), "{err_head}");
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_decodes_real_child_signal_and_exit_code() {
        let spec_for = |script: &str| CommandSpec {
            id: "real".to_string(),
            display_command: format!("sh -c {script}"),
            program: "sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            cwd: env::temp_dir(),
            is_cargo_command: false,
        };

        let signaled = ProcessCommandRunner
            .run(&spec_for("echo before; kill -KILL $$; echo after"))
            .expect("run signaled child");
        assert_eq!(signaled.terminated_by_signal, Some(9));
        assert_eq!(signaled.exit_code, 137);
        assert_eq!(signaled.stdout, "before\n");
        assert!(!signaled.succeeded());
        assert_eq!(classify_redlist_output(&signaled), "harness_error");

        let exited = ProcessCommandRunner
            .run(&spec_for("exit 3"))
            .expect("run exiting child");
        assert_eq!(exited.terminated_by_signal, None);
        assert_eq!(exited.exit_code, 3);
        assert!(!exited.succeeded());

        let ok = ProcessCommandRunner
            .run(&spec_for("exit 0"))
            .expect("run ok child");
        assert_eq!((ok.exit_code, ok.terminated_by_signal), (0, None));
        assert!(ok.succeeded());
    }

    #[test]
    fn base_sha_is_merge_base_not_base_ref_tip_when_base_moved_ahead() {
        let repo = TempGitRepo::new();
        let fork_point = repo.rev_parse("main");
        repo.git(&["checkout", "-q", "main"]);
        repo.write("main-only.txt", "main moved\n");
        repo.git(&["add", "main-only.txt"]);
        repo.git(&["commit", "-q", "-m", "main moved ahead"]);
        let main_tip = repo.rev_parse("main");
        repo.git(&["checkout", "-q", "feat"]);
        assert_ne!(fork_point, main_tip);

        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            ..ReportOptions::default()
        };
        let mut runner = FakeRunner::with_volatile_run(1);
        let report = generate_report(&opts, &mut runner).expect("report");
        assert_eq!(report.base_sha, fork_point);
        assert_ne!(report.base_sha, main_tip);
        assert_eq!(
            runner.seen_specs[0].args,
            vec![
                "tools/lint-diff.sh",
                "--diff",
                &format!("{fork_point}..HEAD")
            ]
        );
    }

    #[test]
    fn empty_lint_range_is_recorded_as_empty_range_and_fails_strict() {
        let repo = TempGitRepo::new();
        repo.git(&["checkout", "-q", "main"]);
        let head = repo.rev_parse("HEAD");
        let out_file = env::temp_dir().join(format!(
            "af-cr-empty-range-{}.json",
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            out_path: Some(out_file.clone()),
            ..ReportOptions::default()
        };

        let mut runner = FakeRunner::with_volatile_run(1);
        let report = generate_report(&opts, &mut runner).expect("report");
        assert_eq!(report.base_sha, head);
        assert_eq!(report.commit_sha, head);
        assert!(runner.seen_specs.iter().all(|spec| spec.id != "lint"));
        let lint = &report.commands[0];
        assert_eq!(lint.id, "lint");
        assert_eq!(lint.status, "empty_range");
        assert_eq!(lint.exit_code, None);
        assert_eq!(
            lint.log_sha256,
            sha256_hex(EMPTY_RANGE_LOG_PAYLOAD.as_bytes())
        );
        assert!(lint_range_empty(&report));
        assert!(has_blocking_failure(&report));
        assert_eq!(report.summary.commands_not_run, 1);
        assert_eq!(report.summary.commands_failed, 1);
        assert_eq!(
            report.summary.commands_passed,
            report.summary.commands_total - 2
        );

        let mut lenient_stdout = Vec::new();
        let mut lenient_stderr = Vec::new();
        let mut lenient_runner = FakeRunner::with_volatile_run(1);
        let lenient_rc = run_cli_with_runner(
            &opts,
            &mut lenient_runner,
            &mut lenient_stdout,
            &mut lenient_stderr,
        );
        assert_eq!(lenient_rc, 0);
        assert!(
            String::from_utf8_lossy(&lenient_stderr).contains("empty_range"),
            "{}",
            String::from_utf8_lossy(&lenient_stderr)
        );

        let strict_opts = ReportOptions {
            strict: true,
            ..opts.clone()
        };
        let mut strict_stdout = Vec::new();
        let mut strict_stderr = Vec::new();
        let mut strict_runner = FakeRunner::with_volatile_run(1);
        let strict_rc = run_cli_with_runner(
            &strict_opts,
            &mut strict_runner,
            &mut strict_stdout,
            &mut strict_stderr,
        );
        assert_eq!(strict_rc, 1);

        let _ = fs::remove_file(&out_file);
    }

    #[test]
    fn journey_display_command_names_the_binaries_actually_run_and_report_hashes_them() {
        let repo = TempGitRepo::new();
        let bin_dir = env::temp_dir().join(format!(
            "af-cr-bins-{}-{}",
            std::process::id(),
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&bin_dir).expect("mkdir bins");
        let runner_path = bin_dir.join("runner-bin");
        let server_path = bin_dir.join("server-bin");
        fs::write(&runner_path, b"runner-bytes-v1").expect("write runner");
        fs::write(&server_path, b"server-bytes-v1").expect("write server");

        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            runner_bin: Some(runner_path.clone()),
            server_bin: Some(server_path.clone()),
            ..ReportOptions::default()
        };
        let mut runner = FakeRunner::with_volatile_run(1);
        let report = generate_report(&opts, &mut runner).expect("report");

        assert_eq!(
            report.environment.runner_bin_sha256.as_deref(),
            Some(sha256_hex(b"runner-bytes-v1").as_str())
        );
        assert_eq!(
            report.environment.server_bin_sha256.as_deref(),
            Some(sha256_hex(b"server-bytes-v1").as_str())
        );
        let journey_spec = runner
            .seen_specs
            .iter()
            .find(|spec| spec.id.starts_with("journey:"))
            .expect("journey spec");
        let actual = std::iter::once(journey_spec.program.clone())
            .chain(journey_spec.args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(journey_spec.display_command, actual);

        fs::write(&server_path, b"server-bytes-v2").expect("rewrite server");
        let mut rerun = FakeRunner::with_volatile_run(1);
        let changed = generate_report(&opts, &mut rerun).expect("changed report");
        assert_ne!(
            changed.environment.server_bin_sha256,
            report.environment.server_bin_sha256
        );
        assert_eq!(
            changed.environment.runner_bin_sha256,
            report.environment.runner_bin_sha256
        );

        let mut failed_build = FakeRunner::with_volatile_run(1);
        failed_build.responses.insert(
            "build_server_and_runner".to_string(),
            CommandOutput::exited(101, "", "error: build failed\n"),
        );
        let not_built = generate_report(&opts, &mut failed_build).expect("build failed report");
        assert_eq!(not_built.environment.runner_bin_sha256, None);
        assert_eq!(not_built.environment.server_bin_sha256, None);

        let _ = fs::remove_dir_all(&bin_dir);
    }

    #[test]
    fn bin_targets_resolve_against_repo_root_and_display_machine_independent_names() {
        let root = Path::new("/repo");
        let exe = env::consts::EXE_SUFFIX;
        let repo_default = resolve_bin_target(root, None, None, SERVER_BIN_NAME);
        assert_eq!(
            repo_default.path,
            root.join(format!("server-rs/target/debug/af-desk-server{exe}"))
        );
        assert_eq!(repo_default.display, "af-desk-server");

        let abs_target = resolve_bin_target(root, Some(Path::new("/tgt")), None, RUNNER_BIN_NAME);
        assert_eq!(
            abs_target.path,
            Path::new("/tgt").join(format!("debug/af-journey-runner{exe}"))
        );
        assert_eq!(abs_target.display, "af-journey-runner");

        let rel_target = resolve_bin_target(root, Some(Path::new("tgt")), None, SERVER_BIN_NAME);
        assert_eq!(
            rel_target.path,
            root.join(format!("tgt/debug/af-desk-server{exe}"))
        );

        let empty_target = resolve_bin_target(root, Some(Path::new("")), None, SERVER_BIN_NAME);
        assert_eq!(empty_target.path, repo_default.path);

        let abs_override = resolve_bin_target(
            root,
            Some(Path::new("/tgt")),
            Some(Path::new("/custom/srv")),
            SERVER_BIN_NAME,
        );
        assert_eq!(abs_override.path, Path::new("/custom/srv"));
        assert_eq!(abs_override.display, "/custom/srv");

        let rel_override = resolve_bin_target(
            root,
            None,
            Some(Path::new("server-rs/target/debug/af-desk-server")),
            SERVER_BIN_NAME,
        );
        assert_eq!(
            rel_override.path,
            root.join("server-rs/target/debug/af-desk-server")
        );
        assert_eq!(
            rel_override.display,
            "server-rs/target/debug/af-desk-server"
        );
    }

    #[test]
    fn default_journey_command_always_passes_server_bin_and_records_actual_paths_in_environment() {
        let repo = TempGitRepo::new();
        let opts = ReportOptions {
            repo_root: Some(repo.0.clone()),
            base_ref: "main".to_string(),
            ..ReportOptions::default()
        };
        let mut runner = FakeRunner::with_volatile_run(1);
        let report = generate_report(&opts, &mut runner).expect("report");
        let root = fs::canonicalize(&repo.0).expect("canonical root");
        let exe = env::consts::EXE_SUFFIX;
        let runner_path = root.join(format!("server-rs/target/debug/af-journey-runner{exe}"));
        let server_path = root.join(format!("server-rs/target/debug/af-desk-server{exe}"));

        let journey_spec = runner
            .seen_specs
            .iter()
            .find(|spec| spec.id == "journey:tests/journeys/feature/j01.journey.json")
            .expect("journey spec");
        assert_eq!(
            journey_spec.display_command,
            "af-journey-runner run --tier fake --server-bin af-desk-server --only tests/journeys/feature/j01.journey.json"
        );
        assert_eq!(journey_spec.program, runner_path.to_string_lossy());
        assert_eq!(
            journey_spec.args,
            vec![
                "run".to_string(),
                "--tier".to_string(),
                "fake".to_string(),
                "--server-bin".to_string(),
                server_path.to_string_lossy().into_owned(),
                "--only".to_string(),
                "tests/journeys/feature/j01.journey.json".to_string(),
            ]
        );
        assert_eq!(report.environment.runner_bin, runner_path.to_string_lossy());
        assert_eq!(report.environment.server_bin, server_path.to_string_lossy());
        assert_eq!(report.environment.runner_bin_sha256, None);
        assert_eq!(report.environment.server_bin_sha256, None);
    }

    #[test]
    fn rustc_resolution_prefers_rustc_env_then_cargo_sibling() {
        let dir = env::temp_dir().join(format!(
            "af-cr-toolchain-{}-{}",
            std::process::id(),
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("mkdir toolchain");
        let cargo = dir.join(format!("cargo{}", env::consts::EXE_SUFFIX));
        let sibling = dir.join(format!("rustc{}", env::consts::EXE_SUFFIX));
        fs::write(&cargo, b"").expect("write cargo");
        let cargo_str = cargo.to_string_lossy().into_owned();

        assert_eq!(
            resolve_rustc_program(None, Some(&cargo_str)),
            PathBuf::from("rustc")
        );
        fs::write(&sibling, b"").expect("write rustc");
        assert_eq!(resolve_rustc_program(None, Some(&cargo_str)), sibling);
        assert_eq!(
            resolve_rustc_program(Some("/pinned/rustc"), Some(&cargo_str)),
            PathBuf::from("/pinned/rustc")
        );
        assert_eq!(resolve_rustc_program(Some(" "), Some(&cargo_str)), sibling);
        assert_eq!(resolve_rustc_program(None, None), PathBuf::from("rustc"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_output_path_is_outside_repo_root() {
        let repo = TempGitRepo::new();
        let out = default_output_path("abcdef0123456789");
        assert!(!out.starts_with(&repo.0));
        assert!(
            out.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "af-completion-report-abcdef012345.json")
        );
    }

    #[test]
    fn cli_rejects_dirty_repo_with_nonzero_exit() {
        let repo = TempGitRepo::new();
        repo.write("dirty.txt", "x\n");
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_cli(
            &[
                "--repo-root".to_string(),
                repo.0.to_string_lossy().into_owned(),
                "--base".to_string(),
                "main".to_string(),
            ],
            &mut stdout,
            &mut stderr,
        );
        assert_ne!(code, 0);
        assert!(
            String::from_utf8_lossy(&stderr).contains("dirty working tree"),
            "{}",
            String::from_utf8_lossy(&stderr)
        );
    }

    #[test]
    fn regression_journey_failure_or_not_run_blocks_completion_report() {
        let base_report = CompletionReport {
            schema_version: SCHEMA_VERSION,
            commit_sha: "abc".to_string(),
            tree_sha: "def".to_string(),
            base_ref: "main".to_string(),
            base_sha: "000".to_string(),
            environment: EnvironmentInfo {
                os: "macos".to_string(),
                arch: "aarch64".to_string(),
                rustc_version: "rustc 1.90.0".to_string(),
                runner_bin: "/bin/af-journey-runner".to_string(),
                server_bin: "/bin/af-desk-server".to_string(),
                runner_bin_sha256: None,
                server_bin_sha256: None,
            },
            runner_bin_override: None,
            server_bin_override: None,
            ci_unrun_tests_pending_lines: 0,
            policy_model_output_sha256: "deadbeef".to_string(),
            redlist_count: 0,
            normalization_rules: Vec::new(),
            commands: vec![
                CommandRecord {
                    id: "lint".to_string(),
                    command: "sh tools/lint-diff.sh".to_string(),
                    status: "executed".to_string(),
                    exit_code: Some(0),
                    log_sha256: "a".to_string(),
                },
                CommandRecord {
                    id: "journey:tests/journeys/feature/j01.journey.json".to_string(),
                    command: "af-journey-runner run".to_string(),
                    status: "executed".to_string(),
                    exit_code: Some(1),
                    log_sha256: "b".to_string(),
                },
                CommandRecord {
                    id: "journey:tests/journeys/regression/x01.journey.json".to_string(),
                    command: "af-journey-runner run".to_string(),
                    status: "executed".to_string(),
                    exit_code: Some(0),
                    log_sha256: "c".to_string(),
                },
            ],
            redlist: Vec::new(),
            summary: ReportSummary {
                commands_total: 3,
                commands_passed: 2,
                commands_failed: 1,
                commands_not_run: 0,
                journeys_total: 2,
                journeys_passed: 1,
                journeys_failed: 1,
                journeys_not_run: 0,
                redlist_count: 0,
                redlist_still_red: 0,
                redlist_unexpected_pass: 0,
                redlist_harness_error: 0,
                redlist_not_run: 0,
            },
        };

        assert!(!has_blocking_failure(&base_report));

        let mut failed_regression = base_report.clone();
        failed_regression.commands[2].exit_code = Some(1);
        assert!(has_blocking_failure(&failed_regression));

        let mut not_run_regression = base_report;
        not_run_regression.commands[2].status = "not_run".to_string();
        not_run_regression.commands[2].exit_code = None;
        assert!(has_blocking_failure(&not_run_regression));
    }
}
