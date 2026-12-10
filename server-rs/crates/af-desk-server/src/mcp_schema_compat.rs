use af_redact::redact_sensitive_text_untruncated;
use serde_json::Value;

/// Environment variable disabling Class B schema compatibility guards when set to `"1"`.
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

pub const LEGACY_CLASS_B_OFF_ENV: &str = "AF_B_OFF";

/// Explicit Unship Trigger under ADR-0002 §2.3 and ADR-0023 for removing this Class B compat module.
pub const UNSHIP_TRIGGER: &str =
    "remove when provider CLIs natively sanitize/attribute external MCP schema errors";

/// Server metadata used to attribute provider `INVALID_ARGUMENT` errors to attached external MCPs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMcpAttributionHint {
    pub server_name: String,
    pub install_id: String,
    pub display_name: String,
    pub discovered_tool_names: Vec<String>,
}

/// Pre-flight input describing one Class A allowlisted external MCP install before turn launch.
#[derive(Debug, Clone, Copy)]
pub struct ExternalMcpPreflightInput<'a> {
    pub server_name: &'a str,
    pub command_or_url: &'a str,
    pub env_or_header_keys: &'a [String],
    pub discovered_tools: &'a [Value],
}

/// Parses an explicit `AFDESK_B_OFF` value (`"1"` disables Class B compat behavior).
pub fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| v.trim() == "1")
}

/// Returns `true` when `AFDESK_B_OFF=1` disables Class B MCP schema compatibility workarounds.
pub fn is_class_b_off() -> bool {
    is_class_b_off_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

pub fn is_class_b_disabled_values(afdesk_b_off: Option<&str>, af_b_off: Option<&str>) -> bool {
    is_class_b_off_value(afdesk_b_off) || is_class_b_off_value(af_b_off)
}

pub fn is_class_b_disabled() -> bool {
    let afdesk = std::env::var(CLASS_B_OFF_ENV).ok();
    let legacy = std::env::var(LEGACY_CLASS_B_OFF_ENV).ok();
    is_class_b_disabled_values(afdesk.as_deref(), legacy.as_deref())
}

/// Validates raw MCP `tools/list` schemas against empty `enum: []` and empty-string schema defects.
pub fn validate_tool_list_schemas(tools: &[Value]) -> Result<(), String> {
    validate_tool_list_schemas_with_class_b_off(tools, is_class_b_off())
}

/// Validates raw MCP `tools/list` schemas with an explicit Class B off toggle for deterministic tests.
pub fn validate_tool_list_schemas_with_class_b_off(
    tools: &[Value],
    class_b_off: bool,
) -> Result<(), String> {
    if class_b_off {
        return Ok(());
    }
    for (idx, item) in tools.iter().enumerate() {
        let Some(tool_name) = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            return Err(format!("MCP tool at index {idx} has an empty tool name"));
        };
        if let Some(schema) = item.get("inputSchema") {
            let root = format!("tools[{tool_name}].inputSchema");
            validate_schema_node(schema, &root)?;
        }
    }
    Ok(())
}

const SCHEMA_ERROR_KEYWORDS: [&str; 5] = [
    "function_declarations",
    "generatecontentrequest",
    "inputschema",
    "enum",
    "parameters",
];

fn has_schema_error_keyword(lower: &str) -> bool {
    SCHEMA_ERROR_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

fn check_non_empty_str_array(arr: &[Value], field: &str, path: &str) -> Result<(), String> {
    for (idx, item) in arr.iter().enumerate() {
        if item.as_str().is_some_and(|s| s.trim().is_empty()) {
            return Err(format!(
                "Invalid MCP tool schema at {path}.{field}[{idx}]: empty string in {field}"
            ));
        }
    }
    Ok(())
}

fn validate_schema_node(node: &Value, path: &str) -> Result<(), String> {
    match node {
        Value::Object(map) => {
            if let Some(Value::Array(arr)) = map.get("enum") {
                if arr.is_empty() {
                    return Err(format!(
                        "Invalid MCP tool schema at {path}.enum: empty enum array (enum: [])"
                    ));
                }
                check_non_empty_str_array(arr, "enum", path)?;
            }
            if let Some(Value::Object(props)) = map.get("properties")
                && props.keys().any(|k| k.trim().is_empty())
            {
                return Err(format!(
                    "Invalid MCP tool schema at {path}.properties: empty property key"
                ));
            }
            if let Some(Value::Array(required)) = map.get("required") {
                check_non_empty_str_array(required, "required", path)?;
            }
            if let Some(Value::String(kind)) = map.get("type")
                && kind.trim().is_empty()
            {
                return Err(format!(
                    "Invalid MCP tool schema at {path}.type: empty schema type string"
                ));
            }
            for (key, value) in map {
                validate_schema_node(value, &format!("{path}.{key}"))?;
            }
            Ok(())
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                validate_schema_node(item, &format!("{path}[{idx}]"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Sanitizes tool definition JSON schemas by removing `enum: []` and empty-string schema entries.
pub fn sanitize_tool_definitions(tools: &mut [Value]) {
    sanitize_tool_definitions_with_class_b_off(tools, is_class_b_off());
}

/// Sanitizes tool definition JSON schemas with an explicit Class B off toggle.
pub fn sanitize_tool_definitions_with_class_b_off(tools: &mut [Value], class_b_off: bool) {
    if class_b_off {
        return;
    }
    for tool in tools {
        if let Some(schema) = tool.get_mut("inputSchema") {
            sanitize_schema_node(schema);
        }
    }
}

fn retain_non_empty_strings(arr: &mut Vec<Value>) {
    arr.retain(|item| item.as_str().is_none_or(|s| !s.trim().is_empty()));
}

fn sanitize_schema_node(node: &mut Value) {
    match node {
        Value::Object(map) => {
            let mut drop_enum = false;
            if let Some(Value::Array(arr)) = map.get_mut("enum") {
                retain_non_empty_strings(arr);
                drop_enum = arr.is_empty();
            }
            if drop_enum {
                map.remove("enum");
            }
            if let Some(Value::Object(props)) = map.get_mut("properties") {
                props.retain(|k, _| !k.trim().is_empty());
            }
            if let Some(Value::Array(req)) = map.get_mut("required") {
                retain_non_empty_strings(req);
            }
            if map
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|s| s.trim().is_empty())
            {
                map.remove("type");
            }
            for value in map.values_mut() {
                sanitize_schema_node(value);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                sanitize_schema_node(item);
            }
        }
        _ => {}
    }
}

/// Performs Class B runtime pre-flight validation on a candidate external MCP install before turn launch.
pub fn preflight_external_mcp_server(input: &ExternalMcpPreflightInput<'_>) -> Result<(), String> {
    preflight_external_mcp_server_with_class_b_off(input, is_class_b_off())
}

/// Performs Class B runtime pre-flight validation with an explicit Class B off toggle.
pub fn preflight_external_mcp_server_with_class_b_off(
    input: &ExternalMcpPreflightInput<'_>,
    class_b_off: bool,
) -> Result<(), String> {
    if class_b_off {
        return Ok(());
    }
    if input.server_name.trim().is_empty() || input.command_or_url.trim().is_empty() {
        return Err(format!(
            "External MCP install '{}' has an empty server name, command, or URL",
            input.server_name
        ));
    }
    if input.env_or_header_keys.iter().any(|k| k.trim().is_empty()) {
        return Err(format!(
            "External MCP install '{}' contains an empty env or header key",
            input.server_name
        ));
    }
    validate_tool_list_schemas_with_class_b_off(input.discovered_tools, false)
}

/// Attributes provider `INVALID_ARGUMENT` errors to the offending attached external MCP server when identifiable.
pub fn attribute_agy_invalid_argument_error(
    raw_error: &str,
    servers: &[ExternalMcpAttributionHint],
) -> String {
    attribute_agy_invalid_argument_error_with_class_b_off(raw_error, servers, is_class_b_off())
}

/// Attributes `INVALID_ARGUMENT` errors with an explicit Class B off toggle for deterministic tests.
pub fn attribute_agy_invalid_argument_error_with_class_b_off(
    raw_error: &str,
    servers: &[ExternalMcpAttributionHint],
    class_b_off: bool,
) -> String {
    if class_b_off || servers.is_empty() {
        return raw_error.to_string();
    }
    let lower = raw_error.to_ascii_lowercase();
    let has_schema_kw = has_schema_error_keyword(&lower);
    let is_invalid_arg =
        lower.contains("invalid_argument") || (lower.contains("code 400") && has_schema_kw);
    if !is_invalid_arg {
        return raw_error.to_string();
    }

    let mut matched_servers = Vec::new();
    for server in servers {
        let mut matched_tokens = Vec::new();
        let mcp_prefix = format!("mcp__{}__", server.server_name);
        if contains_token_ci(&lower, &mcp_prefix) || contains_token_ci(&lower, &server.server_name)
        {
            matched_tokens.push(format!("server={}", server.server_name));
        }
        if server.install_id != server.server_name && contains_token_ci(&lower, &server.install_id)
        {
            matched_tokens.push(format!("installId={}", server.install_id));
        }
        if !server.display_name.trim().is_empty()
            && server.display_name != server.server_name
            && contains_token_ci(&lower, &server.display_name)
        {
            matched_tokens.push(format!("name={}", server.display_name));
        }
        for tool in &server.discovered_tool_names {
            let trimmed = tool.trim();
            if !trimmed.is_empty() && contains_token_ci(&lower, trimmed) {
                matched_tokens.push(format!("tool={trimmed}"));
            }
        }
        if !matched_tokens.is_empty() {
            matched_servers.push(format!(
                "{} [{}]",
                server_display_label(server),
                matched_tokens.join(", ")
            ));
        }
    }

    let note = if !matched_servers.is_empty() {
        format!(
            " [offending external MCP server: {}]",
            matched_servers.join("; ")
        )
    } else if has_schema_kw {
        let labels: Vec<String> = servers.iter().map(server_display_label).collect();
        format!(" [attached external MCP servers: {}]", labels.join(", "))
    } else {
        return raw_error.to_string();
    };

    redact_sensitive_text_untruncated(&format!("{raw_error}{note}"))
}

fn server_display_label(server: &ExternalMcpAttributionHint) -> String {
    if server.display_name.trim().is_empty() || server.display_name == server.install_id {
        server.install_id.clone()
    } else {
        format!("{} (installId={})", server.display_name, server.install_id)
    }
}

fn contains_token_ci(haystack_lower: &str, needle: &str) -> bool {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return false;
    }
    let needle_lower = trimmed.to_ascii_lowercase();
    let bytes = haystack_lower.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = haystack_lower[offset..].find(&needle_lower) {
        let start = offset + rel;
        let end = start + needle_lower.len();
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_b_disabled_values_accept_primary_and_legacy_env() {
        assert!(is_class_b_disabled_values(Some("1"), None));
        assert!(is_class_b_disabled_values(Some(" 1 "), None));
        assert!(is_class_b_disabled_values(None, Some("1")));
        assert!(is_class_b_disabled_values(None, Some(" 1 ")));
        assert!(!is_class_b_disabled_values(Some("0"), Some("0")));
        assert!(!is_class_b_disabled_values(Some("true"), None));
        assert!(!is_class_b_disabled_values(None, None));
    }
}
