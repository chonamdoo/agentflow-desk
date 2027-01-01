use std::collections::BTreeMap;

use af_skill_bundle::auto_resolve::{
    AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, MAX_AUTO_SKILLS_LIMIT, SkillCandidate,
    WorkspaceStack, resolve_auto_skills_from_candidates,
};
use af_skill_bundle::store::SKILL_MD;
use serde_json::{Map, Value, json};

use crate::catalog::{
    PublishedSkillEntry, PublishedSkillFile, RpcErr, SkillCatalog, parse_optional_cursor,
    skill_inline_payload_json, skill_summary_json,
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
        let message = crate::catalog::withdrawn_error_for_uri(uri)
            .unwrap_or_else(|| format!("Unknown resource URI: {uri}"));
        return Err((-32602, message));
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

fn closed_object(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let properties: Map<String, Value> = fields
        .into_iter()
        .map(|(name, schema)| (name.to_owned(), schema))
        .collect();
    let required: Vec<_> = properties.keys().collect();
    json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false})
}

fn array_of(items: Value) -> Value {
    json!({"type":"array","items":items})
}

fn skill_output_schema(inline: bool) -> Value {
    let string = json!({"type":"string"});
    let nullable = json!({"type":["string","null"]});
    let file_fields = [
        ("uri", string.clone()),
        ("relPath", string.clone()),
        ("mimeType", string.clone()),
        ("bytes", json!({"type":"integer"})),
        ("digest", string.clone()),
    ];
    let text = inline.then(|| ("text", string.clone()));
    let file = closed_object(file_fields.into_iter().chain(text));
    let mut manifest = closed_object([
        ("name", string.clone()),
        ("description", string.clone()),
        ("license", nullable.clone()),
        (
            "metadata",
            closed_object([
                ("version", nullable.clone()),
                ("author", nullable.clone()),
                ("origin", nullable),
            ]),
        ),
    ]);
    manifest["description"] = json!(
        "Standard frontmatter fields. The verified SKILL.md returned by skills_get retains all original fields."
    );
    closed_object([
        ("uri", string.clone()),
        ("id", string.clone()),
        ("name", string.clone()),
        ("version", string.clone()),
        ("description", string),
        ("manifest", manifest),
        ("files", array_of(file)),
    ])
}

fn search_output_schema() -> Value {
    let string = json!({"type":"string"});
    let strings = array_of(string.clone());
    let hit = closed_object([
        ("uri", string.clone()),
        ("id", string.clone()),
        ("name", string.clone()),
        ("version", string.clone()),
        ("description", string.clone()),
        ("digest", string.clone()),
        ("treeDigest", string.clone()),
        ("pinnedRef", string.clone()),
        ("bytes", json!({"type":"integer"})),
        ("score", json!({"type":"integer"})),
        ("reasons", strings.clone()),
        ("matchedStacks", strings.clone()),
    ]);
    closed_object([
        ("taskKind", string),
        ("stacks", strings),
        ("query", json!({"type":["string","null"]})),
        ("skills", array_of(hit)),
    ])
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
                "outputSchema": closed_object([
                    ("skills", array_of(skill_output_schema(false))),
                    ("nextCursor", json!({"type":["string","null"]})),
                ]),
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
                "outputSchema": closed_object([
                    ("resultType", json!({"type":"string","const":"inline"})),
                    ("ttlMs", json!({"type":"integer"})),
                    ("cacheScope", json!({"type":"string"})),
                    ("skill", skill_output_schema(true)),
                ]),
                "annotations": annotations
            },
            {
                "name": "search_skills",
                "description": "Search and rank verified embedded skills by tech stacks, task kind, and optional query hint.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Optional search query or task hint to rank matching skills."
                        },
                        "stacks": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional detected tech stacks (e.g. rust, kotlin, android, compose, react_native, expo, react_web, next_js, typescript, swift, ios, python, flutter, dart, aws, gradle)."
                        },
                        "taskKind": {
                            "type": "string",
                            "enum": ["coding", "code_review", "general"],
                            "description": "Optional workflow task kind controlling default skill ranking (default: coding)."
                        },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 20,
                            "description": "Optional maximum number of matching skills to return (default: 6)."
                        }
                    },
                    "additionalProperties": false
                },
                "outputSchema": search_output_schema(),
                "annotations": annotations
            }
        ]
    })
}

/// Handles standard MCP `tools/call` for `skills_list`, `skills_get`, and `search_skills`.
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
        "search_skills" => call_search_skills(catalog, args),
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
    wrap_tool_result(json!({"skills":skills, "nextCursor":next_cursor}))
}

fn call_skills_get(catalog: &SkillCatalog, args: &Map<String, Value>) -> Result<Value, RpcErr> {
    validate_allowed_string_keys(args, &["uri", "id", "version", "expectedDigest"])?;
    let uri = args.get("uri").and_then(Value::as_str);
    let id = args.get("id").and_then(Value::as_str);
    let version = args.get("version").and_then(Value::as_str);
    let expected_digest = args.get("expectedDigest").and_then(Value::as_str);

    let entry = match (uri, id, version) {
        (Some(u), None, None) => catalog.get_by_uri(u).ok_or_else(|| {
            let message = crate::catalog::withdrawn_error_for_uri(u)
                .unwrap_or_else(|| format!("Unknown or unapproved skill URI: {u}"));
            (-32602, message)
        })?,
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

fn call_search_skills(catalog: &SkillCatalog, args: &Map<String, Value>) -> Result<Value, RpcErr> {
    for key in args.keys() {
        if !matches!(key.as_str(), "query" | "stacks" | "taskKind" | "limit") {
            return Err((-32602, format!("Unknown argument '{key}'")));
        }
    }

    let query = match args.get("query") {
        None => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Some(_) => return Err((-32602, "Argument 'query' must be a string".to_string())),
    };

    let mut stacks: Vec<WorkspaceStack> = Vec::new();
    let mut fallback_query_terms: Vec<String> = Vec::new();
    if let Some(raw_stacks) = args.get("stacks") {
        let Some(items) = raw_stacks.as_array() else {
            return Err((
                -32602,
                "Argument 'stacks' must be an array of strings".to_string(),
            ));
        };
        for item in items {
            let Some(text) = item.as_str() else {
                return Err((
                    -32602,
                    "Every entry in 'stacks' must be a string".to_string(),
                ));
            };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(parsed) = WorkspaceStack::parse_loose(trimmed) {
                stacks.push(parsed);
            } else {
                fallback_query_terms.push(trimmed.to_string());
            }
        }
    }

    let task_kind = match args.get("taskKind") {
        None => AutoSkillTaskKind::Coding,
        Some(Value::String(raw)) => AutoSkillTaskKind::parse(raw).ok_or_else(|| {
            (
                -32602,
                format!("Invalid 'taskKind' '{raw}': expected coding, code_review, or general"),
            )
        })?,
        Some(_) => return Err((-32602, "Argument 'taskKind' must be a string".to_string())),
    };

    let limit = match args.get("limit") {
        None => DEFAULT_MAX_AUTO_SKILLS,
        Some(val) => {
            let Some(n) = val.as_u64() else {
                return Err((
                    -32602,
                    format!(
                        "Argument 'limit' must be an integer between 1 and {MAX_AUTO_SKILLS_LIMIT}"
                    ),
                ));
            };
            let n_usize = usize::try_from(n).unwrap_or(usize::MAX);
            if n_usize == 0 || n_usize > MAX_AUTO_SKILLS_LIMIT {
                return Err((
                    -32602,
                    format!("Argument 'limit' must be between 1 and {MAX_AUTO_SKILLS_LIMIT}"),
                ));
            }
            n_usize
        }
    };

    let combined_query = match (query.as_deref(), fallback_query_terms.is_empty()) {
        (Some(q), true) => Some(q.to_string()),
        (Some(q), false) => Some(format!("{q} {}", fallback_query_terms.join(" "))),
        (None, false) => Some(fallback_query_terms.join(" ")),
        (None, true) => None,
    };

    let entries = catalog.entries();
    let mut entry_by_key: BTreeMap<(&str, &str), &PublishedSkillEntry> = BTreeMap::new();
    let candidates: Vec<SkillCandidate<'_>> = entries
        .iter()
        .map(|entry| {
            entry_by_key.insert((entry.id.as_str(), entry.version.as_str()), *entry);
            SkillCandidate {
                id: entry.id.as_str(),
                version: entry.version.as_str(),
                name: entry.name.as_str(),
                description: entry.description.as_str(),
                sha256: entry.tree_digest.as_str(),
                instructions_md: entry.raw_text.as_str(),
                body_bytes: usize::try_from(entry.byte_len).unwrap_or(entry.raw_text.len()),
            }
        })
        .collect();

    let resolution = resolve_auto_skills_from_candidates(
        &candidates,
        &stacks,
        task_kind,
        combined_query.as_deref(),
        limit,
        0,
    );

    let skills: Vec<Value> = resolution
        .skills
        .iter()
        .filter_map(|resolved| {
            let entry = entry_by_key.get(&(resolved.id.as_str(), resolved.version.as_str()))?;
            Some(json!({
                "uri": entry.uri,
                "id": entry.id,
                "name": entry.name,
                "version": entry.version,
                "description": entry.description,
                "digest": entry.digest,
                "treeDigest": entry.tree_digest,
                "pinnedRef": resolved.pinned_ref(),
                "bytes": entry.byte_len,
                "score": resolved.score,
                "reasons": resolved.reasons,
                "matchedStacks": resolved.matched_stacks,
            }))
        })
        .collect();

    wrap_tool_result(json!({
        "taskKind": resolution.task_kind,
        "stacks": resolution.detected_stacks,
        "query": query,
        "skills": skills
    }))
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
