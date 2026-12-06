pub mod common;
pub mod coverage_ledger;

use std::io::Write;
use std::path::Path;

const USAGE: &str = "Usage: af-security-audit-validate <coverage-ledger> <path>";
const USAGE_LEDGER: &str =
    "Usage: af-security-audit-validate coverage-ledger <path-to-coverage-ledger.json>";

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        let _ = writeln!(stderr, "{USAGE}");
        return 1;
    };

    match cmd {
        "-h" | "--help" => {
            let _ = writeln!(stdout, "{USAGE}");
            let _ = writeln!(stdout, "  {USAGE_LEDGER}");
            0
        }
        "coverage-ledger" => {
            if matches!(args.get(1).map(String::as_str), Some("-h" | "--help")) && args.len() == 2 {
                let _ = writeln!(stdout, "{USAGE_LEDGER}");
                return 0;
            }
            if args.len() != 2 {
                let _ = writeln!(stderr, "{USAGE_LEDGER}");
                return 1;
            }
            coverage_ledger::run_coverage_ledger(Path::new(&args[1]), stdout, stderr)
        }
        _ => {
            let _ = writeln!(stderr, "{USAGE}");
            1
        }
    }
}
