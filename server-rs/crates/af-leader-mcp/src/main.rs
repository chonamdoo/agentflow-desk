#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

use af_leader_mcp::config::LeaderBridgeConfig;
use af_leader_mcp::tools::LeaderBridgeState;
use af_leader_mcp::transport::serve_stdio;

fn main() -> ExitCode {
    let config = LeaderBridgeConfig::from_env();
    let state = LeaderBridgeState::new(config);
    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(err) = serve_stdio(&state, stdin.lock(), stdout.lock()) {
        eprintln!("af-leader-mcp stdio transport error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
