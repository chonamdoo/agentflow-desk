#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use af_shadow_verifier::cassette::load_cassette;
use af_shadow_verifier::replay::replay_cases;

struct CliArgs {
    legacy: String,
    candidate: String,
    cassette: PathBuf,
    token: Option<String>,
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
            other => return Err(format!("unknown argument `{other}`")),
        }
    }

    let legacy = legacy.ok_or_else(|| "missing required flag --legacy".to_string())?;
    let candidate = candidate.ok_or_else(|| "missing required flag --candidate".to_string())?;
    let cassette = cassette.ok_or_else(|| "missing required flag --cassette".to_string())?;

    Ok(CliArgs {
        legacy,
        candidate,
        cassette,
        token,
    })
}

async fn run(cli: CliArgs) -> ExitCode {
    let cases = match load_cassette(&cli.cassette) {
        Ok(cases) => cases,
        Err(err) => {
            eprintln!("af-shadow-verifier: {err}");
            return ExitCode::from(2);
        }
    };

    let report = match replay_cases(&cli.legacy, &cli.candidate, &cases, cli.token.as_deref()).await {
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
                "af-shadow-verifier: {msg}\nusage: af-shadow-verifier replay --legacy <url> --candidate <url> --cassette <jsonl_path> [--token <str>]"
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
    fn parses_valid_replay_cli_args() {
        let args = vec![
            "af-shadow-verifier",
            "replay",
            "--legacy",
            "http://127.0.0.1:3001",
            "--candidate",
            "http://127.0.0.1:3002",
            "--cassette",
            "/tmp/c.jsonl",
            "--token",
            "secret-tok",
        ]
        .into_iter()
        .map(str::to_string);

        let parsed = parse_args(args).expect("valid args");
        assert_eq!(parsed.legacy, "http://127.0.0.1:3001");
        assert_eq!(parsed.candidate, "http://127.0.0.1:3002");
        assert_eq!(parsed.cassette, PathBuf::from("/tmp/c.jsonl"));
        assert_eq!(parsed.token.as_deref(), Some("secret-tok"));
    }

    #[test]
    fn rejects_invalid_cli_args() {
        let missing_sub = parse_args(["af-shadow-verifier".to_string()]);
        assert!(missing_sub.is_err());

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
}
