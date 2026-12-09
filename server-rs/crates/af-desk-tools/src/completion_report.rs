use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-tools/src/completion_report.rs and its completion-report subcommand in server-rs/crates/af-desk-tools/src/lib.rs and src/main.rs once hosted CI resumes and main branch protection enforces the same checks (ADR-0035 §6.5).";

pub const SCHEMA_VERSION: u32 = 1;
const DEFAULT_BASE_REF: &str = "origin/main";
const UNRUN_TESTS_PENDING_REL: &str = "tools/ci-unrun-tests-pending.txt";
const JOURNEYS_DIR_REL: &str = "tests/journeys";
const REDLIST_DIR_REL: &str = "tests/journeys-redlist";
const TEMPLATE_JOURNEY_FILE: &str = "TEMPLATE.journey.json";
const USAGE: &str = "Usage: af-desk-tools completion-report [--repo-root <dir>] [--base <git-ref>] [--out <file>] [--runner-bin <path>] [--server-bin <path>] [--strict]";

pub const NORMALIZATION_RULES: &[&str] = &[
    "hash_input=exit_code_plus_normalized_stdout_and_stderr",
    "line_endings=crlf_and_cr_to_lf",
    "strip_cargo_progress_lines_on_stderr",
    "replace_ephemeral_result_sha256_json_field",
    "replace_uuids_with_placeholder",
    "replace_iso8601_timestamps_with_placeholder",
    "replace_loopback_ports_with_placeholder",
    "replace_temp_paths_with_placeholder",
    "trim_trailing_blank_lines",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportOptions {
    pub repo_root: Option<PathBuf>,
    pub base_ref: String,
    pub out_path: Option<PathBuf>,
    pub runner_bin: Option<PathBuf>,
    pub server_bin: Option<PathBuf>,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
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
        Ok(CommandOutput {
            exit_code: output.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRecord {
    pub id: String,
    pub command: String,
    pub exit_code: i32,
    pub log_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedlistRecord {
    pub path: String,
    pub command: String,
    pub exit_code: i32,
    pub outcome: String,
    pub log_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSummary {
    pub commands_total: usize,
    pub commands_passed: usize,
    pub commands_failed: usize,
    pub journeys_total: usize,
    pub journeys_passed: usize,
    pub journeys_failed: usize,
    pub redlist_count: usize,
    pub redlist_still_red: usize,
    pub redlist_unexpected_pass: usize,
    pub redlist_harness_error: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionReport {
    pub schema_version: u32,
    pub commit_sha: String,
    pub tree_sha: String,
    pub base_ref: String,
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

    let mut runner = ProcessCommandRunner;
    match generate_and_write_report(&options, &mut runner) {
        Ok((report, out_path)) => {
            let _ = writeln!(
                stdout,
                "completion-report written: {} (commit={}, commands={}/{}, journeys={}/{}, redlist={})",
                out_path.display(),
                report.commit_sha,
                report.summary.commands_passed,
                report.summary.commands_total,
                report.summary.journeys_passed,
                report.summary.journeys_total,
                report.redlist_count,
            );
            if options.strict && has_blocking_failure(&report) {
                let _ = writeln!(
                    stderr,
                    "ERROR: completion-report strict check failed (blocking command or redlist gate failed)"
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

pub fn has_blocking_failure(report: &CompletionReport) -> bool {
    let core_failed = report.commands.iter().any(|cmd| {
        matches!(
            cmd.id.as_str(),
            "lint" | "policy_model" | "check_model_drift" | "build_server_and_runner"
        ) && cmd.exit_code != 0
    });
    let redlist_failed = report.redlist.iter().any(|entry| entry.exit_code != 0);
    core_failed || redlist_failed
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
    let repo_root = resolve_repo_root(options.repo_root.as_deref())?;
    ensure_clean_working_tree(&repo_root)?;

    let commit_sha = run_git_trimmed(&repo_root, &["rev-parse", "HEAD"])?;
    let tree_sha = run_git_trimmed(&repo_root, &["rev-parse", "HEAD^{tree}"])?;
    let ci_unrun_tests_pending_lines = count_file_lines(&repo_root.join(UNRUN_TESTS_PENDING_REL))?;

    let journey_files = collect_journey_rel_paths(&repo_root, JOURNEYS_DIR_REL)?;
    let redlist_files = collect_journey_rel_paths(&repo_root, REDLIST_DIR_REL)?;

    let server_target_dir = resolve_server_target_dir(&repo_root);
    let runner_bin = options.runner_bin.clone().unwrap_or_else(|| {
        server_target_dir
            .join("debug")
            .join(format!("af-journey-runner{}", env::consts::EXE_SUFFIX))
    });
    let server_bin = options.server_bin.clone().unwrap_or_else(|| {
        server_target_dir
            .join("debug")
            .join(format!("af-desk-server{}", env::consts::EXE_SUFFIX))
    });

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut commands = Vec::new();

    let diff_range = format!("{}..HEAD", options.base_ref);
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
    };
    let lint_out = runner.run(&lint_spec)?;
    commands.push(record_command(&lint_spec, &lint_out));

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
    };
    let build_out = runner.run(&build_spec)?;
    commands.push(record_command(&build_spec, &build_out));

    let mut journeys_passed = 0usize;
    let mut journeys_failed = 0usize;
    for rel_path in &journey_files {
        let spec = CommandSpec {
            id: format!("journey:{rel_path}"),
            display_command: format!("af-journey-runner run --tier fake --only {rel_path}"),
            program: runner_bin.to_string_lossy().into_owned(),
            args: vec![
                "run".to_string(),
                "--tier".to_string(),
                "fake".to_string(),
                "--server-bin".to_string(),
                server_bin.to_string_lossy().into_owned(),
                "--only".to_string(),
                rel_path.clone(),
            ],
            cwd: repo_root.clone(),
        };
        let out = runner.run(&spec)?;
        if out.exit_code == 0 {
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
    for rel_path in &redlist_files {
        let spec = CommandSpec {
            id: format!("redlist:{rel_path}"),
            display_command: format!(
                "af-journey-runner run --tier fake --expect-fail --only {rel_path}"
            ),
            program: runner_bin.to_string_lossy().into_owned(),
            args: vec![
                "run".to_string(),
                "--tier".to_string(),
                "fake".to_string(),
                "--server-bin".to_string(),
                server_bin.to_string_lossy().into_owned(),
                "--expect-fail".to_string(),
                "--only".to_string(),
                rel_path.clone(),
            ],
            cwd: repo_root.clone(),
        };
        let out = runner.run(&spec)?;
        let record = record_command(&spec, &out);
        let outcome = classify_redlist_exit(out.exit_code);
        match out.exit_code {
            0 => redlist_still_red += 1,
            1 => redlist_unexpected_pass += 1,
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

    let commands_total = commands.len();
    let commands_passed = commands.iter().filter(|c| c.exit_code == 0).count();
    let commands_failed = commands_total - commands_passed;

    let summary = ReportSummary {
        commands_total,
        commands_passed,
        commands_failed,
        journeys_total: journey_files.len(),
        journeys_passed,
        journeys_failed,
        redlist_count: redlist.len(),
        redlist_still_red,
        redlist_unexpected_pass,
        redlist_harness_error,
    };

    Ok(CompletionReport {
        schema_version: SCHEMA_VERSION,
        commit_sha,
        tree_sha,
        base_ref: options.base_ref.clone(),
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

fn classify_redlist_exit(exit_code: i32) -> &'static str {
    match exit_code {
        0 => "still_red",
        1 => "unexpected_pass",
        2 => "harness_error",
        _ => "unknown",
    }
}

fn record_command(spec: &CommandSpec, output: &CommandOutput) -> CommandRecord {
    let normalized = normalize_command_log(output.exit_code, &output.stdout, &output.stderr);
    CommandRecord {
        id: spec.id.clone(),
        command: spec.display_command.clone(),
        exit_code: output.exit_code,
        log_sha256: sha256_hex(normalized.as_bytes()),
    }
}

fn hash_policy_model_output(output: &CommandOutput) -> String {
    let normalized_stdout = normalize_line_endings(&output.stdout);
    if output.exit_code == 0 {
        sha256_hex(normalized_stdout.as_bytes())
    } else {
        let combined = normalize_command_log(output.exit_code, &output.stdout, &output.stderr);
        sha256_hex(combined.as_bytes())
    }
}

pub fn normalize_command_log(exit_code: i32, stdout: &str, stderr: &str) -> String {
    let norm_stdout = normalize_stream(stdout, false);
    let norm_stderr = normalize_stream(stderr, true);
    format!("exit_code={exit_code}\n---stdout---\n{norm_stdout}\n---stderr---\n{norm_stderr}\n")
}

fn normalize_line_endings(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn normalize_stream(input: &str, strip_cargo_progress: bool) -> String {
    let normalized_nl = normalize_line_endings(input);
    let mut lines: Vec<String> = normalized_nl
        .split('\n')
        .filter(|line| !strip_cargo_progress || !is_cargo_progress_line(line))
        .map(normalize_line)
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

pub fn normalize_line(line: &str) -> String {
    let step1 = replace_ephemeral_result_sha256(line);
    let step2 = replace_uuids(&step1);
    let step3 = replace_iso8601_timestamps(&step2);
    let step4 = replace_loopback_ports(&step3);
    replace_temp_paths(&step4)
}

fn replace_ephemeral_result_sha256(input: &str) -> String {
    const MARKER: &str = "\"resultSha256\":\"";
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find(MARKER) {
        out.push_str(&rest[..pos]);
        out.push_str(MARKER);
        let after = &rest[pos + MARKER.len()..];
        let bytes = after.as_bytes();
        if bytes.len() >= 65 && bytes[..64].iter().all(u8::is_ascii_hexdigit) && bytes[64] == b'"' {
            out.push_str("<EPHEMERAL_SHA256>\"");
            rest = &after[65..];
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn replace_uuids(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 36 <= bytes.len()
            && is_uuid_slice(&bytes[i..i + 36])
            && (i == 0 || !bytes[i - 1].is_ascii_hexdigit())
            && (i + 36 == bytes.len() || !bytes[i + 36].is_ascii_hexdigit())
        {
            out.push_str("<UUID>");
            i += 36;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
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

fn replace_iso8601_timestamps(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(len) = match_iso8601_timestamp(&bytes[i..])
            && (i == 0 || !bytes[i - 1].is_ascii_digit())
        {
            out.push_str("<TIMESTAMP>");
            i += len;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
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

fn replace_loopback_ports(input: &str) -> String {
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
                    matched = Some((*host, end));
                    break;
                }
            }
        }
        if let Some((host, end)) = matched {
            out.push_str(host);
            out.push_str("<PORT>");
            i = end;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn replace_temp_paths(input: &str) -> String {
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
            out.push_str("<TMP_PATH>");
            i += len;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_path_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'"' | b'\'' | b',' | b')' | b'(' | b']' | b'[' | b'}' | b'{' | b';' | b':'
        )
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn resolve_repo_root(override_root: Option<&Path>) -> Result<PathBuf, String> {
    let raw = match override_root {
        Some(path) => path.to_path_buf(),
        None => env::current_dir().map_err(|err| format!("failed to read cwd: {err}"))?,
    };
    fs::canonicalize(&raw)
        .map_err(|err| format!("failed to resolve repo root {}: {err}", raw.display()))
}

fn resolve_server_target_dir(repo_root: &Path) -> PathBuf {
    match env::var("CARGO_TARGET_DIR") {
        Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => repo_root.join("server-rs/target"),
    }
}

fn ensure_clean_working_tree(repo_root: &Path) -> Result<(), String> {
    let status = run_git_raw(repo_root, &["status", "--porcelain=v1"])?;
    if !status.trim().is_empty() {
        return Err(format!(
            "refusing to generate completion report on dirty working tree:\n{}",
            status.trim_end()
        ));
    }
    Ok(())
}

fn run_git_trimmed(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let out = run_git_raw(repo_root, args)?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return Err(format!("git {} returned empty output", args.join(" ")));
    }
    Ok(trimmed.to_string())
}

fn run_git_raw(repo_root: &Path, args: &[&str]) -> Result<String, String> {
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
    use std::collections::BTreeMap;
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

    struct FakeRunner {
        responses: BTreeMap<String, CommandOutput>,
    }

    impl FakeRunner {
        fn with_volatile_run(variant: u8) -> Self {
            let (uuid_a, uuid_b, ts, sha, port, tmp, cargo_stderr) = if variant == 1 {
                (
                    "5c9d55ce-3e4f-4717-8308-ca7b86797e1f",
                    "cb6ca0ed-3b57-4a1b-8d83-32e0c2be67a3",
                    "2026-12-09T16:47:44.851392+00:00",
                    "2a8df567ec79650865bdf98204afbd518f7f6191fa0c2f498fae1b4e5424b8b2",
                    "54321",
                    "/var/folders/ab/cd123/T/af-journey-run-111",
                    "   Compiling af-design-model v0.1.0\n    Finished `release` profile in 1.62s\n",
                )
            } else {
                (
                    "0379c06e-8ba9-4ab7-9c2f-bd7567301442",
                    "b7d20c25-9dd9-4550-82f7-7dabfe7c1c1a",
                    "2026-12-09T16:48:19.446547+00:00",
                    "86d4250fd22c4406f6eb2bc1a9efa77c2b8cb8a2c5ab7789acac0e7f2c739c28",
                    "61234",
                    "/private/var/folders/xy/zz999/T/af-journey-run-222",
                    "",
                )
            };

            let mut responses = BTreeMap::new();
            responses.insert(
                "lint".to_string(),
                CommandOutput {
                    exit_code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                },
            );
            responses.insert(
                "policy_model".to_string(),
                CommandOutput {
                    exit_code: 0,
                    stdout: "설계(effective_policy) 입력 75497522 반례 0\n결과: 기대대로\n"
                        .to_string(),
                    stderr: cargo_stderr.to_string(),
                },
            );
            responses.insert(
                "check_model_drift".to_string(),
                CommandOutput {
                    exit_code: 0,
                    stdout: "OK policy_model\n".to_string(),
                    stderr: String::new(),
                },
            );
            responses.insert(
                "build_server_and_runner".to_string(),
                CommandOutput {
                    exit_code: 0,
                    stdout: String::new(),
                    stderr: cargo_stderr.to_string(),
                },
            );
            responses.insert(
                "journey:tests/journeys/feature/j01.journey.json".to_string(),
                CommandOutput {
                    exit_code: 0,
                    stdout: "{\"t0\":\"pass\"}\n".to_string(),
                    stderr: String::new(),
                },
            );
            responses.insert(
                "journey:tests/journeys/smoke/s01.journey.json".to_string(),
                CommandOutput {
                    exit_code: 1,
                    stdout: String::new(),
                    stderr: format!(
                        "ERROR: step1: http://127.0.0.1:{port} id={uuid_a} at {ts} dir={tmp}\n"
                    ),
                },
            );
            responses.insert(
                "redlist:tests/journeys-redlist/x01.journey.json".to_string(),
                CommandOutput {
                    exit_code: 0,
                    stdout: format!(
                        "x1: {{\"requestId\":\"{uuid_b}\",\"createdAt\":\"{ts}\",\"resultSha256\":\"{sha}\"}}\nstill red (expected): x01\n"
                    ),
                    stderr: String::new(),
                },
            );
            responses.insert(
                "redlist:tests/journeys-redlist/x02.journey.json".to_string(),
                CommandOutput {
                    exit_code: 0,
                    stdout: "db expected <= 0, got 1\nstill red (expected): x02\n".to_string(),
                    stderr: String::new(),
                },
            );
            Self { responses }
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
            self.responses
                .get(&spec.id)
                .cloned()
                .ok_or_else(|| format!("unexpected command id in FakeRunner: {}", spec.id))
        }
    }

    #[test]
    fn rejects_dirty_working_tree_for_modified_staged_and_untracked_files() {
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

        repo.write("untracked.txt", "dirty\n");
        let mut runner = FakeRunner::with_volatile_run(1);
        let err = generate_and_write_report(&opts, &mut runner).expect_err("untracked dirty");
        assert!(err.contains("dirty working tree"), "{err}");
        assert!(!out_file.exists());

        repo.git(&["add", "untracked.txt"]);
        let err_staged = generate_and_write_report(&opts, &mut runner).expect_err("staged dirty");
        assert!(err_staged.contains("dirty working tree"), "{err_staged}");
        assert!(!out_file.exists());

        repo.git(&["reset", "-q", "HEAD", "untracked.txt"]);
        fs::remove_file(repo.0.join("untracked.txt")).expect("remove untracked");
        repo.write(
            "tests/journeys/smoke/s01.journey.json",
            "{\"modified\":true}\n",
        );
        let err_mod = generate_and_write_report(&opts, &mut runner).expect_err("modified dirty");
        assert!(err_mod.contains("dirty working tree"), "{err_mod}");
        assert!(!out_file.exists());
    }

    #[test]
    fn identical_json_across_two_runs_with_different_uuids_timestamps_ports_and_paths() {
        let repo = TempGitRepo::new();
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
        assert_eq!(rep1.commit_sha.len(), 40);
        assert_eq!(rep1.tree_sha.len(), 40);
        assert_eq!(rep1.ci_unrun_tests_pending_lines, 3);
        assert_eq!(rep1.redlist_count, 2);
        assert_eq!(rep1.summary.journeys_total, 2);
        assert_eq!(rep1.summary.journeys_passed, 1);
        assert_eq!(rep1.summary.journeys_failed, 1);
        assert_eq!(rep1.summary.redlist_still_red, 2);
        assert!(!has_blocking_failure(&rep1));

        let _ = fs::remove_file(&out1);
        let _ = fs::remove_file(&out2);
    }

    #[test]
    fn exit_code_change_produces_different_hash_and_blocking_classification() {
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
        let base_x02 = base_report
            .redlist
            .iter()
            .find(|r| r.path.ends_with("x02.journey.json"))
            .expect("base x02");
        let changed_x02 = changed_report
            .redlist
            .iter()
            .find(|r| r.path.ends_with("x02.journey.json"))
            .expect("changed x02");
        assert_eq!(base_x02.exit_code, 0);
        assert_eq!(base_x02.outcome, "still_red");
        assert_eq!(changed_x02.exit_code, 1);
        assert_eq!(changed_x02.outcome, "unexpected_pass");
        assert_ne!(base_x02.log_sha256, changed_x02.log_sha256);
        assert!(has_blocking_failure(&changed_report));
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
}
