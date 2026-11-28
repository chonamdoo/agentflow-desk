#![forbid(unsafe_code)]

use std::env;
use std::io;
use std::process::ExitCode;

use af_skills_mcp::publish::parse_cli_args;
use af_skills_mcp::transport::serve_stdio;
use af_skills_mcp::wire::SkillsWireState;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let only_id = match parse_cli_args(&args) {
        Ok(id) => id,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };

    let wire = match SkillsWireState::from_embedded(only_id.as_deref()) {
        Ok(w) => w,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(err) = serve_stdio(&wire, stdin.lock(), stdout.lock()) {
        eprintln!("stdio transport error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
