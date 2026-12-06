#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use af_journey_runner::fake_cli::run_fake_cli_main;
use af_journey_runner::sandbox::resolve_default_paths;
use af_journey_runner::self_test::run_class_a_self_tests;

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
    let val = |f: &str| {
        rest.windows(2)
            .find(|w| w[0] == f)
            .map(|w| PathBuf::from(&w[1]))
    };
    let bad = rest.iter().find(|a| {
        a.starts_with("--") && !matches!(a.as_str(), "--server-bin" | "--migrations-dir")
    });
    let res = if let Some(flag) = bad {
        Err(format!("unknown flag: {flag}"))
    } else {
        resolve_default_paths(
            val("--server-bin").as_deref(),
            val("--migrations-dir").as_deref(),
        )
        .and_then(|p| {
            tokio::runtime::Runtime::new()
                .map_err(|e| e.to_string())?
                .block_on(run_class_a_self_tests(&p))
        })
    };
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
