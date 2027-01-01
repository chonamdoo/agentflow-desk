use std::ffi::OsString;
use std::io::{self, Write};
use std::process::{Command, ExitCode};

pub const SUBCOMMAND: &str = "mcp-env-exec";
pub const ENV_FLAG: &str = "--env";

struct ParsedArgs {
    mappings: Vec<(String, String)>,
    command: String,
    args: Vec<String>,
}

pub fn entry() -> Option<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some(SUBCOMMAND) {
        return None;
    }
    Some(match run_from_args(&args[1..]) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(io::stderr(), "af-desk-server {SUBCOMMAND}: {err}");
            ExitCode::FAILURE
        }
    })
}

fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut mappings = Vec::new();
    let mut idx = 0usize;
    while idx < args.len() {
        match args[idx].as_str() {
            ENV_FLAG => {
                let spec = args
                    .get(idx + 1)
                    .ok_or_else(|| "missing value after --env".to_string())?;
                let (alias, target) = spec
                    .split_once('=')
                    .ok_or_else(|| "invalid --env mapping".to_string())?;
                if alias.is_empty() || alias.contains('\0') {
                    return Err("invalid alias environment variable name".to_string());
                }
                if target.is_empty() || target.contains('=') || target.contains('\0') {
                    return Err("invalid target environment variable name".to_string());
                }
                mappings.push((alias.to_string(), target.to_string()));
                idx += 2;
            }
            "--" => {
                idx += 1;
                break;
            }
            other => {
                return Err(format!("unexpected option {other}"));
            }
        }
    }
    if mappings.is_empty() {
        return Err("missing --env mapping".to_string());
    }
    let command = args
        .get(idx)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing command after --".to_string())?
        .clone();
    let cmd_args = args[idx + 1..].to_vec();
    Ok(ParsedArgs {
        mappings,
        command,
        args: cmd_args,
    })
}

fn run_from_args(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let mut resolved: Vec<(String, String, OsString)> = Vec::with_capacity(parsed.mappings.len());
    for (alias, target) in parsed.mappings {
        let value = std::env::var_os(&alias)
            .ok_or_else(|| format!("missing environment variable {alias}"))?;
        resolved.push((alias, target, value));
    }
    let mut cmd = Command::new(&parsed.command);
    cmd.args(&parsed.args);
    for (alias, _, _) in &resolved {
        cmd.env_remove(alias);
    }
    for (_, target, value) in &resolved {
        cmd.env(target, value);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        Err(format!("failed to execute command: {err}"))
    }
    #[cfg(not(unix))]
    {
        Err("exec replacement is only supported on unix".to_string())
    }
}
