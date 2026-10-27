//! `af` — the single agentFlow binary (packaging r1 K1).
//!
//! Stage 1a: `--version`, `kit assets --list`, `boundary --dump-constants`
//! and `sandbox probe|exec` (PR 8) exist. Arguments match exactly; there is
//! no prefix abbreviation. Anything else is a usage error (exit 2) that
//! writes nothing to stdout.
#![forbid(unsafe_code)]

mod sandbox_cmd;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "usage: af --version | af kit assets --list | af boundary --dump-constants | af sandbox probe | af sandbox exec ...";

enum Command {
    Version,
    KitAssetsList,
    BoundaryDumpConstants,
}

fn parse(args: &[String]) -> Option<Command> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["--version"] => Some(Command::Version),
        ["kit", "assets", "--list"] => Some(Command::KitAssetsList),
        ["boundary", "--dump-constants"] => Some(Command::BoundaryDumpConstants),
        _ => None,
    }
}

fn render(command: &Command) -> String {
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
    }
}

fn write_all(stdout: &str, stderr: &str, code: u8) -> ExitCode {
    let _ = io::stderr().lock().write_all(stderr.as_bytes());
    let mut out = io::stdout().lock();
    match out.write_all(stdout.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::from(code),
        Err(_) => ExitCode::from(1),
    }
}

fn main() -> ExitCode {
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    if raw.first().is_some_and(|word| word == "sandbox") {
        return match sandbox_cmd::parse(&raw[1..]) {
            Ok(command) => {
                let reply = sandbox_cmd::run(command);
                write_all(&reply.stdout, &reply.stderr, reply.code)
            }
            Err(message) => write_all(
                "",
                &format!("af: {message}\nusage: {}\n", sandbox_cmd::USAGE),
                2,
            ),
        };
    }
    let args: Vec<String> = raw
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let Some(command) = parse(&args) else {
        let mut stderr = io::stderr().lock();
        let shown = args.join(" ");
        let _ = writeln!(stderr, "af: unknown or unsupported command: {shown:?}");
        let _ = writeln!(stderr, "{USAGE}");
        return ExitCode::from(2);
    };
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(render(&command).as_bytes())
        .and_then(|()| stdout.flush())
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn only_the_three_stub_commands_parse() {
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
        for rejected in [
            &[][..],
            &["--versio"][..],
            &["-V"][..],
            &["kit", "assets"][..],
            &["boundary", "--dump"][..],
            &["install"][..],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn version_line_names_the_workspace_version() {
        assert_eq!(render(&Command::Version), format!("af {VERSION}\n"));
    }
}
