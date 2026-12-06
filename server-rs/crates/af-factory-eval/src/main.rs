#![forbid(unsafe_code)]

use std::process::ExitCode;

use af_factory_eval::run_cli_with_envs;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ci_env = std::env::var("CI").ok();
    let gha_env = std::env::var("GITHUB_ACTIONS").ok();
    let outcome = run_cli_with_envs(&args, ci_env.as_deref(), gha_env.as_deref());
    if !outcome.stdout.is_empty() {
        print!("{}", outcome.stdout);
    }
    if !outcome.stderr.is_empty() {
        eprint!("{}", outcome.stderr);
    }
    ExitCode::from(u8::try_from(outcome.exit_code).unwrap_or(1))
}
