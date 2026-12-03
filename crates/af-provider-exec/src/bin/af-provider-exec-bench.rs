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
    "usage: af-provider-exec-bench [bench] [--iterations <N>] [--require-runtime <node|bun|all>] [--allow-missing-runtime]"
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
    options.enforce_speed_gate = !cfg!(debug_assertions);
    let mut custom_runtimes = false;
    let mut allow_missing_runtime = false;
    let mut index = 0;

    while index < bench_args.len() {
        match bench_args[index].as_str() {
            "--help" | "-h" => return Ok(usage_summary().to_string()),
            "--version" | "-V" => return Ok(env!("CARGO_PKG_VERSION").to_string()),
            "--iterations" => {
                let raw = next_flag_value(bench_args, &mut index, "--iterations")?;
                options.iterations = raw.parse::<usize>().map_err(|_| {
                    ExecError::invalid_args(format!("invalid --iterations '{raw}'"))
                })?;
            }
            "--require-runtime" => {
                let raw = next_flag_value(bench_args, &mut index, "--require-runtime")?;
                if !custom_runtimes {
                    options.require_runtimes.clear();
                    custom_runtimes = true;
                }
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
            "--allow-missing-runtime" => {
                allow_missing_runtime = true;
            }
            flag => {
                return Err(ExecError::invalid_args(format!(
                    "unexpected argument '{flag}' for bench"
                )));
            }
        }
        index += 1;
    }

    if allow_missing_runtime {
        options.require_runtimes.clear();
    }

    let report = bench::run_bench_with_options(&options)?;
    Ok(report.to_json_string())
}
