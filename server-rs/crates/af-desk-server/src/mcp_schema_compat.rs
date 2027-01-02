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
use http::header::{ACCEPT, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, HOST, ORIGIN};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Map, Value};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::{Semaphore, watch};
use tokio::task::{AbortHandle, JoinSet};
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
pub const MAX_COMPAT_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const COMPAT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const COMPAT_TOOLS_LIST_TIMEOUT: Duration = Duration::from_secs(60);
pub const COMPAT_TOOL_CALL_TIMEOUT: Duration = Duration::from_secs(630);
const MAX_PENDING_TOOLS_LIST_IDS: usize = 256;
const MAX_SCHEMA_DEPTH: usize = 64;
const MAX_RE2_REPEAT: u32 = 1000;
const MAX_COMPAT_CONNECTIONS: usize = 32;
const COMPAT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const COMPAT_BODY_READ_TIMEOUT: Duration = Duration::from_secs(30);
const COMPAT_ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(10);
const STDIO_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
const STDIO_KILL_WAIT: Duration = Duration::from_secs(1);
const STDIO_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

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
        let exit_code = match run_stdio_compat_proxy(&cmd, &child_args).await {
            Ok(code) => code.clamp(0, 255),
            Err(_) => 1,
        };
        std::process::exit(exit_code);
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
            changed |= sanitize_agy_schema_node(schema, 0);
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

fn sanitize_agy_schema_node(node: &mut Value, depth: usize) -> bool {
    if depth >= MAX_SCHEMA_DEPTH {
        return false;
    }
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
    let next_depth = depth + 1;
    for container in [
        "properties",
        "patternProperties",
        "$defs",
        "definitions",
        "dependentSchemas",
        "dependencies",
    ] {
        if let Some(Value::Object(entries)) = map.get_mut(container) {
            for sub_schema in entries.values_mut() {
                if sub_schema.is_object() {
                    changed |= sanitize_agy_schema_node(sub_schema, next_depth);
                }
            }
        }
    }
    if let Some(items_val) = map.get_mut("items") {
        match items_val {
            Value::Object(_) => changed |= sanitize_agy_schema_node(items_val, next_depth),
            Value::Array(items) => {
                for sub_schema in items.iter_mut() {
                    changed |= sanitize_agy_schema_node(sub_schema, next_depth);
                }
            }
            _ => {}
        }
    }
    for single in [
        "additionalProperties",
        "additionalItems",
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
            changed |= sanitize_agy_schema_node(sub_schema, next_depth);
        }
    }
    for list_kw in ["anyOf", "oneOf", "allOf", "prefixItems"] {
        if let Some(Value::Array(items)) = map.get_mut(list_kw) {
            for sub_schema in items.iter_mut() {
                changed |= sanitize_agy_schema_node(sub_schema, next_depth);
            }
        }
    }
    changed
}

#[derive(Clone, Copy)]
struct Re2GroupFrame {
    have_atom: bool,
    prev_was_repeat: bool,
    last_atom_size: u64,
    branch_size: u64,
    alt_max_size: u64,
}

impl Re2GroupFrame {
    const fn new() -> Self {
        Self {
            have_atom: false,
            prev_was_repeat: false,
            last_atom_size: 0,
            branch_size: 0,
            alt_max_size: 0,
        }
    }

    fn push_atom(&mut self, size: u64) {
        self.have_atom = true;
        self.prev_was_repeat = false;
        self.last_atom_size = size;
        self.branch_size = self.branch_size.saturating_add(size);
    }

    fn reset_assertion(&mut self) {
        self.have_atom = false;
        self.prev_was_repeat = false;
        self.last_atom_size = 0;
    }

    fn reset_alt(&mut self) {
        self.alt_max_size = self.alt_max_size.max(self.branch_size);
        self.branch_size = 0;
        self.last_atom_size = 0;
        self.have_atom = false;
        self.prev_was_repeat = false;
    }

    fn total_size(&self) -> u64 {
        self.alt_max_size.max(self.branch_size)
    }
}

enum Re2Escape {
    Char(char),
    Class,
    Assertion,
    Quoted(u64),
    EmptyQuoted,
}

enum RepeatBrace {
    NotRepeat,
    Valid(usize, u32, Option<u32>),
    Invalid,
}

fn is_go_posix_class(name: &str) -> bool {
    matches!(
        name,
        "alnum"
            | "alpha"
            | "ascii"
            | "blank"
            | "cntrl"
            | "digit"
            | "graph"
            | "lower"
            | "print"
            | "punct"
            | "space"
            | "upper"
            | "word"
            | "xdigit"
    )
}

fn is_go_unicode_property(name: &str) -> bool {
    matches!(
        name,
        "C" | "Cc"
            | "Cf"
            | "Co"
            | "Cs"
            | "L"
            | "Ll"
            | "Lm"
            | "Lo"
            | "Lt"
            | "Lu"
            | "M"
            | "Mc"
            | "Me"
            | "Mn"
            | "N"
            | "Nd"
            | "Nl"
            | "No"
            | "P"
            | "Pc"
            | "Pd"
            | "Pe"
            | "Pf"
            | "Pi"
            | "Po"
            | "Ps"
            | "S"
            | "Sc"
            | "Sk"
            | "Sm"
            | "So"
            | "Z"
            | "Zl"
            | "Zp"
            | "Zs"
            | "Adlam"
            | "Ahom"
            | "Anatolian_Hieroglyphs"
            | "Arabic"
            | "Armenian"
            | "Avestan"
            | "Balinese"
            | "Bamum"
            | "Bassa_Vah"
            | "Batak"
            | "Bengali"
            | "Bhaiksuki"
            | "Bopomofo"
            | "Brahmi"
            | "Braille"
            | "Buginese"
            | "Buhid"
            | "Canadian_Aboriginal"
            | "Carian"
            | "Caucasian_Albanian"
            | "Chakma"
            | "Cham"
            | "Cherokee"
            | "Chorasmian"
            | "Common"
            | "Coptic"
            | "Cuneiform"
            | "Cypriot"
            | "Cypro_Minoan"
            | "Cyrillic"
            | "Deseret"
            | "Devanagari"
            | "Dives_Akuru"
            | "Dogra"
            | "Duployan"
            | "Egyptian_Hieroglyphs"
            | "Elbasan"
            | "Elymaic"
            | "Ethiopic"
            | "Georgian"
            | "Glagolitic"
            | "Gothic"
            | "Grantha"
            | "Greek"
            | "Gujarati"
            | "Gunjala_Gondi"
            | "Gurmukhi"
            | "Han"
            | "Hangul"
            | "Hanifi_Rohingya"
            | "Hanunoo"
            | "Hatran"
            | "Hebrew"
            | "Hiragana"
            | "Imperial_Aramaic"
            | "Inherited"
            | "Inscriptional_Pahlavi"
            | "Inscriptional_Parthian"
            | "Javanese"
            | "Kaithi"
            | "Kannada"
            | "Katakana"
            | "Kawi"
            | "Kayah_Li"
            | "Kharoshthi"
            | "Khitan_Small_Script"
            | "Khmer"
            | "Khojki"
            | "Khudawadi"
            | "Lao"
            | "Latin"
            | "Lepcha"
            | "Limbu"
            | "Linear_A"
            | "Linear_B"
            | "Lisu"
            | "Lycian"
            | "Lydian"
            | "Mahajani"
            | "Makasar"
            | "Malayalam"
            | "Mandaic"
            | "Manichaean"
            | "Marchen"
            | "Masaram_Gondi"
            | "Medefaidrin"
            | "Meetei_Mayek"
            | "Mende_Kikakui"
            | "Meroitic_Cursive"
            | "Meroitic_Hieroglyphs"
            | "Miao"
            | "Modi"
            | "Mongolian"
            | "Mro"
            | "Multani"
            | "Myanmar"
            | "Nabataean"
            | "Nag_Mundari"
            | "Nandinagari"
            | "New_Tai_Lue"
            | "Newa"
            | "Nko"
            | "Nushu"
            | "Nyiakeng_Puachue_Hmong"
            | "Ogham"
            | "Ol_Chiki"
            | "Old_Hungarian"
            | "Old_Italic"
            | "Old_North_Arabian"
            | "Old_Permic"
            | "Old_Persian"
            | "Old_Sogdian"
            | "Old_South_Arabian"
            | "Old_Turkic"
            | "Old_Uyghur"
            | "Oriya"
            | "Osage"
            | "Osmanya"
            | "Pahawh_Hmong"
            | "Palmyrene"
            | "Pau_Cin_Hau"
            | "Phags_Pa"
            | "Phoenician"
            | "Psalter_Pahlavi"
            | "Rejang"
            | "Runic"
            | "Samaritan"
            | "Saurashtra"
            | "Sharada"
            | "Shavian"
            | "Siddham"
            | "SignWriting"
            | "Sinhala"
            | "Sogdian"
            | "Sora_Sompeng"
            | "Soyombo"
            | "Sundanese"
            | "Syloti_Nagri"
            | "Syriac"
            | "Tagalog"
            | "Tagbanwa"
            | "Tai_Le"
            | "Tai_Tham"
            | "Tai_Viet"
            | "Takri"
            | "Tamil"
            | "Tangsa"
            | "Tangut"
            | "Telugu"
            | "Thaana"
            | "Thai"
            | "Tibetan"
            | "Tifinagh"
            | "Tirhuta"
            | "Toto"
            | "Ugaritic"
            | "Vai"
            | "Vithkuqi"
            | "Wancho"
            | "Warang_Citi"
            | "Yezidi"
            | "Yi"
            | "Zanabazar_Square"
    )
}

fn parse_re2_escape(bytes: &[u8], i: &mut usize, in_class: bool) -> Option<Re2Escape> {
    if *i >= bytes.len() {
        return None;
    }
    let next = bytes[*i];
    *i += 1;
    match next {
        b'a' => Some(Re2Escape::Char('\u{0007}')),
        b'f' => Some(Re2Escape::Char('\u{000C}')),
        b't' => Some(Re2Escape::Char('\t')),
        b'n' => Some(Re2Escape::Char('\n')),
        b'r' => Some(Re2Escape::Char('\r')),
        b'v' => Some(Re2Escape::Char('\u{000B}')),
        b'd' | b'D' | b's' | b'S' | b'w' | b'W' => Some(Re2Escape::Class),
        b'A' | b'z' | b'b' | b'B' => {
            if in_class {
                None
            } else {
                Some(Re2Escape::Assertion)
            }
        }
        b'Q' => {
            if in_class {
                return None;
            }
            let content_start = *i;
            while *i < bytes.len() {
                if bytes[*i] == b'\\' && *i + 1 < bytes.len() && bytes[*i + 1] == b'E' {
                    let content_len = (*i - content_start) as u64;
                    *i += 2;
                    return Some(if content_len == 0 {
                        Re2Escape::EmptyQuoted
                    } else {
                        Re2Escape::Quoted(content_len)
                    });
                }
                *i += 1;
            }
            None
        }
        b'p' | b'P' => {
            if *i >= bytes.len() {
                return None;
            }
            if bytes[*i] == b'{' {
                let start = *i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'}' {
                    end += 1;
                }
                if end >= bytes.len() || end == start {
                    return None;
                }
                let name = std::str::from_utf8(&bytes[start..end]).ok()?;
                let name = name.strip_prefix('^').unwrap_or(name);
                if !is_go_unicode_property(name) {
                    return None;
                }
                *i = end + 1;
                Some(Re2Escape::Class)
            } else {
                let ch = bytes[*i];
                if matches!(ch, b'C' | b'L' | b'M' | b'N' | b'P' | b'S' | b'Z') {
                    *i += 1;
                    Some(Re2Escape::Class)
                } else {
                    None
                }
            }
        }
        b'x' => {
            if *i >= bytes.len() {
                return None;
            }
            if bytes[*i] == b'{' {
                let start = *i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'}' {
                    end += 1;
                }
                if end >= bytes.len() || end == start || end - start > 6 {
                    return None;
                }
                let hex = std::str::from_utf8(&bytes[start..end]).ok()?;
                if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                let code = u32::from_str_radix(hex, 16).ok()?;
                let ch = char::from_u32(code)?;
                *i = end + 1;
                Some(Re2Escape::Char(ch))
            } else {
                if *i + 2 > bytes.len() {
                    return None;
                }
                let hex = std::str::from_utf8(&bytes[*i..*i + 2]).ok()?;
                if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                let code = u32::from_str_radix(hex, 16).ok()?;
                let ch = char::from_u32(code)?;
                *i += 2;
                Some(Re2Escape::Char(ch))
            }
        }
        b'0' => {
            let mut val: u32 = 0;
            let mut count = 0usize;
            while count < 2 && *i < bytes.len() && matches!(bytes[*i], b'0'..=b'7') {
                val = val * 8 + u32::from(bytes[*i] - b'0');
                *i += 1;
                count += 1;
            }
            char::from_u32(val).map(Re2Escape::Char)
        }
        b' ' | b'!'..=b'/' | b':'..=b'@' | b'['..=b'`' | b'{'..=b'~' => {
            Some(Re2Escape::Char(next as char))
        }
        _ => None,
    }
}

fn next_utf8_char(s: &str, i: &mut usize) -> Option<char> {
    let rest = s.get(*i..)?;
    let ch = rest.chars().next()?;
    *i += ch.len_utf8();
    Some(ch)
}

fn parse_re2_class_atom(s: &str, bytes: &[u8], i: &mut usize) -> Option<Option<char>> {
    if bytes[*i] == b'\\' {
        *i += 1;
        return match parse_re2_escape(bytes, i, true)? {
            Re2Escape::Char(c) => Some(Some(c)),
            Re2Escape::Class => Some(None),
            Re2Escape::Assertion | Re2Escape::Quoted(_) | Re2Escape::EmptyQuoted => None,
        };
    }
    if bytes[*i] == b'[' && *i + 1 < bytes.len() && bytes[*i + 1] == b':' {
        if bytes.get(*i + 2) == Some(&b']') {
            return None;
        }
        let mut start = *i + 2;
        if start < bytes.len() && bytes[start] == b'^' {
            if bytes.get(start + 1) == Some(&b':') && bytes.get(start + 2) == Some(&b']') {
                return None;
            }
            start += 1;
        }
        let mut end = start;
        while end + 1 < bytes.len() && !(bytes[end] == b':' && bytes[end + 1] == b']') {
            end += 1;
        }
        if end + 1 < bytes.len() {
            if end == start {
                return None;
            }
            let name = std::str::from_utf8(&bytes[start..end]).ok()?;
            if is_go_posix_class(name) {
                *i = end + 2;
                return Some(None);
            }
            return None;
        }
    }
    next_utf8_char(s, i).map(Some)
}

fn parse_re2_char_class(s: &str, bytes: &[u8], i: &mut usize) -> bool {
    if *i >= bytes.len() {
        return false;
    }
    if bytes[*i] == b'^' {
        *i += 1;
        if *i >= bytes.len() {
            return false;
        }
    }
    let mut first = true;
    while *i < bytes.len() {
        if bytes[*i] == b']' && !first {
            *i += 1;
            return true;
        }
        first = false;
        let Some(lo) = parse_re2_class_atom(s, bytes, i) else {
            return false;
        };
        if *i < bytes.len()
            && bytes[*i] == b'-'
            && *i + 1 < bytes.len()
            && bytes[*i + 1] != b']'
            && let Some(lo_char) = lo
        {
            *i += 1;
            let Some(Some(hi_char)) = parse_re2_class_atom(s, bytes, i) else {
                return false;
            };
            if lo_char > hi_char {
                return false;
            }
        }
    }
    false
}

fn parse_re2_repeat_brace(bytes: &[u8], start: usize) -> RepeatBrace {
    let mut i = start + 1;
    let m_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == m_start || i >= bytes.len() {
        return RepeatBrace::NotRepeat;
    }
    let Ok(m_str) = std::str::from_utf8(&bytes[m_start..i]) else {
        return RepeatBrace::Invalid;
    };
    let m_parsed = m_str.parse::<u32>().ok();
    if bytes[i] == b'}' {
        i += 1;
        return match m_parsed {
            Some(m) if m <= MAX_RE2_REPEAT => RepeatBrace::Valid(i, m, Some(m)),
            _ => RepeatBrace::Invalid,
        };
    }
    if bytes[i] != b',' {
        return RepeatBrace::NotRepeat;
    }
    i += 1;
    if i >= bytes.len() {
        return RepeatBrace::NotRepeat;
    }
    if bytes[i] == b'}' {
        i += 1;
        return match m_parsed {
            Some(m) if m <= MAX_RE2_REPEAT => RepeatBrace::Valid(i, m, None),
            _ => RepeatBrace::Invalid,
        };
    }
    let n_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == n_start || i >= bytes.len() || bytes[i] != b'}' {
        return RepeatBrace::NotRepeat;
    }
    let Ok(n_str) = std::str::from_utf8(&bytes[n_start..i]) else {
        return RepeatBrace::Invalid;
    };
    let n_parsed = n_str.parse::<u32>().ok();
    i += 1;
    match (m_parsed, n_parsed) {
        (Some(m), Some(n)) if m <= n && n <= MAX_RE2_REPEAT => RepeatBrace::Valid(i, m, Some(n)),
        _ => RepeatBrace::Invalid,
    }
}

pub fn is_re2_safe_pattern(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut i = 0usize;
    let mut capture_names: BTreeSet<&str> = BTreeSet::new();
    let mut stack = vec![Re2GroupFrame::new()];
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\\' => {
                i += 1;
                let Some(esc) = parse_re2_escape(bytes, &mut i, false) else {
                    return false;
                };
                if let Some(frame) = stack.last_mut() {
                    match esc {
                        Re2Escape::Assertion => frame.reset_assertion(),
                        Re2Escape::Char(_) | Re2Escape::Class => frame.push_atom(1),
                        Re2Escape::Quoted(len) => frame.push_atom(len),
                        Re2Escape::EmptyQuoted => {}
                    }
                }
            }
            b'[' => {
                i += 1;
                if !parse_re2_char_class(pattern, bytes, &mut i) {
                    return false;
                }
                if let Some(frame) = stack.last_mut() {
                    frame.push_atom(1);
                }
            }
            b'(' => {
                i += 1;
                if i < bytes.len() && bytes[i] == b'?' {
                    i += 1;
                    if i >= bytes.len() {
                        return false;
                    }
                    let tag = bytes[i];
                    if tag == b':' {
                        i += 1;
                        stack.push(Re2GroupFrame::new());
                    } else if tag == b'P' {
                        i += 1;
                        if i >= bytes.len() || bytes[i] != b'<' {
                            return false;
                        }
                        i += 1;
                        let name_start = i;
                        while i < bytes.len() && bytes[i] != b'>' {
                            let ch = bytes[i];
                            if !(ch.is_ascii_alphanumeric() || ch == b'_') {
                                return false;
                            }
                            i += 1;
                        }
                        if i == name_start || i >= bytes.len() {
                            return false;
                        }
                        let Ok(name) = std::str::from_utf8(&bytes[name_start..i]) else {
                            return false;
                        };
                        if !capture_names.insert(name) {
                            return false;
                        }
                        i += 1;
                        stack.push(Re2GroupFrame::new());
                    } else {
                        let mut saw_flag = false;
                        let mut saw_minus = false;
                        let mut saw_after_minus = false;
                        while i < bytes.len() && !matches!(bytes[i], b':' | b')') {
                            match bytes[i] {
                                b'i' | b'm' | b's' | b'U' => {
                                    saw_flag = true;
                                    if saw_minus {
                                        saw_after_minus = true;
                                    }
                                    i += 1;
                                }
                                b'-' if !saw_minus => {
                                    saw_minus = true;
                                    i += 1;
                                }
                                _ => return false,
                            }
                        }
                        if !saw_flag || (saw_minus && !saw_after_minus) || i >= bytes.len() {
                            return false;
                        }
                        let close = bytes[i];
                        i += 1;
                        if close == b':' {
                            stack.push(Re2GroupFrame::new());
                        } else if let Some(frame) = stack.last_mut() {
                            frame.reset_assertion();
                        }
                    }
                } else {
                    stack.push(Re2GroupFrame::new());
                }
            }
            b')' => {
                if stack.len() <= 1 {
                    return false;
                }
                let Some(popped) = stack.pop() else {
                    return false;
                };
                if let Some(frame) = stack.last_mut() {
                    frame.push_atom(popped.total_size());
                }
                i += 1;
            }
            b'|' => {
                if let Some(frame) = stack.last_mut() {
                    frame.reset_alt();
                }
                i += 1;
            }
            b'^' | b'$' => {
                if let Some(frame) = stack.last_mut() {
                    frame.reset_assertion();
                }
                i += 1;
            }
            b'*' | b'+' | b'?' => {
                let Some(frame) = stack.last_mut() else {
                    return false;
                };
                if !frame.have_atom || frame.prev_was_repeat {
                    return false;
                }
                i += 1;
                if i < bytes.len() && bytes[i] == b'?' {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'+' {
                    return false;
                }
                frame.prev_was_repeat = true;
            }
            b'{' => match parse_re2_repeat_brace(bytes, i) {
                RepeatBrace::Invalid => return false,
                RepeatBrace::Valid(next_i, min_val, max_opt) => {
                    let Some(frame) = stack.last_mut() else {
                        return false;
                    };
                    if !frame.have_atom || frame.prev_was_repeat {
                        return false;
                    }
                    let count = u64::from(max_opt.unwrap_or(min_val));
                    if count > 0 {
                        let product = frame.last_atom_size.saturating_mul(count);
                        if product > u64::from(MAX_RE2_REPEAT) {
                            return false;
                        }
                        frame.branch_size = frame
                            .branch_size
                            .saturating_sub(frame.last_atom_size)
                            .saturating_add(product);
                        frame.last_atom_size = product;
                    } else {
                        frame.branch_size = frame.branch_size.saturating_sub(frame.last_atom_size);
                        frame.last_atom_size = 0;
                    }
                    i = next_i;
                    if i < bytes.len() && bytes[i] == b'?' {
                        i += 1;
                    }
                    if i < bytes.len() && bytes[i] == b'+' {
                        return false;
                    }
                    frame.prev_was_repeat = true;
                }
                RepeatBrace::NotRepeat => {
                    if let Some(frame) = stack.last_mut() {
                        frame.push_atom(1);
                    }
                    i += 1;
                }
            },
            _ => {
                if next_utf8_char(pattern, &mut i).is_none() {
                    return false;
                }
                if let Some(frame) = stack.last_mut() {
                    frame.push_atom(1);
                }
            }
        }
    }
    stack.len() == 1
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

fn flush_sse_event(
    event_lines: &mut Vec<(String, String)>,
    pending_ids: &BTreeSet<String>,
    class_b_off: bool,
    out: &mut String,
) -> bool {
    if event_lines.is_empty() {
        return false;
    }
    let mut data_parts: Vec<&str> = Vec::new();
    let mut first_data_idx: Option<usize> = None;
    for (idx, (line, _eol)) in event_lines.iter().enumerate() {
        if let Some(payload) = line
            .strip_prefix("data:")
            .map(|rest| rest.strip_prefix(' ').unwrap_or(rest))
        {
            if first_data_idx.is_none() {
                first_data_idx = Some(idx);
            }
            data_parts.push(payload);
        }
    }
    if !data_parts.is_empty() {
        let combined = data_parts.join("\n");
        if let Some((sanitized, _)) =
            sanitize_agy_tools_list_response_bytes(combined.as_bytes(), pending_ids, class_b_off)
            && sanitized != combined.as_bytes()
            && let Ok(sanitized_str) = std::str::from_utf8(&sanitized)
        {
            let eol = event_lines
                .first()
                .map(|(_, e)| e.as_str())
                .filter(|e| !e.is_empty())
                .unwrap_or("\n");
            let insert_idx = first_data_idx.unwrap_or(0);
            for (idx, (line, line_eol)) in event_lines.iter().enumerate() {
                if line.starts_with("data:") {
                    if idx == insert_idx {
                        out.push_str("data: ");
                        out.push_str(sanitized_str);
                        out.push_str(eol);
                    }
                    continue;
                }
                out.push_str(line);
                out.push_str(line_eol);
            }
            event_lines.clear();
            return true;
        }
    }
    for (line, line_eol) in event_lines.drain(..) {
        out.push_str(&line);
        out.push_str(&line_eol);
    }
    false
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
    let mut event_lines: Vec<(String, String)> = Vec::new();
    let mut changed = false;
    for chunk in text.split_inclusive('\n') {
        let (line, eol) = if let Some(stripped) = chunk.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = chunk.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (chunk, "")
        };
        if line.is_empty() {
            changed |= flush_sse_event(&mut event_lines, pending_ids, class_b_off, &mut out);
            out.push_str(eol);
        } else {
            event_lines.push((line.to_string(), eol.to_string()));
        }
    }
    changed |= flush_sse_event(&mut event_lines, pending_ids, class_b_off, &mut out);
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
        let removed: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        for id in ids {
            self.set.remove(id);
        }
        self.order.retain(|item| !removed.contains(item.as_str()));
    }
}

fn read_line_bounded_sync<R: std::io::BufRead>(
    reader: &mut R,
    max_bytes: usize,
    out: &mut Vec<u8>,
) -> std::io::Result<bool> {
    out.clear();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(!out.is_empty());
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if out.len().saturating_add(take) > max_bytes {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "stdio MCP line exceeded size limit",
                ));
            }
            out.extend_from_slice(&buf[..take]);
            reader.consume(take);
            return Ok(true);
        }
        let take = buf.len();
        if out.len().saturating_add(take) > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "stdio MCP line exceeded size limit",
            ));
        }
        out.extend_from_slice(buf);
        reader.consume(take);
    }
}

async fn read_line_bounded_async<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
    out: &mut Vec<u8>,
) -> std::io::Result<bool> {
    out.clear();
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            return Ok(!out.is_empty());
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if out.len().saturating_add(take) > max_bytes {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "stdio MCP line exceeded size limit",
                ));
            }
            out.extend_from_slice(&buf[..take]);
            reader.consume(take);
            return Ok(true);
        }
        let take = buf.len();
        if out.len().saturating_add(take) > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "stdio MCP line exceeded size limit",
            ));
        }
        out.extend_from_slice(buf);
        reader.consume(take);
    }
}

async fn wait_termination_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let mut sigint = signal(SignalKind::interrupt()).ok();
        tokio::select! {
            _ = async {
                if let Some(s) = sigterm.as_mut() {
                    let _ = s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
            _ = async {
                if let Some(s) = sigint.as_mut() {
                    let _ = s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn terminate_stdio_child(child: &mut tokio::process::Child) -> i32 {
    let _ = child.start_kill();
    match tokio::time::timeout(STDIO_KILL_WAIT, child.wait()).await {
        Ok(Ok(status)) => status.code().unwrap_or(1),
        _ => 1,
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
        let _ = terminate_stdio_child(&mut child).await;
        return Err("missing child stdin".to_string());
    };
    let Some(child_stdout) = child.stdout.take() else {
        let _ = terminate_stdio_child(&mut child).await;
        return Err("missing child stdout".to_string());
    };
    let pending = Arc::new(Mutex::new(PendingIds::default()));
    let pending_in = Arc::clone(&pending);
    let class_b_off = is_class_b_disabled();

    let (in_tx, mut in_rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, String>>(32);
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut reader = std::io::BufReader::new(stdin.lock());
        let mut line = Vec::new();
        loop {
            match read_line_bounded_sync(&mut reader, MAX_COMPAT_BODY_BYTES, &mut line) {
                Ok(false) => break,
                Ok(true) => {
                    let owned = std::mem::take(&mut line);
                    if in_tx.blocking_send(Ok(owned)).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = in_tx.blocking_send(Err(err.to_string()));
                    break;
                }
            }
        }
    });
    let mut in_task = tokio::spawn(async move {
        let mut fatal: Option<String> = None;
        while let Some(item) = in_rx.recv().await {
            let line = match item {
                Ok(bytes) => bytes,
                Err(err) => {
                    fatal = Some(err);
                    break;
                }
            };
            if !class_b_off {
                let trimmed = trim_ascii_eol(&line);
                let ids = collect_tools_list_request_ids(trimmed);
                if !ids.is_empty()
                    && let Ok(mut guard) = pending_in.lock()
                {
                    guard.insert_all(ids);
                }
            }
            if child_stdin.write_all(&line).await.is_err() || child_stdin.flush().await.is_err() {
                break;
            }
        }
        let _ = child_stdin.shutdown().await;
        fatal
    });

    let mut out_task = tokio::spawn(async move {
        use std::io::Write;
        let mut reader = BufReader::new(child_stdout);
        let mut line = Vec::new();
        let mut fatal: Option<String> = None;
        loop {
            match read_line_bounded_async(&mut reader, MAX_COMPAT_BODY_BYTES, &mut line).await {
                Ok(false) => break,
                Ok(true) => {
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
                                let mut out = sanitized;
                                out.extend_from_slice(eol);
                                Some(out)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let out_bytes = replacement.unwrap_or_else(|| std::mem::take(&mut line));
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
                        fatal = Some("stdout closed".to_string());
                        break;
                    }
                }
                Err(err) => {
                    fatal = Some(err.to_string());
                    break;
                }
            }
        }
        fatal
    });

    let mut in_done = false;
    let mut out_done = false;
    let exit_result: Result<i32, String> = loop {
        tokio::select! {
            status = child.wait() => {
                let code = status
                    .map_err(|err| format!("failed waiting for stdio MCP server: {err}"))?
                    .code()
                    .unwrap_or(1);
                break Ok(code);
            }
            _ = wait_termination_signal() => {
                if !in_done {
                    in_task.abort();
                    in_done = true;
                }
                match tokio::time::timeout(STDIO_SHUTDOWN_GRACE, child.wait()).await {
                    Ok(Ok(status)) => break Ok(status.code().unwrap_or(1)),
                    _ => break Ok(terminate_stdio_child(&mut child).await),
                }
            }
            res = &mut in_task, if !in_done => {
                in_done = true;
                if let Ok(Some(err)) = res {
                    let _ = terminate_stdio_child(&mut child).await;
                    break Err(err);
                }
                match tokio::time::timeout(STDIO_SHUTDOWN_GRACE, child.wait()).await {
                    Ok(Ok(status)) => break Ok(status.code().unwrap_or(1)),
                    _ => break Ok(terminate_stdio_child(&mut child).await),
                }
            }
            res = &mut out_task, if !out_done => {
                out_done = true;
                if let Ok(Some(err)) = res {
                    let _ = terminate_stdio_child(&mut child).await;
                    if err == "stdout closed" {
                        break Ok(1);
                    }
                    break Err(err);
                }
            }
        }
    };
    let mut final_result = exit_result;
    if !out_done {
        match tokio::time::timeout(STDIO_DRAIN_TIMEOUT, &mut out_task).await {
            Ok(Ok(Some(err))) => {
                if err != "stdout closed" && final_result.is_ok() {
                    final_result = Err(err);
                }
            }
            Ok(_) => {}
            Err(_) => out_task.abort(),
        }
    }
    if !in_done {
        in_task.abort();
    }
    final_result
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
    shutdown_tx: watch::Sender<bool>,
    abort_handle: AbortHandle,
}

impl Drop for McpHttpCompatProxy {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.state.routes.lock() {
            guard.clear();
        }
        let _ = self.shutdown_tx.send_replace(true);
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
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let accept_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            let permits = Arc::new(Semaphore::new(MAX_COMPAT_CONNECTIONS));
            let mut connections = JoinSet::new();
            loop {
                let permit = tokio::select! {
                    _ = shutdown_rx.changed() => break,
                    acquired = Arc::clone(&permits).acquire_owned() => match acquired {
                        Ok(permit) => permit,
                        Err(_) => break,
                    }
                };
                let stream = loop {
                    tokio::select! {
                        _ = shutdown_rx.changed() => {
                            drop(permit);
                            connections.abort_all();
                            return;
                        }
                        accepted = listener.accept() => match accepted {
                            Ok((stream, _)) => break stream,
                            Err(_) => tokio::time::sleep(COMPAT_ACCEPT_RETRY_DELAY).await,
                        },
                        Some(_) = connections.join_next(), if !connections.is_empty() => {}
                    }
                };
                let conn_state = Arc::clone(&accept_state);
                let mut conn_shutdown = shutdown_rx.clone();
                connections.spawn(async move {
                    let service = hyper::service::service_fn(move |req| {
                        handle_compat_http_request(req, Arc::clone(&conn_state))
                    });
                    let conn = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(COMPAT_HEADER_READ_TIMEOUT)
                        .serve_connection(TokioIo::new(stream), service);
                    tokio::select! {
                        _ = conn => {}
                        _ = conn_shutdown.changed() => {}
                    }
                    drop(permit);
                });
            }
            connections.abort_all();
        });
        Ok(Self {
            state,
            shutdown_tx,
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
        let normalized_url = Url::parse(upstream_url)
            .map(|parsed| parsed.as_str().to_string())
            .unwrap_or_else(|_| upstream_url.to_string());
        let route_id = Uuid::new_v4().simple().to_string();
        let proxy_token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let route = Arc::new(ProxyRoute {
            upstream_url: normalized_url,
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
        let (proxy_url, proxy_token) = self.register_route(parsed.as_str(), upstream_headers);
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

fn is_loopback_url_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    }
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
    if !is_valid_loopback_host(request.headers(), state.port)
        || request.headers().contains_key(ORIGIN)
    {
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
    let Ok(parsed_upstream) = Url::parse(&route.upstream_url) else {
        return Ok(status_resp(StatusCode::BAD_GATEWAY));
    };
    let upstream_req = McpHttpForwardRequest {
        method,
        url: parsed_upstream.as_str().to_string(),
        headers: forward_headers,
        body,
        buffer_response,
    };
    let upstream_res = match parsed_upstream.scheme() {
        "https" => {
            let Some(forwarder) = HTTPS_FORWARDER.get() else {
                return Ok(status_resp(StatusCode::BAD_GATEWAY));
            };
            forwarder.forward(upstream_req).await
        }
        "http" => forward_plain_http(upstream_req).await,
        _ => Err("unsupported upstream scheme".to_string()),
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
    if url.scheme() != "http" || !is_loopback_url_host(&url) {
        return Err("plain HTTP upstream must be a loopback address".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "missing upstream host".to_string())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "missing upstream port".to_string())?;
    let connect_host = host.trim_matches(['[', ']']);
    let addrs: Vec<SocketAddr> = if let Ok(ip) = connect_host.parse::<std::net::IpAddr>() {
        if !ip.is_loopback() {
            return Err("plain HTTP upstream IP must be loopback".to_string());
        }
        vec![SocketAddr::new(ip, port)]
    } else {
        let resolved: Vec<SocketAddr> = tokio::net::lookup_host((connect_host, port))
            .await
            .map_err(|err| err.to_string())?
            .collect();
        if resolved.is_empty()
            || resolved
                .iter()
                .any(|candidate| !candidate.ip().is_loopback())
        {
            return Err(
                "plain HTTP upstream DNS lookup must resolve only to loopback addresses"
                    .to_string(),
            );
        }
        resolved
    };
    let stream = tokio::time::timeout(COMPAT_CONNECT_TIMEOUT, TcpStream::connect(addrs.as_slice()))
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
    let op_timeout = if req.buffer_response {
        COMPAT_TOOLS_LIST_TIMEOUT
    } else {
        COMPAT_TOOL_CALL_TIMEOUT
    };
    let resp = tokio::time::timeout(op_timeout, sender.send_request(hyper_req))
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
            op_timeout,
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
