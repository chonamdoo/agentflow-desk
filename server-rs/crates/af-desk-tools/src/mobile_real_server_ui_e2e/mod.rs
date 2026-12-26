mod android;
mod fixture_server;
mod ios;
mod process;

use process::checked;
use std::env;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::timeout;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "af-desk-tools mobile-real-server-ui-e2e [--platform android|ios|both] [--port PORT] [--avd NAME] [--ios-device NAME] [--server-bin PATH]";

#[derive(Debug, PartialEq)]
enum Platform {
    Android,
    Ios,
    Both,
}

#[derive(Debug)]
struct Options {
    platform: Platform,
    port: u16,
    avd: String,
    ios_device: String,
    server_bin: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Options> {
    let mut options = Options {
        platform: Platform::Both,
        port: 0,
        avd: "Medium_Phone".into(),
        ios_device: "iPhone 18 Pro".into(),
        server_bin: None,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (flag, value) = match arg.split_once('=') {
            Some(pair) => pair,
            None => (
                arg.as_str(),
                args.next()
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| format!("missing value for {arg}"))?
                    .as_str(),
            ),
        };
        match flag {
            "--platform" => {
                options.platform = match value {
                    "android" => Platform::Android,
                    "ios" => Platform::Ios,
                    "both" | "all" => Platform::Both,
                    _ => return Err(format!("unknown platform {value}").into()),
                }
            }
            "--port" => options.port = value.parse()?,
            "--avd" => options.avd = value.to_owned(),
            "--ios-device" => options.ios_device = value.to_owned(),
            "--server-bin" => options.server_bin = Some(value.into()),
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    Ok(options)
}

async fn server_binary(repo: &Path, explicit: Option<PathBuf>) -> Result<PathBuf> {
    let target = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("server-rs/target"));
    let built = target.join("debug/af-desk-server");
    let mut rejected: Option<PathBuf> = None;
    let from_env = match explicit {
        Some(path) => Some(path),
        None => match crate::test_binaries::check_server_bin_for_reuse(
            env::var_os(crate::test_binaries::SERVER_BIN_ENV).as_deref(),
            env::var_os(crate::test_binaries::SERVER_BIN_ENV_ALIAS).as_deref(),
            repo,
            "debug",
            &crate::test_binaries::ServerBinFeatures::Plain,
        )
        .map_err(std::io::Error::other)?
        {
            crate::test_binaries::ServerBinCheck::Reuse(path) => Some(path),
            crate::test_binaries::ServerBinCheck::Missing => None,
            crate::test_binaries::ServerBinCheck::Fallback { path, reason } => {
                eprintln!("warning: {reason}; falling back to built server binary");
                rejected = Some(std::fs::canonicalize(&path).unwrap_or(path));
                None
            }
        },
    };
    if let Some(path) = from_env
        && path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    {
        return Ok(path.canonicalize()?);
    }
    let built_matches_rejected = rejected.as_ref().is_some_and(|bad| {
        bad == &built || std::fs::canonicalize(&built).is_ok_and(|canon| &canon == bad)
    });
    if !built_matches_rejected
        && built
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    {
        match crate::test_binaries::check_server_bin_for_reuse(
            Some(built.as_os_str()),
            None,
            repo,
            "debug",
            &crate::test_binaries::ServerBinFeatures::Plain,
        )
        .map_err(std::io::Error::other)?
        {
            crate::test_binaries::ServerBinCheck::Reuse(path) => return Ok(path.canonicalize()?),
            crate::test_binaries::ServerBinCheck::Fallback { reason, .. } => {
                eprintln!("warning: {reason}; rebuilding server binary");
            }
            crate::test_binaries::ServerBinCheck::Missing => {}
        }
    }
    checked(
        Command::new("cargo")
            .args(["build", "--locked", "--manifest-path"])
            .arg(repo.join("server-rs/Cargo.toml"))
            .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
            .arg("--target-dir")
            .arg(&target),
    )
    .await?;
    Ok(built.canonicalize()?)
}

async fn run(options: Options) -> Result<i32> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let mut emulator = None;
    let mut shutdown_sim = None;
    let work = async {
        let bin = server_binary(&repo, options.server_bin).await?;
        let root = tempfile::Builder::new()
            .prefix("af-mobile-ui-e2e-")
            .tempdir()?;
        let server = fixture_server::Server::start(&repo, &bin, options.port, root.path()).await?;
        server.seed().await?;
        if options.platform != Platform::Ios {
            android::run(&server, &repo, &options.avd, root.path(), &mut emulator).await?;
            android::shutdown(&mut emulator).await;
        }
        if options.platform != Platform::Android {
            ios::run(&server, &repo, &options.ios_device, &mut shutdown_sim).await?;
        }
        Ok(0)
    };
    let result = tokio::select! { biased;
        _ = interrupt.recv() => Ok(130),
        _ = terminate.recv() => Ok(143),
        _ = hangup.recv() => Ok(129),
        r = work => r
    };
    android::shutdown(&mut emulator).await;
    if let Some(udid) = shutdown_sim {
        let cleanup: Result<()> = async {
            timeout(
                Duration::from_secs(45),
                checked(Command::new("xcrun").args(["simctl", "shutdown", &udid])),
            )
            .await??;
            Ok(())
        }
        .await;
        if let Err(err) = cleanup {
            if matches!(result, Ok(0)) {
                return Err(err);
            }
            eprintln!("simulator shutdown failed: {err}");
        }
    }
    result
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    if args.iter().any(|s| s == "--help" || s == "-h") {
        let _ = writeln!(stdout, "{USAGE}");
        return 0;
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(err) => {
            let _ = writeln!(stderr, "{err}\n{USAGE}");
            return 2;
        }
    };
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Into::into)
        .and_then(|rt| rt.block_on(run(options)));
    result.unwrap_or_else(|err| {
        let _ = writeln!(stderr, "{err}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_platforms_defaults_and_overrides() {
        let parse_args = |s: &[&str]| parse(&s.iter().map(|v| v.to_string()).collect::<Vec<_>>());
        assert_eq!(parse_args(&[]).unwrap().platform, Platform::Both);
        for both in ["both", "all"] {
            assert_eq!(
                parse_args(&["--platform", both]).unwrap().platform,
                Platform::Both
            );
        }
        let opts = parse_args(&[
            "--platform=ios",
            "--port",
            "4521",
            "--ios-device",
            "iPhone 18",
            "--avd",
            "Pixel",
            "--server-bin",
            "./server",
        ])
        .unwrap();
        assert_eq!((opts.platform, opts.port), (Platform::Ios, 4521));
        assert_eq!(
            (opts.avd.as_str(), opts.ios_device.as_str()),
            ("Pixel", "iPhone 18")
        );
        assert_eq!(opts.server_bin.unwrap(), Path::new("./server"));
        for bad in [
            &["--platform", "web"][..],
            &["--port", "65536"],
            &["--avd"],
            &["--avd", "--port"],
            &["--unknown", "x"],
        ] {
            assert!(parse_args(bad).is_err());
        }
    }

    #[test]
    fn redacts_pair_arguments_and_echoed_output() {
        for line in [
            "openurl agentflow://pair?host=local",
            "echo code=abc",
            "am instrument -e afdesk_pair_uri",
        ] {
            assert_eq!(process::redact(line), "<REDACTED>");
        }
        assert_eq!(process::redact("OK (1 test)"), "OK (1 test)");
    }
}
