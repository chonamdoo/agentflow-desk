#![forbid(unsafe_code)]

use std::process::ExitCode;

use af_desk_server::agy_routing::routing_mcp_catalog_entry;
use af_desk_server::routes_batch4::mcp_endpoint::{MCP_SERVER_NAME, mcp_tools_list_payload};
use serde_json::{Value, json};

fn require_non_empty_tools(payload: &Value, label: &str) -> Result<Value, String> {
    let Some(tools) = payload.get("tools").and_then(Value::as_array) else {
        return Err(format!("{label} payload is missing 'tools' array"));
    };
    if tools.is_empty() {
        return Err(format!("{label} payload returned zero MCP tools"));
    }
    Ok(Value::Array(tools.clone()))
}

fn main() -> ExitCode {
    let desk_tools = match require_non_empty_tools(&mcp_tools_list_payload(), MCP_SERVER_NAME) {
        Ok(tools) => tools,
        Err(err) => {
            eprintln!("Failed to build MCP catalog: {err}");
            return ExitCode::from(1);
        }
    };
    let routing_entry = routing_mcp_catalog_entry();
    if let Err(err) = require_non_empty_tools(&routing_entry, "routing MCP") {
        eprintln!("Failed to build MCP catalog: {err}");
        return ExitCode::from(1);
    }
    let catalog = json!({
        "servers": [
            {
                "server": MCP_SERVER_NAME,
                "tools": desk_tools,
            },
            routing_entry,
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
