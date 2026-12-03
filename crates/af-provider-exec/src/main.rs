#![forbid(unsafe_code)]

use std::io::{self, BufReader, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use af_provider_exec::egress_ip;
use af_provider_exec::env;
use af_provider_exec::envelope;
use af_provider_exec::error::{ExecError, ExecResult};
use af_provider_exec::harness;
use af_provider_exec::lock::{self, VerifyLockRequest};
use af_provider_exec::mcp_redact;
use af_provider_exec::rpc;
use af_provider_exec::scope;
use af_provider_exec::sha256;
use af_provider_exec::shim_report;
use af_provider_exec::skill_manifest;

fn write_line(mut writer: impl Write, text: &str) {
    let _ = writer.write_all(text.as_bytes());
    let _ = writer.write_all(b"\n");
}

#[inline(never)]
fn join_parts(parts: &[&str]) -> String {
    let total: usize = parts.iter().map(|part| part.len()).sum();
    let mut out = String::with_capacity(total);
    for part in parts {
        out.push_str(part);
    }
    out
}

fn push_u64_dec(out: &mut String, mut n: u64) {
    if n == 0 {
        out.push('0');
        return;
    }
    let mut digits = [0u8; 20];
    let mut len = 0usize;
    while n > 0 {
        digits[len] = b'0' + (n % 10) as u8;
        n /= 10;
        len += 1;
    }
    while len > 0 {
        len -= 1;
        out.push(digits[len] as char);
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(Some(output)) => {
            write_line(io::stdout().lock(), &output);
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(err) => {
            let mut out = String::with_capacity(128);
            err.write_json_to(&mut out);
            write_line(io::stderr().lock(), &out);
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
        "check-egress-ip" => run_check_egress_ip(rest).map(Some),
        "--help" | "-h" | "help" => Ok(Some(usage_summary().to_string())),
        "--version" | "-V" => Ok(Some(env!("CARGO_PKG_VERSION").to_string())),
        unknown => Err(ExecError::invalid_args(join_parts(&[
            "unknown subcommand '",
            unknown,
            "'; ",
            usage_summary(),
        ]))),
    }
}

fn usage_summary() -> &'static str {
    "usage: af-provider-exec <sha256|verify-lock|check-scope|sanitize-env|resolve-harness|frame-rpc|verify-skill-manifest|redact-mcp-target|shim-report|validate-envelope|subscription-step|check-egress-ip> [options]"
}

fn unexpected_arg(flag: &str, cmd: &str) -> ExecError {
    ExecError::invalid_args(join_parts(&["unexpected argument '", flag, "' for ", cmd]))
}

fn require_stdin_only(args: &[String], cmd: &str) -> ExecResult<()> {
    let mut use_stdin = false;
    for arg in args {
        match arg.as_str() {
            "--stdin" => use_stdin = true,
            flag => return Err(unexpected_arg(flag, cmd)),
        }
    }
    if !use_stdin {
        return Err(ExecError::invalid_args(join_parts(&[
            cmd,
            " requires --stdin",
        ])));
    }
    Ok(())
}

fn next_flag_value(args: &[String], index: &mut usize, flag: &str) -> ExecResult<String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| ExecError::invalid_args(join_parts(&["missing value for ", flag])))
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
            flag => return Err(unexpected_arg(flag, "sha256")),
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
        return Ok(join_parts(&[r#"{"ok":true,"sha256":""#, &digest, r#""}"#]));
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
            flag => return Err(unexpected_arg(flag, "verify-lock")),
        }
        index += 1;
    }

    let request = VerifyLockRequest {
        state_root: state_root
            .ok_or_else(|| ExecError::invalid_args("verify-lock requires --state-root <dir>"))?,
        provider: provider
            .ok_or_else(|| ExecError::invalid_args("verify-lock requires --provider <id>"))?,
    };

    let mut out = String::with_capacity(256);
    lock::verify_lock_write_json(&request, &mut out)?;
    Ok(out)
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
            flag => return Err(unexpected_arg(flag, "check-scope")),
        }
        index += 1;
    }

    let provider_id =
        provider.ok_or_else(|| ExecError::invalid_args("check-scope requires --provider <id>"))?;
    let mut out = String::with_capacity(128);
    scope::check_scope_write_json(&provider_id, scoped, &mut out)?;
    Ok(out)
}

fn validate_flag_key(key: &str, flag: &str) -> ExecResult<()> {
    if !env::is_valid_env_key(key) {
        return Err(ExecError::invalid_args(join_parts(&[
            "invalid env key for ",
            flag,
            ": must be non-empty without '=' or NUL",
        ])));
    }
    Ok(())
}

fn collect_flag_keys(
    args: &[String],
    index: &mut usize,
    flag: &str,
    target: &mut Vec<String>,
) -> ExecResult<()> {
    let first = next_flag_value(args, index, flag)?;
    if first.starts_with("--") {
        return Err(ExecError::invalid_args(join_parts(&[
            "missing value for ",
            flag,
        ])));
    }
    validate_flag_key(&first, flag)?;
    target.push(first);
    while let Some(next) = args.get(*index + 1) {
        if next.starts_with("--") {
            break;
        }
        *index += 1;
        validate_flag_key(next, flag)?;
        target.push(next.clone());
    }
    Ok(())
}

fn run_sanitize_env(args: &[String]) -> ExecResult<String> {
    let mut allow = Vec::new();
    let mut strip = Vec::new();
    let mut force_stdin = false;
    let mut force_env = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--allow" => collect_flag_keys(args, &mut index, "--allow", &mut allow)?,
            "--strip" => collect_flag_keys(args, &mut index, "--strip", &mut strip)?,
            "--stdin" => force_stdin = true,
            "--from-env" => force_env = true,
            flag => return Err(unexpected_arg(flag, "sanitize-env")),
        }
        index += 1;
    }

    let mut out = String::with_capacity(256);
    match (force_stdin, force_env) {
        (true, false) => {
            let raw = env::read_bounded_utf8(io::stdin().lock())?;
            env::sanitize_json_str_into(&raw, &allow, &strip, &mut out)?;
        }
        (false, true) => {
            env::sanitize_os_env_into(&allow, &strip, &mut out);
        }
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
    }

    Ok(out)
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
            flag => return Err(unexpected_arg(flag, "resolve-harness")),
        }
        index += 1;
    }

    let target =
        name.ok_or_else(|| ExecError::invalid_args("resolve-harness requires --harness <name>"))?;
    let entry = harness::resolve_harness(&target)?;
    let mut out = String::with_capacity(192);
    harness::write_resolution_json(&target, &entry, &mut out);
    Ok(out)
}

fn run_frame_rpc(args: &[String]) -> ExecResult<()> {
    let mut max_line_bytes = rpc::DEFAULT_MAX_LINE_BYTES;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--max-line-bytes" => {
                let raw = next_flag_value(args, &mut index, "--max-line-bytes")?;
                max_line_bytes = raw.parse::<usize>().map_err(|_| {
                    ExecError::invalid_args(join_parts(&["invalid --max-line-bytes '", &raw, "'"]))
                })?;
                if !(2..=rpc::MAX_ALLOWED_LINE_BYTES).contains(&max_line_bytes) {
                    let mut msg = String::with_capacity(48);
                    msg.push_str("--max-line-bytes must be between 2 and ");
                    push_u64_dec(&mut msg, rpc::MAX_ALLOWED_LINE_BYTES as u64);
                    return Err(ExecError::invalid_args(msg));
                }
            }
            flag => return Err(unexpected_arg(flag, "frame-rpc")),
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
            flag => return Err(unexpected_arg(flag, "verify-skill-manifest")),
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
    let mut out = String::with_capacity(256);
    skill_manifest::verify_skill_manifest_write_json(&root_dir, &raw, &mut out)?;
    Ok(out)
}

fn run_redact_mcp_target(args: &[String]) -> ExecResult<String> {
    require_stdin_only(args, "redact-mcp-target")?;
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
                    ExecError::invalid_args(join_parts(&["invalid --zero-days '", &raw, "'"]))
                })?);
            }
            "--stdin" => {
                use_stdin = true;
            }
            flag => return Err(unexpected_arg(flag, "shim-report")),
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
            flag => return Err(unexpected_arg(flag, "validate-envelope")),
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
    let mut out = String::with_capacity(256);
    envelope::validate_envelope_write_json(&kind_str, &raw, &mut out)?;
    Ok(out)
}

fn run_subscription_step(args: &[String]) -> ExecResult<String> {
    require_stdin_only(args, "subscription-step")?;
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

fn run_check_egress_ip(args: &[String]) -> ExecResult<String> {
    let mut ip: Option<String> = None;
    let mut allow_loopback = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--ip" => {
                ip = Some(next_flag_value(args, &mut index, "--ip")?);
            }
            "--allow-loopback" => {
                allow_loopback = true;
            }
            flag => return Err(unexpected_arg(flag, "check-egress-ip")),
        }
        index += 1;
    }

    let addr = ip.ok_or_else(|| ExecError::invalid_args("check-egress-ip requires --ip <addr>"))?;
    let mut out = String::with_capacity(96);
    egress_ip::check_egress_ip_write_json(&addr, allow_loopback, &mut out)?;
    Ok(out)
}
