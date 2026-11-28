#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::Read as _;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use af_shadow_verifier::cassette::load_cassette;
use af_shadow_verifier::diff::redact::redact_sensitive_text;
use af_shadow_verifier::replay::{is_valid_bearer_header_token, replay_cases};

const MIN_TOKEN_CHARS: usize = 32;

struct CliArgs {
    legacy: String,
    candidate: String,
    cassette: PathBuf,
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
        return Err(format!(
            "unknown subcommand `{subcommand}`; expected `replay`"
        ));
    }

    let mut legacy: Option<String> = None;
    let mut candidate: Option<String> = None;
    let mut cassette: Option<PathBuf> = None;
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
            "--token-file" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --token-file".to_string())?;
                token_file = Some(PathBuf::from(raw));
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
        token_file,
    })
}

fn is_ecma_whitespace(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{0085}')
}

fn trim_ecma_whitespace(s: &str) -> &str {
    s.trim_matches(is_ecma_whitespace)
}

fn validate_token_length(source: &str, token: &str) -> Result<String, String> {
    let trimmed = trim_ecma_whitespace(token);
    if trimmed.is_empty() {
        return Err(format!("{source} is empty"));
    }
    if trimmed.encode_utf16().count() < MIN_TOKEN_CHARS {
        return Err(format!(
            "{source} must be at least {MIN_TOKEN_CHARS} characters"
        ));
    }
    if !is_valid_bearer_header_token(trimmed) {
        return Err(format!(
            "{source} contains characters not valid in an HTTP Authorization header"
        ));
    }
    Ok(trimmed.to_string())
}

fn read_token_file(path: &Path) -> Result<String, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW);

    let mut file = options
        .open(path)
        .map_err(|err| format!("failed to open --token-file {}: {err}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("failed to stat --token-file {}: {err}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "--token-file {} must be a regular file",
            path.display()
        ));
    }
    #[cfg(unix)]
    {
        let mode = meta.mode() & 0o777;
        if mode != 0o600 {
            return Err(format!(
                "--token-file {} permissions must be 0600, got {:04o}",
                path.display(),
                mode
            ));
        }
    }
    let mut raw = String::new();
    file.read_to_string(&mut raw)
        .map_err(|err| format!("failed to read --token-file {}: {err}", path.display()))?;
    validate_token_length(&format!("--token-file {}", path.display()), &raw)
}

fn resolve_token(cli: &CliArgs) -> Result<Option<String>, String> {
    if let Some(path) = &cli.token_file {
        return Ok(Some(read_token_file(path)?));
    }
    if let Ok(env_tok) = env::var("AFDESK_TOKEN")
        && !trim_ecma_whitespace(&env_tok).is_empty()
    {
        return Ok(Some(validate_token_length("AFDESK_TOKEN", &env_tok)?));
    }
    Ok(None)
}

fn format_cli_error(err: &impl std::fmt::Display) -> String {
    redact_sensitive_text(&err.to_string())
}

async fn run(cli: CliArgs) -> ExitCode {
    let token = match resolve_token(&cli) {
        Ok(token) => token,
        Err(msg) => {
            eprintln!("af-shadow-verifier: {}", format_cli_error(&msg));
            return ExitCode::from(2);
        }
    };

    let cases = match load_cassette(&cli.cassette) {
        Ok(cases) => cases,
        Err(err) => {
            eprintln!("af-shadow-verifier: {}", format_cli_error(&err));
            return ExitCode::from(2);
        }
    };

    let report = match replay_cases(&cli.legacy, &cli.candidate, &cases, token.as_deref()).await {
        Ok(report) => report,
        Err(err) => {
            eprintln!("af-shadow-verifier: {}", format_cli_error(&err));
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
                "af-shadow-verifier: {msg}\nusage: af-shadow-verifier replay --legacy <url> --candidate <url> --cassette <jsonl_path> [--token-file <path>]"
            );
            return ExitCode::from(2);
        }
    };
    run(cli).await
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn parses_valid_replay_cli_args_with_token_file() {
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
    }

    #[test]
    fn rejects_token_argv_flag_and_invalid_cli_args() {
        let missing_sub = parse_args(["af-shadow-verifier".to_string()]);
        assert!(missing_sub.is_err());

        let token_argv = parse_args(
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
                "secret-on-argv",
            ]
            .into_iter()
            .map(str::to_string),
        );
        assert!(token_argv.is_err());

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
    fn resolves_hardened_token_file_and_rejects_weak_files() {
        let dir = env::temp_dir();
        let pid = std::process::id();
        let valid_path = dir.join(format!("af-sv-token-ok-{pid}.txt"));
        let valid_token = "0123456789abcdef0123456789abcdef";
        fs::write(&valid_path, format!("{valid_token}\n")).expect("write");
        #[cfg(unix)]
        fs::set_permissions(&valid_path, fs::Permissions::from_mode(0o600)).expect("chmod");

        let cli = CliArgs {
            legacy: "http://127.0.0.1:1".to_string(),
            candidate: "http://127.0.0.1:2".to_string(),
            cassette: PathBuf::from("c.jsonl"),
            token_file: Some(valid_path.clone()),
        };
        assert_eq!(
            resolve_token(&cli).expect("resolve").as_deref(),
            Some(valid_token)
        );

        let bom_path = dir.join(format!("af-sv-token-bom-{pid}.txt"));
        fs::write(&bom_path, format!("\u{FEFF}{valid_token}\r\n")).expect("write");
        #[cfg(unix)]
        fs::set_permissions(&bom_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let bom_tok = read_token_file(&bom_path).expect("bom token");
        assert_eq!(bom_tok, valid_token);
        assert!(!bom_tok.contains('\u{FEFF}'));
        let _ = fs::remove_file(&bom_path);

        let sup_non_ascii = "\u{10000}".repeat(16);
        assert!(validate_token_length("non-ascii-header", &sup_non_ascii).is_err());
        let sup_short = "\u{10000}".repeat(15);
        assert!(validate_token_length("utf16-short", &sup_short).is_err());
        let ctl_nul = "0123456789abcdef\x000123456789abcdef";
        assert!(validate_token_length("ctl-nul", ctl_nul).is_err());
        let ctl_del = "0123456789abcdef\x7f0123456789abcdef";
        assert!(validate_token_length("ctl-del", ctl_del).is_err());

        let short_path = dir.join(format!("af-sv-token-short-{pid}.txt"));
        fs::write(&short_path, "too-short\n").expect("write");
        #[cfg(unix)]
        fs::set_permissions(&short_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        assert!(read_token_file(&short_path).is_err());
        let _ = fs::remove_file(&short_path);

        #[cfg(unix)]
        {
            fs::set_permissions(&valid_path, fs::Permissions::from_mode(0o644)).expect("chmod");
            assert!(read_token_file(&valid_path).is_err());
            fs::set_permissions(&valid_path, fs::Permissions::from_mode(0o600)).expect("chmod");

            let link_path = dir.join(format!("af-sv-token-link-{pid}.txt"));
            let _ = fs::remove_file(&link_path);
            symlink(&valid_path, &link_path).expect("symlink");
            assert!(read_token_file(&link_path).is_err());
            let _ = fs::remove_file(&link_path);
        }

        let _ = fs::remove_file(&valid_path);
    }

    #[test]
    fn format_cli_error_redacts_rejected_url_and_cassette_secrets() {
        use af_shadow_verifier::cassette::CassetteError;
        use af_shadow_verifier::replay::ReplayError;

        for err_str in [
            format_cli_error(&ReplayError::InvalidUrl {
                url: "https://alice:s3cret_pw@127.0.0.1:4317/cb?token=TOK_S".to_string(),
                message: "unsupported scheme https".to_string(),
            }),
            format_cli_error(&ReplayError::InvalidUrl {
                url: "http:/\t/alice:s3cret_pw@127.0.0.1:4317/cb?token=TOK_S".to_string(),
                message: "invalid uri character".to_string(),
            }),
            format_cli_error(&CassetteError::Parse {
                line: 1,
                message: "bad url https://alice:s3cret_pw@127.0.0.1:4317/cb?token=TOK_S"
                    .to_string(),
            }),
        ] {
            assert!(!err_str.contains("alice"), "leaked user in {err_str}");
            assert!(
                !err_str.contains("s3cret_pw"),
                "leaked password in {err_str}"
            );
            assert!(!err_str.contains("TOK_S"), "leaked token in {err_str}");
            assert!(err_str.contains("[REDACTED sha256:"));
        }
    }
}
