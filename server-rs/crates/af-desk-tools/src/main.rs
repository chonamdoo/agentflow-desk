#![forbid(unsafe_code)]

use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();
    let mut args = Vec::new();
    for raw in env::args_os().skip(1) {
        match raw.into_string() {
            Ok(s) => args.push(s),
            Err(_) => {
                let _ = writeln!(stderr, "af-desk-tools: non-UTF-8 argument is not supported");
                return ExitCode::from(2);
            }
        }
    }
    let code = match args.first().map(String::as_str) {
        Some("gen-ts-contracts") => {
            af_desk_tools::ts_contracts::run_cli(&args[1..], &mut stdout, &mut stderr)
        }
        Some("-h" | "--help") => {
            let _ = writeln!(
                stdout,
                "Usage: af-desk-tools <subcommand> [options]\n\nSubcommands:\n  gen-ts-contracts  Generate TypeScript contracts from af-protocol"
            );
            0
        }
        Some(other) => {
            let _ = writeln!(stderr, "af-desk-tools: unknown subcommand: {other}");
            2
        }
        None => {
            let _ = writeln!(stderr, "af-desk-tools: missing subcommand (try --help)");
            2
        }
    };
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
