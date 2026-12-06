#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use af_journey_runner::fake_cli::run_fake_cli_main;
use af_journey_runner::sandbox::resolve_default_paths;
use af_journey_runner::self_test::run_class_a_self_tests;

fn parse_self_test_args(rest: &[String]) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    let mut server_bin = None;
    let mut migrations_dir = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--server-bin" => {
                let val = rest
                    .get(i + 1)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --server-bin".to_string())?;
                server_bin = Some(PathBuf::from(val));
                i += 2;
            }
            "--migrations-dir" => {
                let val = rest
                    .get(i + 1)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| "missing value for --migrations-dir".to_string())?;
                migrations_dir = Some(PathBuf::from(val));
                i += 2;
            }
            other => return Err(format!("unexpected argument: {other}")),
        }
    }
    Ok((server_bin, migrations_dir))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!("Usage: af-journey-runner <self-test|fake-cli> [args...]");
        return ExitCode::from(2);
    };
    if cmd == "fake-cli" {
        return ExitCode::from(u8::try_from(run_fake_cli_main(rest)).unwrap_or(1));
    }
    if matches!(cmd.as_str(), "-h" | "--help") {
        println!("Usage: af-journey-runner self-test [--server-bin <p>] [--migrations-dir <p>]");
        return ExitCode::SUCCESS;
    }
    if cmd != "self-test" {
        eprintln!("ERROR: unknown command: {cmd}");
        return ExitCode::from(1);
    }
    let (server_bin, migrations_dir) = match parse_self_test_args(rest) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("ERROR: {err}");
            return ExitCode::from(2);
        }
    };
    let res =
        resolve_default_paths(server_bin.as_deref(), migrations_dir.as_deref()).and_then(|p| {
            tokio::runtime::Runtime::new()
                .map_err(|e| e.to_string())?
                .block_on(run_class_a_self_tests(&p))
        });
    match res {
        Ok(()) => {
            println!(r#"{{"selfTests":"pass","count":3}}"#);
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ERROR: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parse_self_test_args_validates_values_and_rejects_dangling_or_extra() {
        let (srv, mig) = parse_self_test_args(&vec_s(&[
            "--server-bin",
            "/tmp/srv",
            "--migrations-dir",
            "/tmp/mig",
        ]))
        .expect("valid");
        assert_eq!(srv, Some(PathBuf::from("/tmp/srv")));
        assert_eq!(mig, Some(PathBuf::from("/tmp/mig")));
        assert_eq!(parse_self_test_args(&[]).expect("empty"), (None, None));
        assert!(parse_self_test_args(&vec_s(&["--server-bin"])).is_err());
        assert!(parse_self_test_args(&vec_s(&["--migrations-dir"])).is_err());
        assert!(parse_self_test_args(&vec_s(&["--server-bin", "--migrations-dir", "/m"])).is_err());
        assert!(parse_self_test_args(&vec_s(&["--unknown"])).is_err());
        assert!(parse_self_test_args(&vec_s(&["extra-positional"])).is_err());
    }
}
