#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use af_shadow_verifier::cassette::load_cassette;
use af_shadow_verifier::replay::replay_cases;

struct CliArgs {
    legacy: String,
    candidate: String,
    cassette: PathBuf,
    token: Option<String>,
    token_file: Option<PathBuf>,
}

fn parse_args<I>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    let _program = iter.next();
    let Some(subcommand) = iter.next() else {
        return Err("missing subcommand; expected `replay`".to_string());
    };
    if subcommand != "replay" {
        return Err(format!("unknown subcommand `{subcommand}`; expected `replay`"));
    }

    let mut legacy: Option<String> = None;
    let mut candidate: Option<String> = None;
    let mut cassette: Option<PathBuf> = None;
    let mut token: Option<String> = None;
    let mut token_file: Option<PathBuf> = None;

    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--legacy" => {
                legacy = Some(
                    iter.next()
                        .ok_or_else(|| "missing value for --legacy".to_string())?,
                );
            }
            "--candidate" => {
                candidate = Some(
                    iter.next()
                        .ok_or_else(|| "missing value for --candidate".to_string())?,
                );
            }
            "--cassette" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --cassette".to_string())?;
                cassette = Some(PathBuf::from(raw));
            }
            "--token" => {
                token = Some(
                    iter.next()
                        .ok_or_else(|| "missing value for --token".to_string())?,
                );
            }
            "--token-file" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --token-file".to_string())?;
                token_file = Some(PathBuf::from(raw));
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }

    if token.is_some() && token_file.is_some() {
        return Err("pass either --token or --token-file, not both".to_string());
    }

    let legacy = legacy.ok_or_else(|| "missing required flag --legacy".to_string())?;
    let candidate = candidate.ok_or_else(|| "missing required flag --candidate".to_string())?;
    let cassette = cassette.ok_or_else(|| "missing required flag --cassette".to_string())?;

    Ok(CliArgs {
        legacy,
        candidate,
        cassette,
        token,
        token_file,
    })
}

fn read_token_file(path: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("failed to read --token-file {}: {err}", path.display()))?;
    let trimmed = raw.trim_end_matches(&['\r', '\n'][..]).to_string();
    if trimmed.is_empty() {
        return Err(format!("token file {} is empty", path.display()));
    }
    Ok(trimmed)
}

fn resolve_token(cli: &CliArgs) -> Result<Option<String>, String> {
    if let Some(tok) = &cli.token {
        if tok.is_empty() {
            return Err("--token must not be empty".to_string());
        }
        return Ok(Some(tok.clone()));
    }
    if let Some(path) = &cli.token_file {
        return Ok(Some(read_token_file(path)?));
    }
    if let Ok(env_tok) = env::var("AFDESK_TOKEN") {
        let trimmed = env_tok.trim_end_matches(&['\r', '\n'][..]).to_string();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed));
        }
    }
    Ok(None)
}

async fn run(cli: CliArgs) -> ExitCode {
    let token = match resolve_token(&cli) {
        Ok(token) => token,
        Err(msg) => {
            eprintln!("af-shadow-verifier: {msg}");
            return ExitCode::from(2);
        }
    };

    let cases = match load_cassette(&cli.cassette) {
        Ok(cases) => cases,
        Err(err) => {
            eprintln!("af-shadow-verifier: {err}");
            return ExitCode::from(2);
        }
    };

    let report = match replay_cases(&cli.legacy, &cli.candidate, &cases, token.as_deref()).await {
        Ok(report) => report,
        Err(err) => {
            eprintln!("af-shadow-verifier: {err}");
            return ExitCode::from(2);
        }
    };

    match serde_json::to_string(&report) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("af-shadow-verifier: failed to serialize report: {err}");
            return ExitCode::from(2);
        }
    }

    if report.mismatched == 0 {
        ExitCode::from(0)
    } else {
        ExitCode::from(1)
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match parse_args(env::args()) {
        Ok(cli) => cli,
        Err(msg) => {
            eprintln!(
                "af-shadow-verifier: {msg}\nusage: af-shadow-verifier replay --legacy <url> --candidate <url> --cassette <jsonl_path> [--token <str> | --token-file <path>]"
            );
            return ExitCode::from(2);
        }
    };
    run(cli).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_replay_cli_args_with_token_or_token_file() {
        let args = vec![
            "af-shadow-verifier",
            "replay",
            "--legacy",
            "http://127.0.0.1:3001",
            "--candidate",
            "http://127.0.0.1:3002",
            "--cassette",
            "/tmp/c.jsonl",
            "--token-file",
            "/tmp/token",
        ]
        .into_iter()
        .map(str::to_string);

        let parsed = parse_args(args).expect("valid args");
        assert_eq!(parsed.legacy, "http://127.0.0.1:3001");
        assert_eq!(parsed.candidate, "http://127.0.0.1:3002");
        assert_eq!(parsed.cassette, PathBuf::from("/tmp/c.jsonl"));
        assert_eq!(parsed.token_file, Some(PathBuf::from("/tmp/token")));
        assert_eq!(parsed.token, None);
    }

    #[test]
    fn rejects_conflicting_or_invalid_cli_args() {
        let missing_sub = parse_args(["af-shadow-verifier".to_string()]);
        assert!(missing_sub.is_err());

        let both_tokens = parse_args(
            [
                "af-shadow-verifier",
                "replay",
                "--legacy",
                "http://127.0.0.1:1",
                "--candidate",
                "http://127.0.0.1:2",
                "--cassette",
                "x.jsonl",
                "--token",
                "a",
                "--token-file",
                "/tmp/t",
            ]
            .into_iter()
            .map(str::to_string),
        );
        assert!(both_tokens.is_err());

        let unknown_flag = parse_args(
            [
                "af-shadow-verifier",
                "replay",
                "--legacy",
                "http://127.0.0.1:1",
                "--candidate",
                "http://127.0.0.1:2",
                "--cassette",
                "x.jsonl",
                "--bogus",
            ]
            .into_iter()
            .map(str::to_string),
        );
        assert!(unknown_flag.is_err());
    }

    #[test]
    fn resolves_token_from_file() {
        let dir = env::temp_dir();
        let path = dir.join(format!("af-sv-token-test-{}.txt", std::process::id()));
        fs::write(&path, "file-secret-tok\n").expect("write");
        let cli = CliArgs {
            legacy: "http://127.0.0.1:1".to_string(),
            candidate: "http://127.0.0.1:2".to_string(),
            cassette: PathBuf::from("c.jsonl"),
            token: None,
            token_file: Some(path.clone()),
        };
        let resolved = resolve_token(&cli).expect("resolve");
        let _ = fs::remove_file(&path);
        assert_eq!(resolved.as_deref(), Some("file-secret-tok"));
    }
}
