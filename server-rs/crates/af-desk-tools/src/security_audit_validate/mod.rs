pub mod common;
pub mod coverage_ledger;
pub mod findings;

use std::io::Write;
use std::path::Path;

const USAGE: &str = "Usage: af-security-audit-validate <coverage-ledger|findings> <path>";
const USAGE_LEDGER: &str =
    "Usage: af-security-audit-validate coverage-ledger <path-to-coverage-ledger.json>";
const USAGE_FINDINGS: &str =
    "Usage: af-security-audit-validate findings [--schema <path>] <path-to-findings.json>";

fn parse_findings_args(args: &[String]) -> Option<(Option<&Path>, &Path)> {
    let mut schema: Option<&Path> = None;
    let mut file: Option<&Path> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--schema" {
            if schema.is_some() || i + 1 >= args.len() {
                return None;
            }
            schema = Some(Path::new(&args[i + 1]));
            i += 2;
        } else if args[i].starts_with('-') || file.is_some() {
            return None;
        } else {
            file = Some(Path::new(&args[i]));
            i += 1;
        }
    }
    file.map(|f| (schema, f))
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        let _ = writeln!(stderr, "{USAGE}");
        return 1;
    };

    match cmd {
        "-h" | "--help" => {
            let _ = writeln!(stdout, "{USAGE}");
            let _ = writeln!(stdout, "  {USAGE_LEDGER}");
            let _ = writeln!(stdout, "  {USAGE_FINDINGS}");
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
        "findings" => {
            if matches!(args.get(1).map(String::as_str), Some("-h" | "--help")) && args.len() == 2 {
                let _ = writeln!(stdout, "{USAGE_FINDINGS}");
                return 0;
            }
            let Some((schema, file)) = parse_findings_args(&args[1..]) else {
                let _ = writeln!(stderr, "{USAGE_FINDINGS}");
                return 1;
            };
            findings::run_findings(file, schema, stdout, stderr)
        }
        _ => {
            let _ = writeln!(stderr, "{USAGE}");
            1
        }
    }
}
