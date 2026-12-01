#![forbid(unsafe_code)]

use std::env;
use std::io;
use std::process::ExitCode;

use af_skills_mcp::publish::{parse_cli_args, render_client_config};
use af_skills_mcp::transport::serve_stdio;
use af_skills_mcp::wire::SkillsWireState;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let opts = match parse_cli_args(&args) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };

    let wire = match SkillsWireState::from_embedded_with_mode(opts.only_id.as_deref(), opts.mode) {
        Ok(w) => w,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
    };

    if let Some(target) = opts.print_config {
        let bin_path = env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(ToString::to_string))
            .unwrap_or_else(|| "desk-skills".to_string());
        println!("{}", render_client_config(target, &bin_path, &opts));
        return ExitCode::SUCCESS;
    }

    #[cfg(feature = "sep2640-beta")]
    if let Some(addr) = opts.listen_local {
        return match af_skills_mcp::http::run_local(&wire, addr) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{err}");
                ExitCode::from(1)
            }
        };
    }

    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(err) = serve_stdio(&wire, stdin.lock(), stdout.lock()) {
        eprintln!("stdio transport error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
