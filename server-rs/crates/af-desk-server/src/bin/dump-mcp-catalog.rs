#![forbid(unsafe_code)]

use std::process::ExitCode;

use af_desk_server::agy_routing::routing_mcp_catalog_entry;
use af_desk_server::routes_batch4::mcp_endpoint::{MCP_SERVER_NAME, mcp_tools_list_payload};
use serde_json::{Value, json};

fn main() -> ExitCode {
    let desk_tools = mcp_tools_list_payload()
        .get("tools")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let catalog = json!({
        "servers": [
            {
                "server": MCP_SERVER_NAME,
                "tools": desk_tools,
            },
            routing_mcp_catalog_entry(),
        ]
    });
    match serde_json::to_string_pretty(&catalog) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Failed to serialize MCP catalog: {err}");
            ExitCode::from(1)
        }
    }
}
