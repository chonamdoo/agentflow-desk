use serde_json::{Map, Value, json};

use crate::catalog::{PublishedSkillEntry, RpcErr, SkillCatalog, parse_optional_cursor};
use crate::mcp_standard::resources_list_with;

pub const BETA_PROTOCOL_VERSION: &str = "2026-07-28";
pub const SKILLS_EXTENSION_KEY: &str = "io.modelcontextprotocol/skills";
pub const PROTOCOL_VERSION_META_KEY: &str = "io.modelcontextprotocol/protocolVersion";
pub const SERVER_INFO_META_KEY: &str = "io.modelcontextprotocol/serverInfo";
pub const CACHE_TTL_MS: u64 = 300_000;
pub const CACHE_SCOPE: &str = "public";

/// Injects the SEP-2640 skills capability extension into an initialize capabilities map.
pub fn inject_capabilities(capabilities: &mut Map<String, Value>) {
    capabilities.insert(
        "extensions".to_string(),
        json!({ SKILLS_EXTENSION_KEY: {} }),
    );
}

/// Builds the `server/discover` result for protocol `2026-07-28`.
pub fn discover_payload(
    server_name: &str,
    server_version: &str,
    include_standard_tools_and_prompts: bool,
) -> Value {
    let mut capabilities = Map::new();
    capabilities.insert("resources".to_string(), json!({}));
    if include_standard_tools_and_prompts {
        capabilities.insert("tools".to_string(), json!({}));
        capabilities.insert("prompts".to_string(), json!({}));
    }
    inject_capabilities(&mut capabilities);
    json!({
        "resultType": "complete",
        "supportedVersions": [BETA_PROTOCOL_VERSION],
        "capabilities": capabilities,
        "_meta": {
            SERVER_INFO_META_KEY: {
                "name": server_name,
                "version": server_version
            }
        },
        "ttlMs": CACHE_TTL_MS,
        "cacheScope": CACHE_SCOPE
    })
}

/// Returns the protocol version a request declares in `params._meta`, if any.
pub fn requested_protocol_version(params: &Value) -> Option<&str> {
    params
        .get("_meta")
        .and_then(|meta| meta.get(PROTOCOL_VERSION_META_KEY))
        .and_then(Value::as_str)
}

/// Returns true when the request params declare protocol `2026-07-28` in `_meta`.
pub fn declares_native_protocol(params: &Value) -> bool {
    requested_protocol_version(params) == Some(BETA_PROTOCOL_VERSION)
}

/// Adds `resultType`, `ttlMs`, and `cacheScope` to a result object.
pub fn mark_cacheable(mut result: Value) -> Value {
    if let Some(obj) = result.as_object_mut() {
        obj.insert("resultType".to_string(), json!("complete"));
        obj.insert("ttlMs".to_string(), json!(CACHE_TTL_MS));
        obj.insert("cacheScope".to_string(), json!(CACHE_SCOPE));
    }
    result
}

/// Upgrades a standard-method result to the `2026-07-28` result shape.
pub fn finalize_native_result(method: &str, mut result: Value) -> Value {
    match method {
        "resources/read" => mark_cacheable(result),
        "ping" => {
            if let Some(obj) = result.as_object_mut() {
                obj.insert("resultType".to_string(), json!("complete"));
            }
            result
        }
        _ => result,
    }
}

/// Serves `resources/list` with native URIs when the request declares protocol `2026-07-28`.
pub fn try_resources_list(catalog: &SkillCatalog, params: &Value) -> Option<Result<Value, RpcErr>> {
    if !declares_native_protocol(params) {
        return None;
    }
    Some(resources_list_with(catalog, params, |file| file.native_uri.as_str()).map(mark_cacheable))
}

/// Serves `resources/read` for native SEP-2640 URIs, returning `None` for any other URI.
pub fn try_resources_read(catalog: &SkillCatalog, params: &Value) -> Option<Result<Value, RpcErr>> {
    let uri = params.get("uri").and_then(Value::as_str)?;
    let file = catalog.get_file_by_native_uri(uri)?;
    Some(Ok(mark_cacheable(json!({
        "contents": [
            {
                "uri": file.native_uri,
                "mimeType": file.mime_type,
                "text": file.raw_text
            }
        ]
    }))))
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

fn native_skill_json(entry: &PublishedSkillEntry) -> Value {
    let resources: Vec<Value> = entry
        .files
        .iter()
        .map(|file| {
            json!({
                "uri": file.native_uri,
                "digest": file.digest,
                "size": file.byte_len
            })
        })
        .collect();
    json!({
        "uri": entry.native_uri,
        "frontmatter": entry.manifest,
        "resources": resources
    })
}

fn handle_skills_list(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let cursor = parse_optional_cursor(params)?;
    let (entries, next_cursor) = catalog.paginate(cursor)?;
    let skills: Vec<Value> = entries.into_iter().map(native_skill_json).collect();
    let mut obj = Map::new();
    obj.insert("skills".to_string(), Value::Array(skills));
    if let Some(nc) = next_cursor {
        obj.insert("nextCursor".to_string(), Value::String(nc));
    }
    Ok(mark_cacheable(Value::Object(obj)))
}

fn handle_skills_get(catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
    let uri = params.get("uri").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "Missing required string parameter 'uri'".to_string(),
        )
    })?;
    let Some(entry) = catalog.get_by_native_uri(uri) else {
        let message = crate::catalog::withdrawn_error_for_uri(uri)
            .unwrap_or_else(|| format!("Unknown skill URI: {uri}"));
        return Err((-32602, message));
    };
    Ok(mark_cacheable(json!({ "skill": native_skill_json(entry) })))
}
