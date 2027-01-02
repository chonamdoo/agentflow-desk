use std::collections::{BTreeSet, HashMap, VecDeque};
use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use af_redact::redact_sensitive_text_untruncated;
use bytes::Bytes;
use futures_util::Stream;
use http::header::{ACCEPT, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, HOST};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper_util::rt::TokioIo;
use serde_json::{Map, Value};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::task::AbortHandle;
use url::Url;
use uuid::Uuid;

/// Environment variable disabling Class B schema compatibility guards when set to `"1"`.
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

pub const LEGACY_CLASS_B_OFF_ENV: &str = "AF_B_OFF";

/// Explicit Unship Trigger under ADR-0002 §2.3 and ADR-0023 for removing this Class B compat module.
pub const UNSHIP_TRIGGER: &str = "remove when provider CLIs accept non-RE2 pattern/patternProperties and array schemas without items without rejecting the server or turn (ADR-0002 §2.3, ADR-0013)";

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

pub const STDIO_PROXY_FLAG: &str = "--internal-mcp-compat-stdio-proxy";
const MAX_COMPAT_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_PENDING_TOOLS_LIST_IDS: usize = 256;
const COMPAT_BODY_READ_TIMEOUT: Duration = Duration::from_secs(30);
const COMPAT_UPSTREAM_TIMEOUT: Duration = Duration::from_secs(60);

static STDIO_PROXY_HOST: OnceLock<PathBuf> = OnceLock::new();
static HTTPS_FORWARDER: OnceLock<Arc<dyn McpHttpForwarder>> = OnceLock::new();

pub type McpCompatBodyStream = Pin<Box<dyn Stream<Item = Result<Bytes, String>> + Send + 'static>>;

pub struct McpHttpForwardRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
    pub buffer_response: bool,
}

pub enum McpHttpForwardBody {
    Buffered(Bytes),
    Stream(McpCompatBodyStream),
}

pub struct McpHttpForwardResponse {
    pub status: StatusCode,
    pub headers: Vec<(String, String)>,
    pub body: McpHttpForwardBody,
}

pub trait McpHttpForwarder: Send + Sync + 'static {
    fn forward(
        &self,
        request: McpHttpForwardRequest,
    ) -> Pin<Box<dyn Future<Output = Result<McpHttpForwardResponse, String>> + Send + 'static>>;
}

pub fn install_https_forwarder(forwarder: Arc<dyn McpHttpForwarder>) {
    let _ = HTTPS_FORWARDER.set(forwarder);
}

pub async fn stdio_proxy_entry() -> Option<std::process::ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new(STDIO_PROXY_FLAG)) {
        if args.next().as_deref() != Some(std::ffi::OsStr::new("--")) {
            return Some(std::process::ExitCode::from(2));
        }
        let Some(cmd) = args.next().and_then(|v| v.into_string().ok()) else {
            return Some(std::process::ExitCode::from(2));
        };
        let mut child_args = Vec::new();
        for arg in args {
            let Ok(text) = arg.into_string() else {
                return Some(std::process::ExitCode::from(2));
            };
            child_args.push(text);
        }
        return Some(match run_stdio_compat_proxy(&cmd, &child_args).await {
            Ok(code) => std::process::ExitCode::from((code.clamp(0, 255)) as u8),
            Err(_) => std::process::ExitCode::FAILURE,
        });
    }
    if !is_class_b_disabled()
        && let Ok(exe) = std::env::current_exe()
    {
        let _ = STDIO_PROXY_HOST.set(exe);
    }
    None
}

pub fn wrap_acp_stdio_entry_for_agy(entry: &Value) -> Value {
    if is_class_b_disabled() {
        return entry.clone();
    }
    let Some(host) = STDIO_PROXY_HOST.get() else {
        return entry.clone();
    };
    let Some(host_str) = host.to_str() else {
        return entry.clone();
    };
    let Some(obj) = entry.as_object() else {
        return entry.clone();
    };
    if obj
        .get("type")
        .is_some_and(|t| matches!(t.as_str(), Some("http" | "sse")))
    {
        return entry.clone();
    }
    let Some(orig_cmd) = obj.get("command").and_then(Value::as_str) else {
        return entry.clone();
    };
    if orig_cmd == host_str
        && obj
            .get("args")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            == Some(STDIO_PROXY_FLAG)
    {
        return entry.clone();
    }
    let mut wrapped_args = vec![
        Value::String(STDIO_PROXY_FLAG.to_string()),
        Value::String("--".to_string()),
        Value::String(orig_cmd.to_string()),
    ];
    if let Some(existing) = obj.get("args").and_then(Value::as_array) {
        wrapped_args.extend(existing.iter().cloned());
    }
    let mut out = obj.clone();
    out.insert("command".to_string(), Value::String(host_str.to_string()));
    out.insert("args".to_string(), Value::Array(wrapped_args));
    Value::Object(out)
}

pub fn sanitize_agy_tool_definitions(tools: &mut [Value]) -> bool {
    sanitize_agy_tool_definitions_with_class_b_off(tools, is_class_b_disabled())
}

pub fn sanitize_agy_tool_definitions_with_class_b_off(
    tools: &mut [Value],
    class_b_off: bool,
) -> bool {
    if class_b_off {
        return false;
    }
    let mut changed = false;
    for tool in tools {
        if let Some(schema) = tool.get_mut("inputSchema") {
            changed |= sanitize_agy_schema_node(schema);
        }
    }
    changed
}

fn schema_declares_array(map: &Map<String, Value>) -> bool {
    match map.get("type") {
        Some(Value::String(kind)) => kind.trim() == "array",
        Some(Value::Array(kinds)) => kinds
            .iter()
            .any(|item| item.as_str().is_some_and(|s| s.trim() == "array")),
        _ => false,
    }
}

fn sanitize_agy_schema_node(node: &mut Value) -> bool {
    let Value::Object(map) = node else {
        return false;
    };
    let mut changed = false;
    let mut drop_enum = false;
    if let Some(Value::Array(arr)) = map.get_mut("enum") {
        let before = arr.len();
        retain_non_empty_strings(arr);
        changed |= arr.len() != before;
        drop_enum = arr.is_empty();
    }
    if drop_enum {
        map.remove("enum");
        changed = true;
    }
    if let Some(Value::Object(props)) = map.get_mut("properties") {
        let before = props.len();
        props.retain(|k, _| !k.trim().is_empty());
        changed |= props.len() != before;
    }
    if let Some(Value::Array(req)) = map.get_mut("required") {
        let before = req.len();
        retain_non_empty_strings(req);
        changed |= req.len() != before;
    }
    if map
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim().is_empty())
    {
        map.remove("type");
        changed = true;
    }
    if map
        .get("pattern")
        .and_then(Value::as_str)
        .is_some_and(|pat| !is_re2_safe_pattern(pat))
    {
        map.remove("pattern");
        changed = true;
    }
    let mut drop_pattern_props = false;
    if let Some(Value::Object(pattern_props)) = map.get_mut("patternProperties") {
        let before = pattern_props.len();
        pattern_props.retain(|key, _| is_re2_safe_pattern(key));
        changed |= pattern_props.len() != before;
        drop_pattern_props = pattern_props.is_empty();
    }
    if drop_pattern_props {
        map.remove("patternProperties");
        changed = true;
    }
    if schema_declares_array(map) {
        let needs_items = match map.get("items") {
            None => true,
            Some(Value::Object(_)) => false,
            Some(_) => true,
        };
        if needs_items {
            map.insert("items".to_string(), Value::Object(Map::new()));
            changed = true;
        }
    }
    for container in [
        "properties",
        "patternProperties",
        "$defs",
        "definitions",
        "dependentSchemas",
    ] {
        if let Some(Value::Object(entries)) = map.get_mut(container) {
            for sub_schema in entries.values_mut() {
                changed |= sanitize_agy_schema_node(sub_schema);
            }
        }
    }
    for single in [
        "items",
        "additionalProperties",
        "not",
        "if",
        "then",
        "else",
        "contains",
        "propertyNames",
        "unevaluatedProperties",
        "unevaluatedItems",
    ] {
        if let Some(sub_schema) = map.get_mut(single) {
            changed |= sanitize_agy_schema_node(sub_schema);
        }
    }
    for list_kw in ["anyOf", "oneOf", "allOf", "prefixItems"] {
        if let Some(Value::Array(items)) = map.get_mut(list_kw) {
            for sub_schema in items.iter_mut() {
                changed |= sanitize_agy_schema_node(sub_schema);
            }
        }
    }
    changed
}

pub fn is_re2_safe_pattern(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut i = 0usize;
    let mut in_class = false;
    let mut class_start = false;
    let mut paren_depth = 0usize;
    let mut in_quote = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_quote {
            if b == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'E' {
                in_quote = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if b == b'\\' {
            if i + 1 >= bytes.len() {
                return false;
            }
            let next = bytes[i + 1];
            if next == b'Q' && !in_class {
                in_quote = true;
                i += 2;
                continue;
            }
            if matches!(next, b'1'..=b'9' | b'k' | b'Z' | b'G' | b'N' | b'c' | b'u') {
                return false;
            }
            i += 2;
            continue;
        }
        if in_class {
            if class_start && b == b'^' {
                class_start = false;
                i += 1;
                continue;
            }
            if b == b']' && !class_start {
                in_class = false;
                i += 1;
                continue;
            }
            class_start = false;
            i += 1;
            continue;
        }
        match b {
            b'[' => {
                in_class = true;
                class_start = true;
                i += 1;
            }
            b'(' => {
                paren_depth += 1;
                if i + 1 < bytes.len() && bytes[i + 1] == b'?' {
                    if i + 2 >= bytes.len() {
                        return false;
                    }
                    let flag = bytes[i + 2];
                    if flag == b':' {
                        i += 3;
                        continue;
                    }
                    if flag == b'P' {
                        if i + 3 < bytes.len() && bytes[i + 3] == b'<' {
                            let mut j = i + 4;
                            let name_start = j;
                            while j < bytes.len() && bytes[j] != b'>' {
                                let ch = bytes[j];
                                if !(ch.is_ascii_alphanumeric() || ch == b'_') {
                                    return false;
                                }
                                j += 1;
                            }
                            if j == name_start || j >= bytes.len() {
                                return false;
                            }
                            i = j + 1;
                            continue;
                        }
                        return false;
                    }
                    if matches!(
                        flag,
                        b'=' | b'!' | b'<' | b'>' | b'(' | b'|' | b'R' | b'0' | b'&'
                    ) {
                        return false;
                    }
                    let mut j = i + 2;
                    while j < bytes.len() && matches!(bytes[j], b'i' | b'm' | b's' | b'U' | b'-') {
                        j += 1;
                    }
                    if j == i + 2 || j >= bytes.len() || !matches!(bytes[j], b':' | b')') {
                        return false;
                    }
                    if bytes[j] == b')' {
                        paren_depth -= 1;
                    }
                    i = j + 1;
                    continue;
                }
                i += 1;
            }
            b')' => {
                if paren_depth == 0 {
                    return false;
                }
                paren_depth -= 1;
                i += 1;
            }
            b'+' | b'*' | b'?' | b'}' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'+' {
                    return false;
                }
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    !in_quote && !in_class && paren_depth == 0
}

fn jsonrpc_id_key(id: &Value) -> Option<String> {
    match id {
        Value::String(s) => Some(format!("s:{s}")),
        Value::Number(n) => Some(format!("n:{n}")),
        _ => None,
    }
}

pub fn collect_tools_list_request_ids(raw: &[u8]) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Ok(parsed) = serde_json::from_slice::<Value>(raw) else {
        return ids;
    };
    let mut collect_one = |item: &Value| {
        if item.get("method").and_then(Value::as_str) == Some("tools/list")
            && let Some(key) = item.get("id").and_then(jsonrpc_id_key)
        {
            ids.insert(key);
        }
    };
    match &parsed {
        Value::Object(_) => collect_one(&parsed),
        Value::Array(items) => {
            for item in items {
                collect_one(item);
            }
        }
        _ => {}
    }
    ids
}

fn sanitize_single_tools_list_response(
    obj: &mut Map<String, Value>,
    pending_ids: &BTreeSet<String>,
    class_b_off: bool,
    matched_ids: &mut Vec<String>,
) -> bool {
    let Some(id_key) = obj.get("id").and_then(jsonrpc_id_key) else {
        return false;
    };
    if !pending_ids.contains(&id_key) {
        return false;
    }
    if obj.get("result").is_none() && obj.get("error").is_none() {
        return false;
    }
    matched_ids.push(id_key);
    let Some(tools) = obj
        .get_mut("result")
        .and_then(Value::as_object_mut)
        .and_then(|res| res.get_mut("tools"))
        .and_then(Value::as_array_mut)
    else {
        return false;
    };
    sanitize_agy_tool_definitions_with_class_b_off(tools, class_b_off)
}

pub fn sanitize_agy_tools_list_response_bytes(
    raw: &[u8],
    pending_ids: &BTreeSet<String>,
    class_b_off: bool,
) -> Option<(Vec<u8>, Vec<String>)> {
    if pending_ids.is_empty() {
        return None;
    }
    let mut parsed = serde_json::from_slice::<Value>(raw).ok()?;
    let mut matched = Vec::new();
    let changed = match &mut parsed {
        Value::Object(obj) => {
            sanitize_single_tools_list_response(obj, pending_ids, class_b_off, &mut matched)
        }
        Value::Array(items) => {
            let mut any = false;
            for item in items {
                if let Value::Object(obj) = item {
                    any |= sanitize_single_tools_list_response(
                        obj,
                        pending_ids,
                        class_b_off,
                        &mut matched,
                    );
                }
            }
            any
        }
        _ => false,
    };
    if changed {
        serde_json::to_vec(&parsed)
            .ok()
            .map(|bytes| (bytes, matched))
    } else if !matched.is_empty() {
        Some((raw.to_vec(), matched))
    } else {
        None
    }
}

pub fn sanitize_agy_tools_list_sse_bytes(
    raw: &[u8],
    pending_ids: &BTreeSet<String>,
    class_b_off: bool,
) -> Option<Vec<u8>> {
    if class_b_off || pending_ids.is_empty() {
        return None;
    }
    let text = std::str::from_utf8(raw).ok()?;
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for chunk in text.split_inclusive('\n') {
        let (line, eol) = if let Some(stripped) = chunk.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = chunk.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (chunk, "")
        };
        if let Some(payload) = line
            .strip_prefix("data:")
            .map(|rest| rest.strip_prefix(' ').unwrap_or(rest))
            && let Some((sanitized, _)) =
                sanitize_agy_tools_list_response_bytes(payload.as_bytes(), pending_ids, class_b_off)
            && sanitized != payload.as_bytes()
            && let Ok(sanitized_str) = std::str::from_utf8(&sanitized)
        {
            let prefix = if line.starts_with("data: ") {
                "data: "
            } else {
                "data:"
            };
            out.push_str(prefix);
            out.push_str(sanitized_str);
            out.push_str(eol);
            changed = true;
            continue;
        }
        out.push_str(chunk);
    }
    if changed {
        Some(out.into_bytes())
    } else {
        None
    }
}

#[derive(Default)]
struct PendingIds {
    set: BTreeSet<String>,
    order: VecDeque<String>,
}

impl PendingIds {
    fn insert_all(&mut self, ids: BTreeSet<String>) {
        for id in ids {
            if self.set.insert(id.clone()) {
                self.order.push_back(id);
                while self.order.len() > MAX_PENDING_TOOLS_LIST_IDS {
                    if let Some(evicted) = self.order.pop_front() {
                        self.set.remove(&evicted);
                    }
                }
            }
        }
    }

    fn remove_all(&mut self, ids: &[String]) {
        for id in ids {
            self.set.remove(id);
        }
    }
}

pub async fn run_stdio_compat_proxy(command: &str, args: &[String]) -> Result<i32, String> {
    let mut cmd = Command::new(command);
    cmd.args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("failed to spawn stdio MCP server '{command}': {err}"))?;
    let Some(mut child_stdin) = child.stdin.take() else {
        return Err("missing child stdin".to_string());
    };
    let Some(child_stdout) = child.stdout.take() else {
        return Err("missing child stdout".to_string());
    };
    let pending = Arc::new(Mutex::new(PendingIds::default()));
    let pending_in = Arc::clone(&pending);
    let class_b_off = is_class_b_disabled();

    let (in_tx, mut in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(32);
    std::thread::spawn(move || {
        use std::io::BufRead;
        let stdin = std::io::stdin();
        let mut reader = std::io::BufReader::new(stdin.lock());
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if in_tx.blocking_send(line.clone()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let in_task = tokio::spawn(async move {
        while let Some(line) = in_rx.recv().await {
            if !class_b_off {
                let trimmed = trim_ascii_eol(&line);
                let ids = collect_tools_list_request_ids(trimmed);
                if !ids.is_empty()
                    && let Ok(mut guard) = pending_in.lock()
                {
                    guard.insert_all(ids);
                }
            }
            if child_stdin.write_all(&line).await.is_err() {
                break;
            }
            if child_stdin.flush().await.is_err() {
                break;
            }
        }
        let _ = child_stdin.shutdown().await;
    });

    let out_task = tokio::spawn(async move {
        use std::io::Write;
        let mut reader = BufReader::new(child_stdout);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let eol_len = eol_byte_len(&line);
                    let payload = &line[..line.len() - eol_len];
                    let eol = &line[line.len() - eol_len..];
                    let replacement = if !class_b_off {
                        let snapshot = pending
                            .lock()
                            .ok()
                            .map(|g| g.set.clone())
                            .unwrap_or_default();
                        if let Some((sanitized, matched)) =
                            sanitize_agy_tools_list_response_bytes(payload, &snapshot, false)
                        {
                            if let Ok(mut guard) = pending.lock() {
                                guard.remove_all(&matched);
                            }
                            if sanitized != payload {
                                Some(sanitized)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let out_bytes = match replacement {
                        Some(mut bytes) => {
                            bytes.extend_from_slice(eol);
                            bytes
                        }
                        None => line.clone(),
                    };
                    let write_ok = tokio::task::spawn_blocking(move || {
                        let stdout = std::io::stdout();
                        let mut handle = stdout.lock();
                        handle
                            .write_all(&out_bytes)
                            .and_then(|()| handle.flush())
                            .is_ok()
                    })
                    .await
                    .unwrap_or(false);
                    if !write_ok {
                        break;
                    }
                }
            }
        }
    });

    let status = child
        .wait()
        .await
        .map_err(|err| format!("failed waiting for stdio MCP server: {err}"))?;
    let _ = out_task.await;
    in_task.abort();
    Ok(status.code().unwrap_or(1))
}

fn eol_byte_len(line: &[u8]) -> usize {
    if line.ends_with(b"\r\n") {
        2
    } else if line.ends_with(b"\n") {
        1
    } else {
        0
    }
}

fn trim_ascii_eol(line: &[u8]) -> &[u8] {
    &line[..line.len() - eol_byte_len(line)]
}

struct ProxyRoute {
    upstream_url: String,
    upstream_headers: Vec<(String, String)>,
    proxy_token: String,
}

struct ProxyState {
    port: u16,
    routes: Mutex<HashMap<String, Arc<ProxyRoute>>>,
}

pub struct McpHttpCompatProxy {
    state: Arc<ProxyState>,
    abort_handle: AbortHandle,
}

impl Drop for McpHttpCompatProxy {
    fn drop(&mut self) {
        self.abort_handle.abort();
    }
}

impl McpHttpCompatProxy {
    pub async fn start() -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|err| format!("failed to bind MCP compat HTTP proxy: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("failed to inspect MCP compat HTTP proxy port: {err}"))?
            .port();
        let state = Arc::new(ProxyState {
            port,
            routes: Mutex::new(HashMap::new()),
        });
        let accept_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _addr)) = listener.accept().await else {
                    break;
                };
                let conn_state = Arc::clone(&accept_state);
                tokio::spawn(async move {
                    let service = hyper::service::service_fn(move |req| {
                        handle_compat_http_request(req, Arc::clone(&conn_state))
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Ok(Self {
            state,
            abort_handle: task.abort_handle(),
        })
    }

    pub fn port(&self) -> u16 {
        self.state.port
    }

    pub fn register_route(
        &self,
        upstream_url: &str,
        upstream_headers: Vec<(String, String)>,
    ) -> (String, String) {
        let route_id = Uuid::new_v4().simple().to_string();
        let proxy_token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let route = Arc::new(ProxyRoute {
            upstream_url: upstream_url.to_string(),
            upstream_headers,
            proxy_token: proxy_token.clone(),
        });
        if let Ok(mut guard) = self.state.routes.lock() {
            guard.insert(route_id.clone(), route);
        }
        (
            format!("http://127.0.0.1:{}/s/{route_id}", self.state.port),
            proxy_token,
        )
    }

    pub fn wrap_acp_http_entry_for_agy(&self, entry: &Value) -> Value {
        if is_class_b_disabled() {
            return entry.clone();
        }
        let Some(obj) = entry.as_object() else {
            return entry.clone();
        };
        if obj.get("type").and_then(Value::as_str) != Some("http") {
            return entry.clone();
        }
        let Some(url) = obj.get("url").and_then(Value::as_str) else {
            return entry.clone();
        };
        let Ok(parsed) = Url::parse(url) else {
            return entry.clone();
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return entry.clone();
        }
        let mut upstream_headers = Vec::new();
        if let Some(headers) = obj.get("headers").and_then(Value::as_array) {
            for item in headers {
                if let (Some(name), Some(value)) = (
                    item.get("name").and_then(Value::as_str),
                    item.get("value").and_then(Value::as_str),
                ) {
                    upstream_headers.push((name.to_string(), value.to_string()));
                }
            }
        }
        let (proxy_url, proxy_token) = self.register_route(url, upstream_headers);
        let mut out = obj.clone();
        out.insert("url".to_string(), Value::String(proxy_url));
        out.insert(
            "headers".to_string(),
            Value::Array(vec![serde_json::json!({
                "name": "Authorization",
                "value": format!("Bearer {proxy_token}"),
            })]),
        );
        Value::Object(out)
    }
}

type CompatBoxBody = UnsyncBoxBody<Bytes, std::io::Error>;

fn full_body(bytes: Bytes) -> CompatBoxBody {
    UnsyncBoxBody::new(Full::new(bytes).map_err(|never| match never {}))
}

fn status_resp(status: StatusCode) -> Response<CompatBoxBody> {
    Response::builder()
        .status(status)
        .body(full_body(Bytes::new()))
        .unwrap_or_else(|_| Response::new(full_body(Bytes::new())))
}

fn is_valid_loopback_host(headers: &HeaderMap, port: u16) -> bool {
    let mut hosts = headers.get_all(HOST).iter();
    let Some(host) = hosts.next().and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if hosts.next().is_some() {
        return false;
    }
    let Some((name, host_port)) = host.rsplit_once(':') else {
        return false;
    };
    host_port.parse::<u16>() == Ok(port)
        && (name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost"))
}

fn bearer_matches(headers: &HeaderMap, expected: &str) -> bool {
    let Some(raw) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some(token) = raw.strip_prefix("Bearer ") else {
        return false;
    };
    token.as_bytes().ct_eq(expected.as_bytes()).into()
}

fn is_forwarded_request_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "accept" | "content-type" | "mcp-session-id" | "mcp-protocol-version" | "last-event-id"
    )
}

fn is_forwarded_response_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "content-type" | "mcp-session-id" | "mcp-protocol-version" | "cache-control"
    )
}

async fn handle_compat_http_request(
    request: Request<Incoming>,
    state: Arc<ProxyState>,
) -> Result<Response<CompatBoxBody>, Infallible> {
    if !is_valid_loopback_host(request.headers(), state.port) {
        return Ok(status_resp(StatusCode::FORBIDDEN));
    }
    let method = request.method().clone();
    if !matches!(method, Method::POST | Method::GET | Method::DELETE) {
        return Ok(status_resp(StatusCode::METHOD_NOT_ALLOWED));
    }
    let path = request.uri().path().to_string();
    let Some(route_id) = path.strip_prefix("/s/") else {
        return Ok(status_resp(StatusCode::NOT_FOUND));
    };
    let route = state
        .routes
        .lock()
        .ok()
        .and_then(|guard| guard.get(route_id).cloned());
    let Some(route) = route else {
        return Ok(status_resp(StatusCode::NOT_FOUND));
    };
    if !bearer_matches(request.headers(), &route.proxy_token) {
        return Ok(status_resp(StatusCode::UNAUTHORIZED));
    }
    let mut forward_headers: Vec<(String, String)> = Vec::new();
    for (name, value) in request.headers() {
        let key = name.as_str();
        if is_forwarded_request_header(key)
            && let Ok(val) = value.to_str()
        {
            forward_headers.push((key.to_string(), val.to_string()));
        }
    }
    for (key, val) in &route.upstream_headers {
        forward_headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(key));
        forward_headers.push((key.clone(), val.clone()));
    }
    let limited = Limited::new(request.into_body(), MAX_COMPAT_BODY_BYTES).collect();
    let body = match tokio::time::timeout(COMPAT_BODY_READ_TIMEOUT, limited).await {
        Err(_) => return Ok(status_resp(StatusCode::REQUEST_TIMEOUT)),
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(err)) if err.downcast_ref::<LengthLimitError>().is_some() => {
            return Ok(status_resp(StatusCode::PAYLOAD_TOO_LARGE));
        }
        Ok(Err(_)) => return Ok(status_resp(StatusCode::BAD_REQUEST)),
    };
    let class_b_off = is_class_b_disabled();
    let pending_ids = if method == Method::POST && !class_b_off {
        collect_tools_list_request_ids(&body)
    } else {
        BTreeSet::new()
    };
    let buffer_response = !pending_ids.is_empty();
    let upstream_req = McpHttpForwardRequest {
        method,
        url: route.upstream_url.clone(),
        headers: forward_headers,
        body,
        buffer_response,
    };
    let upstream_res = if upstream_req.url.starts_with("https://") {
        let Some(forwarder) = HTTPS_FORWARDER.get() else {
            return Ok(status_resp(StatusCode::BAD_GATEWAY));
        };
        forwarder.forward(upstream_req).await
    } else {
        forward_plain_http(upstream_req).await
    };
    let Ok(resp) = upstream_res else {
        return Ok(status_resp(StatusCode::BAD_GATEWAY));
    };
    let content_type = resp
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(CONTENT_TYPE.as_str()))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();
    let mut builder = Response::builder().status(resp.status);
    for (k, v) in &resp.headers {
        if is_forwarded_response_header(k)
            && let (Ok(hn), Ok(hv)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            )
        {
            builder = builder.header(hn, hv);
        }
    }
    let out_body = match resp.body {
        McpHttpForwardBody::Buffered(raw) => {
            let final_bytes = if buffer_response && !class_b_off {
                if content_type.contains("text/event-stream") {
                    sanitize_agy_tools_list_sse_bytes(&raw, &pending_ids, false)
                        .map(Bytes::from)
                        .unwrap_or(raw)
                } else if content_type.contains("json")
                    || (content_type.is_empty() && matches!(raw.first(), Some(b'{' | b'[')))
                {
                    sanitize_agy_tools_list_response_bytes(&raw, &pending_ids, false)
                        .map(|(b, _)| Bytes::from(b))
                        .unwrap_or(raw)
                } else {
                    raw
                }
            } else {
                raw
            };
            full_body(final_bytes)
        }
        McpHttpForwardBody::Stream(stream) => {
            let mapped = futures_util::StreamExt::map(stream, |item| match item {
                Ok(chunk) => Ok(Frame::data(chunk)),
                Err(msg) => Err(std::io::Error::other(msg)),
            });
            UnsyncBoxBody::new(StreamBody::new(mapped))
        }
    };
    Ok(builder
        .body(out_body)
        .unwrap_or_else(|_| status_resp(StatusCode::INTERNAL_SERVER_ERROR)))
}

async fn forward_plain_http(req: McpHttpForwardRequest) -> Result<McpHttpForwardResponse, String> {
    let url = Url::parse(&req.url).map_err(|err| err.to_string())?;
    let host = url
        .host_str()
        .ok_or_else(|| "missing upstream host".to_string())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "missing upstream port".to_string())?;
    let connect_host = host.trim_matches(['[', ']']);
    let addr = if let Ok(ip) = connect_host.parse::<std::net::IpAddr>() {
        SocketAddr::new(ip, port)
    } else {
        tokio::net::lookup_host((connect_host, port))
            .await
            .map_err(|err| err.to_string())?
            .next()
            .ok_or_else(|| "upstream DNS lookup returned no addresses".to_string())?
    };
    let stream = tokio::time::timeout(COMPAT_UPSTREAM_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| "upstream connect timed out".to_string())?
        .map_err(|err| err.to_string())?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|err| err.to_string())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let host_header = if url.port().is_some() {
        format!("{host}:{port}")
    } else {
        host.to_string()
    };
    let mut path_and_query = url.path().to_string();
    if let Some(q) = url.query() {
        path_and_query.push('?');
        path_and_query.push_str(q);
    }
    let mut builder = Request::builder()
        .method(req.method)
        .uri(path_and_query)
        .header(HOST, host_header);
    let mut has_accept = false;
    for (k, v) in req.headers {
        if k.eq_ignore_ascii_case(ACCEPT.as_str()) {
            has_accept = true;
        }
        if k.eq_ignore_ascii_case(CACHE_CONTROL.as_str()) {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            builder = builder.header(hn, hv);
        }
    }
    if !has_accept {
        builder = builder.header(ACCEPT, "application/json, text/event-stream");
    }
    let hyper_req = builder
        .body(Full::new(req.body))
        .map_err(|err| err.to_string())?;
    let resp = tokio::time::timeout(COMPAT_UPSTREAM_TIMEOUT, sender.send_request(hyper_req))
        .await
        .map_err(|_| "upstream response timed out".to_string())?
        .map_err(|err| err.to_string())?;
    let status = resp.status();
    let mut headers = Vec::new();
    for (k, v) in resp.headers() {
        if let Ok(val) = v.to_str() {
            headers.push((k.as_str().to_string(), val.to_string()));
        }
    }
    let ct = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(CONTENT_TYPE.as_str()))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();
    let body = if !req.buffer_response && ct.contains("text/event-stream") {
        let stream = futures_util::stream::unfold(resp.into_body(), |mut incoming| async move {
            loop {
                match incoming.frame().await {
                    Some(Ok(frame)) => {
                        if let Ok(data) = frame.into_data() {
                            return Some((Ok(data), incoming));
                        }
                    }
                    Some(Err(err)) => return Some((Err(err.to_string()), incoming)),
                    None => return None,
                }
            }
        });
        McpHttpForwardBody::Stream(Box::pin(stream))
    } else {
        let collected = tokio::time::timeout(
            COMPAT_UPSTREAM_TIMEOUT,
            Limited::new(resp.into_body(), MAX_COMPAT_BODY_BYTES).collect(),
        )
        .await
        .map_err(|_| "upstream body timed out".to_string())?
        .map_err(|err| err.to_string())?
        .to_bytes();
        McpHttpForwardBody::Buffered(collected)
    };
    Ok(McpHttpForwardResponse {
        status,
        headers,
        body,
    })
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
