#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::ExitCode;

use af_provider_exec::bench::{self, BenchOptions};
use af_provider_exec::env;
use af_provider_exec::envelope;
use af_provider_exec::error::{ExecError, ExecResult};
use af_provider_exec::harness;
use af_provider_exec::json::JsonValue;
use af_provider_exec::lock::{self, VerifyLockRequest};
use af_provider_exec::mcp_redact;
use af_provider_exec::rpc;
use af_provider_exec::scope;
use af_provider_exec::sha256;
use af_provider_exec::shim_report;
use af_provider_exec::skill_manifest;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(Some(output)) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{}", err.to_json().to_json_string());
            ExitCode::from(err.exit_code.clamp(1, 255) as u8)
        }
    }
}

fn dispatch(args: &[String]) -> ExecResult<Option<String>> {
    let Some((command, rest)) = args.split_first() else {
        return Err(ExecError::invalid_args(usage_summary()));
    };

    match command.as_str() {
        "sha256" => run_sha256(rest).map(Some),
        "verify-lock" => run_verify_lock(rest).map(Some),
        "check-scope" => run_check_scope(rest).map(Some),
        "sanitize-env" => run_sanitize_env(rest).map(Some),
        "resolve-harness" => run_resolve_harness(rest).map(Some),
        "frame-rpc" => {
            run_frame_rpc(rest)?;
            Ok(None)
        }
        "verify-skill-manifest" => run_verify_skill_manifest(rest).map(Some),
        "redact-mcp-target" => run_redact_mcp_target(rest).map(Some),
        "shim-report" => run_shim_report(rest).map(Some),
        "validate-envelope" => run_validate_envelope(rest).map(Some),
        "subscription-step" => run_subscription_step(rest).map(Some),
        "bench" => run_bench(rest).map(Some),
        "--help" | "-h" | "help" => Ok(Some(usage_summary().to_string())),
        "--version" | "-V" => Ok(Some(env!("CARGO_PKG_VERSION").to_string())),
        unknown => Err(ExecError::invalid_args(format!(
            "unknown subcommand '{unknown}'; {}",
            usage_summary()
        ))),
    }
}

fn usage_summary() -> &'static str {
    "usage: af-provider-exec <sha256|verify-lock|check-scope|sanitize-env|resolve-harness|frame-rpc|verify-skill-manifest|redact-mcp-target|shim-report|validate-envelope|subscription-step|bench> [options]"
}

fn next_flag_value(args: &[String], index: &mut usize, flag: &str) -> ExecResult<String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| ExecError::invalid_args(format!("missing value for {flag}")))
}

fn run_sha256(args: &[String]) -> ExecResult<String> {
    let mut file_path: Option<PathBuf> = None;
    let mut use_stdin = false;
    let mut as_json = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--file" => {
                file_path = Some(PathBuf::from(next_flag_value(args, &mut index, "--file")?));
            }
            "--stdin" => {
                use_stdin = true;
            }
            "--json" => {
                as_json = true;
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for sha256"
                )));
            }
        }
        index += 1;
    }

    let digest = match (file_path, use_stdin) {
        (Some(path), false) => sha256::digest_file(&path)?,
        (None, true) => sha256::digest_reader(io::stdin().lock())?,
        (Some(_), true) => {
            return Err(ExecError::invalid_args(
                "specify either --file or --stdin, not both",
            ));
        }
        (None, false) => {
            return Err(ExecError::invalid_args(
                "sha256 requires --file <path> or --stdin",
            ));
        }
    };

    if as_json {
        let mut map = BTreeMap::new();
        map.insert("ok".to_string(), JsonValue::Bool(true));
        map.insert("sha256".to_string(), JsonValue::string(digest));
        return Ok(JsonValue::Object(map).to_json_string());
    }
    Ok(digest)
}

fn run_verify_lock(args: &[String]) -> ExecResult<String> {
    let mut state_root: Option<PathBuf> = None;
    let mut provider: Option<String> = None;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--state-root" => {
                state_root = Some(PathBuf::from(next_flag_value(
                    args,
                    &mut index,
                    "--state-root",
                )?));
            }
            "--provider" => {
                provider = Some(next_flag_value(args, &mut index, "--provider")?);
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for verify-lock"
                )));
            }
        }
        index += 1;
    }

    let request = VerifyLockRequest {
        state_root: state_root
            .ok_or_else(|| ExecError::invalid_args("verify-lock requires --state-root <dir>"))?,
        provider: provider
            .ok_or_else(|| ExecError::invalid_args("verify-lock requires --provider <id>"))?,
    };

    let receipt = lock::verify_lock(&request)?;
    Ok(receipt.to_json_string())
}

fn run_check_scope(args: &[String]) -> ExecResult<String> {
    let mut provider: Option<String> = None;
    let mut scoped = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--provider" => {
                provider = Some(next_flag_value(args, &mut index, "--provider")?);
            }
            "--scoped" => {
                scoped = true;
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for check-scope"
                )));
            }
        }
        index += 1;
    }

    let provider_id =
        provider.ok_or_else(|| ExecError::invalid_args("check-scope requires --provider <id>"))?;
    let receipt = scope::check_scope(&provider_id, scoped)?;
    Ok(receipt.to_json_string())
}

fn validate_flag_key(key: &str, flag: &str) -> ExecResult<()> {
    if !env::is_valid_env_key(key) {
        return Err(ExecError::invalid_args(format!(
            "invalid env key for {flag}: must be non-empty without '=' or NUL"
        )));
    }
    Ok(())
}

fn collect_flag_keys(
    args: &[String],
    index: &mut usize,
    flag: &str,
    target: &mut BTreeSet<String>,
) -> ExecResult<()> {
    let first = next_flag_value(args, index, flag)?;
    if first.starts_with("--") {
        return Err(ExecError::invalid_args(format!("missing value for {flag}")));
    }
    validate_flag_key(&first, flag)?;
    target.insert(first);
    while let Some(next) = args.get(*index + 1) {
        if next.starts_with("--") {
            break;
        }
        *index += 1;
        validate_flag_key(next, flag)?;
        target.insert(next.clone());
    }
    Ok(())
}

fn run_sanitize_env(args: &[String]) -> ExecResult<String> {
    let mut allow = BTreeSet::new();
    let mut strip = BTreeSet::new();
    let mut force_stdin = false;
    let mut force_env = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--allow" => collect_flag_keys(args, &mut index, "--allow", &mut allow)?,
            "--strip" => collect_flag_keys(args, &mut index, "--strip", &mut strip)?,
            "--stdin" => force_stdin = true,
            "--from-env" => force_env = true,
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for sanitize-env"
                )));
            }
        }
        index += 1;
    }

    let source_env = match (force_stdin, force_env) {
        (true, false) => {
            let raw = env::read_bounded_utf8(io::stdin().lock())?;
            env::parse_env_json(&raw)?
        }
        (false, true) => env::collect_os_env(),
        (true, true) => {
            return Err(ExecError::invalid_args(
                "specify either --stdin or --from-env, not both",
            ));
        }
        (false, false) => {
            return Err(ExecError::invalid_args(
                "sanitize-env requires --stdin or --from-env",
            ));
        }
    };

    Ok(env::sanitize_to_json_string(&source_env, &allow, &strip))
}

fn run_resolve_harness(args: &[String]) -> ExecResult<String> {
    let mut name: Option<String> = None;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--harness" | "--provider" => {
                let flag = args[index].as_str();
                name = Some(next_flag_value(args, &mut index, flag)?);
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for resolve-harness"
                )));
            }
        }
        index += 1;
    }

    let target =
        name.ok_or_else(|| ExecError::invalid_args("resolve-harness requires --harness <name>"))?;
    let entry = harness::resolve_harness(&target)?;
    Ok(harness::format_resolution(&target, &entry).to_json_string())
}

fn run_frame_rpc(args: &[String]) -> ExecResult<()> {
    let mut max_line_bytes = rpc::DEFAULT_MAX_LINE_BYTES;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--max-line-bytes" => {
                let raw = next_flag_value(args, &mut index, "--max-line-bytes")?;
                max_line_bytes = raw.parse::<usize>().map_err(|_| {
                    ExecError::invalid_args(format!("invalid --max-line-bytes '{raw}'"))
                })?;
                if !(2..=rpc::MAX_ALLOWED_LINE_BYTES).contains(&max_line_bytes) {
                    return Err(ExecError::invalid_args(format!(
                        "--max-line-bytes must be between 2 and {}",
                        rpc::MAX_ALLOWED_LINE_BYTES
                    )));
                }
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for frame-rpc"
                )));
            }
        }
        index += 1;
    }

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    rpc::frame_stream(&mut reader, &mut writer, max_line_bytes)?;
    Ok(())
}

fn run_bench(args: &[String]) -> ExecResult<String> {
    let mut options = BenchOptions::new(1000);
    options.enforce_speed_gate = !cfg!(debug_assertions);
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--iterations" => {
                let raw = next_flag_value(args, &mut index, "--iterations")?;
                options.iterations = raw.parse::<usize>().map_err(|_| {
                    ExecError::invalid_args(format!("invalid --iterations '{raw}'"))
                })?;
            }
            "--require-runtime" => {
                let raw = next_flag_value(args, &mut index, "--require-runtime")?;
                match raw.as_str() {
                    "node" | "bun" => options.require_runtimes.push(raw),
                    "all" => {
                        options.require_runtimes.push("node".to_string());
                        options.require_runtimes.push("bun".to_string());
                    }
                    other => {
                        return Err(ExecError::invalid_args(format!(
                            "invalid --require-runtime '{other}' (expected node, bun, or all)"
                        )));
                    }
                }
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for bench"
                )));
            }
        }
        index += 1;
    }

    let report = bench::run_bench_with_options(&options)?;
    Ok(report.to_json_string())
}

fn run_verify_skill_manifest(args: &[String]) -> ExecResult<String> {
    let mut root: Option<PathBuf> = None;
    let mut use_stdin = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                root = Some(PathBuf::from(next_flag_value(args, &mut index, "--root")?));
            }
            "--stdin" => {
                use_stdin = true;
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for verify-skill-manifest"
                )));
            }
        }
        index += 1;
    }

    if !use_stdin {
        return Err(ExecError::invalid_args(
            "verify-skill-manifest requires --stdin",
        ));
    }
    let root_dir =
        root.ok_or_else(|| ExecError::invalid_args("verify-skill-manifest requires --root <abs>"))?;
    let raw = env::read_bounded_utf8_with_limit(
        io::stdin().lock(),
        skill_manifest::MAX_SKILL_MANIFEST_BYTES,
        "skill manifest",
    )
    .map_err(|err| ExecError::new("invalid_manifest", err.message, 2))?;
    let out = skill_manifest::verify_skill_manifest_str(&root_dir, &raw)?;
    Ok(out.to_json_string())
}

fn run_redact_mcp_target(args: &[String]) -> ExecResult<String> {
    let mut use_stdin = false;
    for arg in args {
        match arg.as_str() {
            "--stdin" => use_stdin = true,
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for redact-mcp-target"
                )));
            }
        }
    }
    if !use_stdin {
        return Err(ExecError::invalid_args(
            "redact-mcp-target requires --stdin",
        ));
    }
    let raw = env::read_bounded_utf8_with_limit(
        io::stdin().lock(),
        mcp_redact::MAX_REDACT_INPUT_BYTES,
        "redact record",
    )?;
    let mut out = String::with_capacity(256);
    mcp_redact::redact_mcp_target_write_json(&raw, &mut out)?;
    Ok(out)
}

fn run_shim_report(args: &[String]) -> ExecResult<String> {
    let mut zero_days: Option<i64> = None;
    let mut use_stdin = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--zero-days" => {
                let raw = next_flag_value(args, &mut index, "--zero-days")?;
                zero_days = Some(raw.parse::<i64>().map_err(|_| {
                    ExecError::invalid_args(format!("invalid --zero-days '{raw}'"))
                })?);
            }
            "--stdin" => {
                use_stdin = true;
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for shim-report"
                )));
            }
        }
        index += 1;
    }

    if !use_stdin {
        return Err(ExecError::invalid_args("shim-report requires --stdin"));
    }
    let days =
        zero_days.ok_or_else(|| ExecError::invalid_args("shim-report requires --zero-days <N>"))?;
    let raw = env::read_bounded_utf8_with_limit(
        io::stdin().lock(),
        shim_report::MAX_SHIM_REPORT_BYTES,
        "shim report",
    )
    .map_err(|err| ExecError::new("invalid_report_input", err.message, 2))?;
    let mut out = String::with_capacity(256);
    shim_report::compute_shim_report_write_json(days, &raw, &mut out)?;
    Ok(out)
}

fn run_validate_envelope(args: &[String]) -> ExecResult<String> {
    let mut kind: Option<String> = None;
    let mut use_stdin = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--kind" => {
                kind = Some(next_flag_value(args, &mut index, "--kind")?);
            }
            "--stdin" => {
                use_stdin = true;
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for validate-envelope"
                )));
            }
        }
        index += 1;
    }

    if !use_stdin {
        return Err(ExecError::invalid_args(
            "validate-envelope requires --stdin",
        ));
    }
    let kind_str = kind.ok_or_else(|| {
        ExecError::invalid_args("validate-envelope requires --kind extension|subscription")
    })?;
    let raw = env::read_bounded_utf8_with_limit(
        io::stdin().lock(),
        envelope::MAX_ENVELOPE_BYTES,
        "envelope",
    )
    .map_err(|err| ExecError::new("invalid_envelope", err.message, 2))?;
    if kind_str == "subscription" {
        let mut out = String::with_capacity(256);
        envelope::validate_subscription_write_json(&raw, &mut out)?;
        return Ok(out);
    }
    let out = envelope::validate_envelope_str(&kind_str, &raw)?;
    Ok(out.to_json_string())
}

fn run_subscription_step(args: &[String]) -> ExecResult<String> {
    let mut use_stdin = false;
    for arg in args {
        match arg.as_str() {
            "--stdin" => use_stdin = true,
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for subscription-step"
                )));
            }
        }
    }
    if !use_stdin {
        return Err(ExecError::invalid_args(
            "subscription-step requires --stdin",
        ));
    }
    let raw = env::read_bounded_utf8_with_limit(
        io::stdin().lock(),
        envelope::MAX_ENVELOPE_BYTES,
        "subscription step",
    )
    .map_err(|err| ExecError::new("invalid_envelope", err.message, 2))?;
    let mut out = String::with_capacity(128);
    envelope::subscription_step_write_json(&raw, &mut out)?;
    Ok(out)
}
