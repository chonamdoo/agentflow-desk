#![forbid(unsafe_code)]

use std::env;
use std::io;
use std::process::ExitCode;

use af_skills_mcp::admin::{AdminError, is_admin_command, run_admin};
use af_skills_mcp::overlap::{OverlapCliError, is_overlap_command, run_overlap_cli};
use af_skills_mcp::publish::{parse_cli_args, render_client_config};
use af_skills_mcp::resolve_cli::{
    ResolveCliError, is_resolve_or_verify_command, run_resolve_or_verify_cli,
};
use af_skills_mcp::transport::serve_stdio;
use af_skills_mcp::wire::SkillsWireState;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if is_resolve_or_verify_command(&args) {
        return match run_resolve_or_verify_cli(&args) {
            Ok(outcome) => {
                println!("{}", outcome.output);
                ExitCode::from(outcome.exit_code)
            }
            Err(ResolveCliError::Usage(message)) => {
                eprintln!("{message}");
                ExitCode::from(2)
            }
            Err(ResolveCliError::Failed(message)) => {
                eprintln!("{message}");
                ExitCode::from(1)
            }
        };
    }
    if is_overlap_command(&args) {
        return match run_overlap_cli(&args) {
            Ok(outcome) => {
                println!("{}", outcome.output);
                if outcome.passed {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                }
            }
            Err(OverlapCliError::Usage(message)) => {
                eprintln!("{message}");
                ExitCode::from(2)
            }
            Err(OverlapCliError::Failed(message)) => {
                eprintln!("{message}");
                ExitCode::from(1)
            }
        };
    }
    if is_admin_command(&args) {
        return match run_admin(&args) {
            Ok(output) => {
                println!("{output}");
                ExitCode::SUCCESS
            }
            Err(AdminError::Usage(message)) => {
                eprintln!("{message}");
                ExitCode::from(2)
            }
            Err(AdminError::Failed(message)) => {
                eprintln!("{message}");
                ExitCode::from(1)
            }
        };
    }
    let opts = match parse_cli_args(&args) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };

    let built = match (&opts.store, &opts.channel) {
        (Some(store), Some(channel)) => {
            SkillsWireState::from_store(store, channel, opts.only_id.as_deref(), opts.mode)
        }
        _ => SkillsWireState::from_embedded_with_mode(opts.only_id.as_deref(), opts.mode),
    };
    let wire = match built {
        Ok(w) => {
            let w = match opts.ttl_ms {
                Some(ttl_ms) => w.with_ttl_ms(ttl_ms),
                None => w,
            };
            match opts.receipt_log {
                Some(ref path) => w.with_receipt_log(path.clone()),
                None => w,
            }
        }
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
    };

    if let Some(ref target) = opts.print_config {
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
