#![forbid(unsafe_code)]

use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

const SUBCOMMANDS: &str = "Subcommands: collect-improvement-signals, completion-report, contract-parity-gate, gen-design-tokens, gen-spacing-tokens, gen-third-party-notices, gen-ts-contracts, journey, mobile-real-server-ui-e2e, release-audit-gate, run-outcomes, settings-effect-gate, size-speed-gate, verify-change";

fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let Some((command, rest)) = args.split_first() else {
        let _ = writeln!(stderr, "Usage: af-desk-tools <subcommand> [args...]");
        let _ = writeln!(stderr, "{SUBCOMMANDS}");
        return 2;
    };
    match command.as_str() {
        "collect-improvement-signals" => {
            af_desk_tools::improvement_collectors::run_cli(rest, stdout, stderr)
        }
        "verify-change" => af_desk_tools::verify_change::run_cli(rest, stdout, stderr),
        "completion-report" => af_desk_tools::completion_report::run_cli(rest, stdout, stderr),
        "contract-parity-gate" => {
            af_desk_tools::contract_parity_gate::run_cli(rest, stdout, stderr)
        }
        "gen-design-tokens" => af_desk_tools::design_tokens::run_cli(rest, stdout, stderr),
        "gen-spacing-tokens" => af_desk_tools::spacing_tokens::run_cli(rest, stdout, stderr),
        "gen-third-party-notices" => {
            af_desk_tools::third_party_notices::run_cli(rest, stdout, stderr)
        }
        "gen-ts-contracts" => af_desk_tools::ts_contracts::run_cli(rest, stdout, stderr),
        "journey" => af_desk_tools::journey::run_cli(rest, stderr),
        #[cfg(unix)]
        "mobile-real-server-ui-e2e" => {
            af_desk_tools::mobile_real_server_ui_e2e::run_cli(rest, stdout, stderr)
        }
        "release-audit-gate" => af_desk_tools::release_audit_gate::run_cli(rest, stdout, stderr),
        "run-outcomes" => af_desk_tools::run_outcomes::run_cli(rest, stdout, stderr),
        "settings-effect-gate" => {
            af_desk_tools::settings_effect_gate::run_cli(rest, stdout, stderr)
        }
        "size-speed-gate" => af_desk_tools::size_speed_gate::run_cli(rest, stdout, stderr),
        "-h" | "--help" => {
            let _ = writeln!(stdout, "Usage: af-desk-tools <subcommand> [args...]");
            let _ = writeln!(stdout, "{SUBCOMMANDS}");
            0
        }
        other => {
            let _ = writeln!(stderr, "ERROR: unknown subcommand: {other}");
            let _ = writeln!(stderr, "{SUBCOMMANDS}");
            2
        }
    }
}

fn main() -> ExitCode {
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();
    let mut args = Vec::new();
    for raw in env::args_os().skip(1) {
        match raw.into_string() {
            Ok(arg) => args.push(arg),
            Err(_) => {
                let _ = writeln!(stderr, "ERROR: command-line argument is not valid UTF-8");
                return ExitCode::from(2);
            }
        }
    }
    let code = run_cli(&args, &mut stdout, &mut stderr);
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
