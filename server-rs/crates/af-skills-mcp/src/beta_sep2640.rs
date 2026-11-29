use serde_json::{Map, Value, json};

use crate::catalog::{
    RpcErr, SkillCatalog, parse_optional_cursor, skill_inline_payload_json, skill_summary_json,
};
use crate::mcp_standard::build_handshake_payload;

pub const BETA_PROTOCOL_VERSION: &str = "2026-07-28";
pub const SKILLS_EXTENSION_KEY: &str = "io.modelcontextprotocol/skills";

/// Injects the Claude SEP-2640 skills capability extension into an initialize capabilities map.
pub fn inject_capabilities(capabilities: &mut Map<String, Value>) {
    capabilities.insert(
        "extensions".to_string(),
        json!({
            SKILLS_EXTENSION_KEY: {
                "listChanged": false
            }
        }),
    );
}

/// Builds the SEP-2640 `server/discover` payload.
pub fn discover_payload(
    server_name: &str,
    server_version: &str,
    include_standard_tools_and_prompts: bool,
) -> Value {
    build_handshake_payload(
        BETA_PROTOCOL_VERSION,
        server_name,
        server_version,
        include_standard_tools_and_prompts,
        Some(inject_capabilities),
    )
}

/// Dispatches isolated SEP-2640 beta methods, returning `None` for standard MCP methods.
pub fn try_dispatch(
    catalog: &SkillCatalog,
    method: &str,
    params: &Value,
    server_name: &str,
    server_version: &str,
    include_standard_tools_and_prompts: bool,
) -> Option<Result<Value, RpcErr>> {
    match method {
        "server/discover" => Some(Ok(discover_payload(
            server_name,
            server_version,
            include_standard_tools_and_prompts,
        ))),
        "skills/list" => Some(handle_skills_list(catalog, params)),
        "skills/get" => Some(handle_skills_get(catalog, params)),
        _ => None,
    }
}

fn handle_skills_list(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let cursor = parse_optional_cursor(params)?;
    let (entries, next_cursor) = catalog.paginate(cursor)?;
    let skills: Vec<Value> = entries.into_iter().map(skill_summary_json).collect();
    let mut obj = Map::new();
    obj.insert("skills".to_string(), Value::Array(skills));
    if let Some(nc) = next_cursor {
        obj.insert("nextCursor".to_string(), Value::String(nc));
    }
    Ok(Value::Object(obj))
}

fn handle_skills_get(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let uri = params.get("uri").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "Missing required string parameter 'uri'".to_string(),
        )
    })?;
    let Some(entry) = catalog.get_by_uri(uri) else {
        return Err((-32602, format!("Unknown or unapproved skill URI: {uri}")));
    };
    Ok(skill_inline_payload_json(entry))
}
