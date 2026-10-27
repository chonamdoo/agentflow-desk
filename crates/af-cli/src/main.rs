//! `af` — the single agentFlow binary (packaging r1 K1).
//!
//! Stage 1a so far: `--version`, `kit assets --list`, `boundary
//! --dump-constants`, `replay --run <id>` and the ledger half of `continue
//! --run <id>` (it records `run.blocked`; observation, render and
//! approval arrive with later stage-1 PRs), and the read-only host adapter
//! views `af host normalize|collect|transcript|capabilities` (design §8.2).
//! Arguments match exactly; there
//! is no prefix abbreviation. Anything else is a usage error (exit 2) that
//! writes nothing to stdout.
#![forbid(unsafe_code)]

mod host;
mod store;

use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use af_core::{Decision, Verdict, column, decide_read, needs_blocked_record};
use serde_json::{Map, Value, json};

use store::{AppendError, RunDir};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "usage: af --version | af kit assets --list | af boundary --dump-constants \
                     | af replay --run <uuidv7> | af continue --run <uuidv7> \
                     | af host normalize|capabilities --host <claude|generic> \
                     | af host collect --host <h> [--exit-code N|--signal N] \
                     | af host transcript --host <h> --transcript <path> --since <t> --until <t>";

enum Command {
    Version,
    KitAssetsList,
    BoundaryDumpConstants,
    Replay(String),
    Continue(String),
    Host(host::HostCommand),
}

/// A full, lowercase, hyphenated UUIDv7 (design §6 `--run <id>`).
fn is_uuidv7(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
        })
        && bytes[14] == b'7'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

fn parse(args: &[String]) -> Option<Command> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["--version"] => Some(Command::Version),
        ["kit", "assets", "--list"] => Some(Command::KitAssetsList),
        ["boundary", "--dump-constants"] => Some(Command::BoundaryDumpConstants),
        ["replay", "--run", id] if is_uuidv7(id) => Some(Command::Replay((*id).to_owned())),
        ["continue", "--run", id] if is_uuidv7(id) => Some(Command::Continue((*id).to_owned())),
        ["host", rest @ ..] => host::parse(rest).map(Command::Host),
        _ => None,
    }
}

/// A command's outcome: stdout text and exit code, or an error for stderr.
type Outcome = Result<(String, u8), (String, u8)>;

fn stub(command: &Command) -> String {
    match command {
        Command::Version => format!("af {VERSION}\n"),
        Command::KitAssetsList => {
            let mut out = String::new();
            for path in af_install::asset_paths() {
                out.push_str(&path);
                out.push('\n');
            }
            out
        }
        Command::BoundaryDumpConstants => format!("{}\n", af_boundary::dump_constants_json()),
        Command::Replay(_) | Command::Continue(_) | Command::Host(_) => {
            unreachable!("not a stub command")
        }
    }
}

/// Resolve the run directory from the working directory. Never guesses:
/// no repository, a broken pointer or no such run is exit 2.
fn open_run(run: &str) -> Result<RunDir, (String, u8)> {
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
    match RunDir::open(&common, run) {
        Ok(dir) => Ok(dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err((format!("no such run: {run}"), 2)),
        Err(e) => Err((format!("cannot open run {run}: {e}"), 1)),
    }
}

fn line(value: &impl serde::Serialize) -> String {
    let mut text = serde_json::to_string(value).expect("output serialises");
    text.push('\n');
    text
}

fn replay(run: &str) -> Outcome {
    let dir = open_run(run)?;
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let report = af_core::replay(&bytes, run, VERSION);
    let code = match report.verdict {
        Verdict::Reproduced => 0,
        Verdict::Diverged => 1,
        Verdict::Unverifiable => 2,
    };
    Ok((line(&report), code))
}

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC). Record metadata only; `next()` never reads it.
fn now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

fn blocked_record(run: &str, decision: &Decision) -> Map<String, Value> {
    let Decision::Blocked(blocked) = decision else {
        unreachable!("only blocked Decisions are recorded");
    };
    let uid = rustix::process::getuid().as_raw();
    let record = json!({
        "ts": now_rfc3339(),
        "type": "run.blocked",
        "run": run,
        "actor": {"kind": "controller", "user": {"uid": uid}},
        "payload": blocked,
        "schema": af_core::record::SCHEMA,
    });
    match record {
        Value::Object(map) => map,
        _ => unreachable!("built as an object"),
    }
}

fn exit_code(decision: &Decision) -> u8 {
    if decision.is_blocked() { 2 } else { 0 }
}

/// The ledger half of `continue`: compute `next()` from the tail, and when
/// it blocks with a Decision the ledger does not already record, CAS-append
/// `run.blocked`; a lost race recomputes from the new tail.
fn continue_run(run: &str) -> Outcome {
    let dir = open_run(run)?;
    for _ in 0..64 {
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
        let read = af_core::read(&bytes, run);
        let decision = decide_read(&read);
        let report = |appended: Vec<u64>| {
            line(&json!({"run": run, "decision": decision, "appended": appended}))
        };
        if read.error.is_some() {
            // Damage and newer schemas are reported, never written to.
            return Ok((report(vec![]), exit_code(&decision)));
        }
        let decisions = column(&read.ledger.records);
        if !needs_blocked_record(&read.ledger.records, &decisions, &decision) {
            return Ok((report(vec![]), exit_code(&decision)));
        }
        match dir.append(blocked_record(run, &decision), read.ledger.tail_hash()) {
            Ok(seq) => return Ok((report(vec![seq]), exit_code(&decision))),
            Err(AppendError::Conflict) => continue,
            Err(AppendError::Io(e)) => return Err((format!("cannot append: {e}"), 1)),
        }
    }
    Err(("ledger tail kept moving; nothing appended".to_owned(), 1))
}

fn run(command: &Command) -> Outcome {
    match command {
        Command::Replay(run) => replay(run),
        Command::Continue(run) => continue_run(run),
        Command::Host(command) => host::run(command),
        other => Ok((stub(other), 0)),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let Some(command) = parse(&args) else {
        let mut stderr = io::stderr().lock();
        let shown = args.join(" ");
        let _ = writeln!(stderr, "af: unknown or unsupported command: {shown:?}");
        let _ = writeln!(stderr, "{USAGE}");
        return ExitCode::from(2);
    };
    match run(&command) {
        Ok((text, code)) => {
            let mut stdout = io::stdout().lock();
            match stdout
                .write_all(text.as_bytes())
                .and_then(|()| stdout.flush())
            {
                Ok(()) => ExitCode::from(code),
                Err(_) => ExitCode::from(1),
            }
        }
        Err((message, code)) => {
            let _ = writeln!(io::stderr().lock(), "af: {message}");
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    const ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";

    #[test]
    fn only_the_known_commands_parse() {
        assert!(matches!(
            parse(&words(&["--version"])),
            Some(Command::Version)
        ));
        assert!(matches!(
            parse(&words(&["kit", "assets", "--list"])),
            Some(Command::KitAssetsList)
        ));
        assert!(matches!(
            parse(&words(&["boundary", "--dump-constants"])),
            Some(Command::BoundaryDumpConstants)
        ));
        assert!(matches!(
            parse(&words(&["replay", "--run", ID])),
            Some(Command::Replay(_))
        ));
        assert!(matches!(
            parse(&words(&["continue", "--run", ID])),
            Some(Command::Continue(_))
        ));
        for rejected in [
            &[][..],
            &["--versio"][..],
            &["-V"][..],
            &["kit", "assets"][..],
            &["boundary", "--dump"][..],
            &["install"][..],
            &["status"][..],
            &["replay"][..],
            &["replay", "--run"][..],
            &["continue", "--run", "0192F3A4-5B6C-7000-8000-000000000001"][..],
            &["replay", "--run", "0192f3a4-5b6c-4000-8000-000000000001"][..],
            &["replay", "--run", "0192f3a4-5b6c-7000-c000-000000000001"][..],
            &["replay", "--run", ID, "--run", ID][..],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn version_line_names_the_workspace_version() {
        assert_eq!(stub(&Command::Version), format!("af {VERSION}\n"));
    }

    #[test]
    fn timestamps_are_utc_rfc3339_seconds() {
        let ts = now_rfc3339();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z') && ts.as_bytes()[10] == b'T');
    }
}
