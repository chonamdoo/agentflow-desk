#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

use af_leader_mcp::config::LeaderBridgeConfig;
use af_leader_mcp::tools::LeaderBridgeState;
use af_leader_mcp::transport::serve_stdio;

fn main() -> ExitCode {
    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    if let Err(err) = serve_stdio(&state, io::stdin().lock(), io::stdout().lock()) {
        eprintln!("af-leader-mcp stdio transport error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
