#![forbid(unsafe_code)]

use std::process::ExitCode;

use af_provider_exec::bench::{self, BenchOptions};
use af_provider_exec::error::{ExecError, ExecResult};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{}", err.to_json().to_json_string());
            ExitCode::from(err.exit_code.clamp(1, 255) as u8)
        }
    }
}

fn usage_summary() -> &'static str {
    "usage: af-provider-exec-bench [bench] [--iterations <N>] [--strict-vs-js] [--repo-root <dir>] [--allow-missing-bun] [--allow-missing-node]"
}

fn next_flag_value(args: &[String], index: &mut usize, flag: &str) -> ExecResult<String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| ExecError::invalid_args(format!("missing value for {flag}")))
}

fn dispatch(args: &[String]) -> ExecResult<String> {
    let bench_args = match args.first().map(String::as_str) {
        Some("bench") => &args[1..],
        Some("--help" | "-h" | "help") if args.len() == 1 => {
            return Ok(usage_summary().to_string());
        }
        Some("--version" | "-V") if args.len() == 1 => {
            return Ok(env!("CARGO_PKG_VERSION").to_string());
        }
        _ => args,
    };

    let mut options = BenchOptions::new(1000);
    let mut index = 0;

    while index < bench_args.len() {
        match bench_args[index].as_str() {
            "--iterations" => {
                let raw = next_flag_value(bench_args, &mut index, "--iterations")?;
                options.iterations = raw.parse::<usize>().map_err(|_| {
                    ExecError::invalid_args(format!("invalid --iterations '{raw}'"))
                })?;
            }
            "--strict-vs-js" => {
                options.strict_vs_js = true;
            }
            "--repo-root" => {
                let raw = next_flag_value(bench_args, &mut index, "--repo-root")?;
                options.repo_root = Some(std::path::PathBuf::from(raw));
            }
            "--allow-missing-bun" => {
                options.allow_missing_bun = true;
            }
            "--allow-missing-node" => {
                options.allow_missing_node = true;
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
