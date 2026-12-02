use af_skill_bundle::store::SKILL_MD;
use serde_json::{Map, Value, json};

use crate::catalog::{
    PublishedSkillFile, RpcErr, SkillCatalog, parse_optional_cursor, skill_inline_payload_json,
    skill_summary_json,
};

pub const STANDARD_PROTOCOL_VERSIONS: &[&str] =
    &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
pub const DEFAULT_STANDARD_PROTOCOL_VERSION: &str = "2025-06-18";

/// Optional callback that injects extension capabilities into handshake capabilities.
pub type CapabilityInjector = fn(&mut Map<String, Value>);

/// Negotiates an MCP protocol version against standard versions and an optional extension version.
pub fn negotiate_protocol_version(
    params: &Value,
    extra_supported: Option<&str>,
    default_version: &str,
) -> String {
    if let Some(requested) = params.get("protocolVersion").and_then(Value::as_str)
        && (STANDARD_PROTOCOL_VERSIONS.contains(&requested) || extra_supported == Some(requested))
    {
        return requested.to_string();
    }
    default_version.to_string()
}

/// Builds the shared MCP server handshake payload (`protocolVersion`, `serverInfo`, `capabilities`).
pub fn build_handshake_payload(
    protocol_version: &str,
    server_name: &str,
    server_version: &str,
    expose_tools_and_prompts: bool,
    inject_beta: Option<CapabilityInjector>,
) -> Value {
    let mut capabilities = Map::new();
    capabilities.insert("resources".to_string(), json!({ "listChanged": false }));
    if expose_tools_and_prompts {
        capabilities.insert("tools".to_string(), json!({ "listChanged": false }));
        capabilities.insert("prompts".to_string(), json!({ "listChanged": false }));
    }
    if let Some(inject) = inject_beta {
        inject(&mut capabilities);
    }

    json!({
        "protocolVersion": protocol_version,
        "serverInfo": {
            "name": server_name,
            "version": server_version
        },
        "capabilities": capabilities
    })
}

/// Builds the standard MCP `initialize` payload, with optional beta capability injection.
pub fn initialize_payload(
    params: &Value,
    server_name: &str,
    server_version: &str,
    expose_tools_and_prompts: bool,
    extra_supported_version: Option<&str>,
    default_version: &str,
    inject_beta: Option<CapabilityInjector>,
) -> Value {
    let protocol_version =
        negotiate_protocol_version(params, extra_supported_version, default_version);
    build_handshake_payload(
        &protocol_version,
        server_name,
        server_version,
        expose_tools_and_prompts,
        inject_beta,
    )
}

/// Handles standard MCP `resources/list`.
pub fn handle_resources_list(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    resources_list_with(catalog, params, |file| file.uri.as_str())
}

/// Lists all locked resources across published skills using the caller-selected URI per file.
pub fn resources_list_with(
    catalog: &SkillCatalog,
    params: &Value,
    uri_of: fn(&PublishedSkillFile) -> &str,
) -> Result<Value, RpcErr> {
    let cursor = parse_optional_cursor(params)?;
    let (items, next_cursor) = catalog.paginate_resources(cursor)?;
    let resources: Vec<Value> = items
        .into_iter()
        .map(|(entry, file)| {
            let mut obj = Map::new();
            obj.insert("uri".to_string(), json!(uri_of(file)));
            obj.insert(
                "name".to_string(),
                json!(format!("{}/{}", entry.name, file.rel_path)),
            );
            if file.rel_path == SKILL_MD {
                obj.insert("description".to_string(), json!(entry.description));
            }
            obj.insert("mimeType".to_string(), json!(file.mime_type));
            obj.insert("size".to_string(), json!(file.byte_len));
            obj.insert("digest".to_string(), json!(file.digest));
            Value::Object(obj)
        })
        .collect();
    let mut obj = Map::new();
    obj.insert("resources".to_string(), Value::Array(resources));
    if let Some(nc) = next_cursor {
        obj.insert("nextCursor".to_string(), Value::String(nc));
    }
    Ok(Value::Object(obj))
}

/// Handles standard MCP `resources/templates/list` (always empty static catalog).
pub fn handle_resources_templates_list() -> Value {
    json!({ "resourceTemplates": [] })
}

/// Handles standard MCP `resources/read` over exact allowlisted skill URIs.
pub fn handle_resources_read(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let uri = params.get("uri").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "Missing required string parameter 'uri'".to_string(),
        )
    })?;
    let Some(file) = catalog.get_file_by_uri(uri) else {
        return Err((-32602, format!("Unknown resource URI: {uri}")));
    };
    Ok(json!({
        "contents": [
            {
                "uri": file.uri,
                "mimeType": file.mime_type,
                "text": file.raw_text
            }
        ]
    }))
}

/// Handles standard MCP `tools/list` with strictly read-only skill discovery and fetch tools.
pub fn handle_tools_list() -> Value {
    let annotations = json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    });
    json!({
        "tools": [
            {
                "name": "skills_list",
                "description": "List verified immutable desk skills and their metadata.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "cursor": {
                            "type": "string",
                            "description": "Optional pagination cursor returned by a previous call."
                        }
                    },
                    "additionalProperties": false
                },
                "annotations": annotations
            },
            {
                "name": "skills_get",
                "description": "Fetch verified immutable SKILL.md content by exact URI or skill ID.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "uri": {
                            "type": "string",
                            "description": "Canonical skill URI (mutually exclusive with id and version)."
                        },
                        "id": {
                            "type": "string",
                            "description": "Skill identifier (mutually exclusive with uri)."
                        },
                        "version": {
                            "type": "string",
                            "description": "Optional exact skill release version when querying by id."
                        },
                        "expectedDigest": {
                            "type": "string",
                            "description": "Optional expected sha256:<hex> digest pin."
                        }
                    },
                    "additionalProperties": false
                },
                "annotations": annotations
            }
        ]
    })
}

/// Handles standard MCP `tools/call` for `skills_list` and `skills_get`.
pub fn handle_tools_call(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let name = params.get("name").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "Missing required string parameter 'name'".to_string(),
        )
    })?;
    let empty_args = Map::new();
    let args = match params.get("arguments") {
        None => &empty_args,
        Some(Value::Object(map)) => map,
        Some(_) => {
            return Err((
                -32602,
                "Parameter 'arguments' must be a JSON object".to_string(),
            ));
        }
    };

    match name {
        "skills_list" => call_skills_list(catalog, args),
        "skills_get" => call_skills_get(catalog, args),
        _ => Err((-32602, format!("Unknown tool: {name}"))),
    }
}

/// Handles standard MCP `prompts/list`.
pub fn handle_prompts_list(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let cursor = parse_optional_cursor(params)?;
    let (entries, next_cursor) = catalog.paginate(cursor)?;
    let prompts: Vec<Value> = entries
        .into_iter()
        .map(|entry| {
            json!({
                "name": entry.id,
                "description": entry.description,
                "arguments": [
                    {
                        "name": "task",
                        "description": "Optional task context to apply this skill to.",
                        "required": false
                    },
                    {
                        "name": "version",
                        "description": "Optional exact skill release version.",
                        "required": false
                    }
                ]
            })
        })
        .collect();
    let mut obj = Map::new();
    obj.insert("prompts".to_string(), Value::Array(prompts));
    if let Some(nc) = next_cursor {
        obj.insert("nextCursor".to_string(), Value::String(nc));
    }
    Ok(Value::Object(obj))
}

/// Handles standard MCP `prompts/get` returning verified skill instructions.
pub fn handle_prompts_get(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let name = params.get("name").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "Missing required string parameter 'name'".to_string(),
        )
    })?;
    let empty_args = Map::new();
    let args = match params.get("arguments") {
        None => &empty_args,
        Some(Value::Object(map)) => map,
        Some(_) => {
            return Err((
                -32602,
                "Parameter 'arguments' must be a JSON object".to_string(),
            ));
        }
    };
    validate_allowed_string_keys(args, &["task", "version"])?;

    let version = args.get("version").and_then(Value::as_str);
    let task = args.get("task").and_then(Value::as_str);
    let entry = catalog.get_by_id(name, version)?;

    let text = match task {
        Some(t) if !t.is_empty() => format!("{}\n\n---\nTask:\n{}", entry.raw_text, t),
        _ => entry.raw_text.clone(),
    };

    Ok(json!({
        "description": entry.description,
        "messages": [
            {
                "role": "user",
                "content": {
                    "type": "text",
                    "text": text
                }
            }
        ]
    }))
}

fn call_skills_list(catalog: &SkillCatalog, args: &Map<String, Value>) -> Result<Value, RpcErr> {
    validate_allowed_string_keys(args, &["cursor"])?;
    let cursor = args.get("cursor").and_then(Value::as_str);
    let (entries, next_cursor) = catalog.paginate(cursor)?;
    let skills: Vec<Value> = entries.into_iter().map(skill_summary_json).collect();
    let mut structured = Map::new();
    structured.insert("skills".to_string(), Value::Array(skills));
    if let Some(nc) = next_cursor {
        structured.insert("nextCursor".to_string(), Value::String(nc));
    }
    wrap_tool_result(Value::Object(structured))
}

fn call_skills_get(catalog: &SkillCatalog, args: &Map<String, Value>) -> Result<Value, RpcErr> {
    validate_allowed_string_keys(args, &["uri", "id", "version", "expectedDigest"])?;
    let uri = args.get("uri").and_then(Value::as_str);
    let id = args.get("id").and_then(Value::as_str);
    let version = args.get("version").and_then(Value::as_str);
    let expected_digest = args.get("expectedDigest").and_then(Value::as_str);

    let entry = match (uri, id, version) {
        (Some(u), None, None) => catalog
            .get_by_uri(u)
            .ok_or_else(|| (-32602, format!("Unknown or unapproved skill URI: {u}")))?,
        (Some(_), _, _) => {
            return Err((
                -32602,
                "Parameter 'uri' cannot be combined with 'id' or 'version'".to_string(),
            ));
        }
        (None, Some(skill_id), ver) => catalog.get_by_id(skill_id, ver)?,
        (None, None, _) => {
            return Err((
                -32602,
                "Provide either 'uri' or 'id' to fetch a skill".to_string(),
            ));
        }
    };

    if let Some(expected) = expected_digest
        && expected != entry.digest
    {
        return Err((
            -32602,
            format!(
                "Skill digest mismatch for {}: expected {expected}, got {}",
                entry.uri, entry.digest
            ),
        ));
    }

    wrap_tool_result(skill_inline_payload_json(entry))
}

fn wrap_tool_result(structured: Value) -> Result<Value, RpcErr> {
    let encoded = serde_json::to_string_pretty(&structured)
        .map_err(|e| (-32603, format!("Failed to encode tool output: {e}")))?;
    Ok(json!({
        "content": [
            {
                "type": "text",
                "text": encoded
            }
        ],
        "structuredContent": structured,
        "isError": false
    }))
}

fn validate_allowed_string_keys(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), RpcErr> {
    for (k, v) in map {
        if !allowed.contains(&k.as_str()) {
            return Err((-32602, format!("Unknown argument '{k}'")));
        }
        if !v.is_string() {
            return Err((-32602, format!("Argument '{k}' must be a string")));
        }
    }
    Ok(())
}
