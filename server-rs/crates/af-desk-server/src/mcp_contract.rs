#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

pub struct WorkSendShape {
    pub recipients: usize,
    pub subject: bool,
    pub thread: bool,
}

pub fn work_send_shape(kind: &str) -> Option<WorkSendShape> {
    let (recipients, subject, thread) = match kind {
        "gmail" => (usize::MAX, true, true),
        "slack" => (1, false, true),
        "telegram" | "discord" | "whatsapp" | "linkedin" => (1, false, false),
        "x" => (0, false, false),
        _ => return None,
    };
    Some(WorkSendShape {
        recipients,
        subject,
        thread,
    })
}

const VALID_SCHEMA_TYPES: [&str; 7] = [
    "object", "array", "string", "boolean", "null", "integer", "number",
];

const SUPPORTED_SCHEMA_KEYWORDS: [&str; 19] = [
    "$schema",
    "$comment",
    "title",
    "description",
    "default",
    "examples",
    "type",
    "const",
    "enum",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "items",
    "minItems",
    "maxItems",
    "properties",
    "required",
    "additionalProperties",
];

/// Standard 4-hint MCP tool annotations declared on every internal tool descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolAnnotations {
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub idempotent_hint: bool,
    pub open_world_hint: bool,
}

impl ToolAnnotations {
    /// Returns honest annotations for a pure local read-only tool.
    pub const fn read_only() -> Self {
        Self {
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        }
    }

    /// Returns honest annotations for a local non-destructive write tool.
    pub const fn local_write(idempotent_hint: bool) -> Self {
        Self {
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint,
            open_world_hint: false,
        }
    }

    /// Serializes the 4-hint annotation block to MCP `tools/list` JSON.
    pub fn to_json(self) -> Value {
        json!({
            "readOnlyHint": self.read_only_hint,
            "destructiveHint": self.destructive_hint,
            "idempotentHint": self.idempotent_hint,
            "openWorldHint": self.open_world_hint,
        })
    }
}

/// Returns the strict nullable error object schema `{code, message, missing?} | null` for unified envelopes.
pub fn envelope_error_schema() -> Value {
    json!({
        "type": ["object", "null"],
        "properties": {
            "code": { "type": "string", "minLength": 1 },
            "message": { "type": "string", "minLength": 1 },
            "missing": { "type": "string", "minLength": 1 },
        },
        "required": ["code", "message"],
        "additionalProperties": false,
    })
}

/// Builds a strict Code Mode `outputSchema` for the unified `{schema, ok, error, data}` envelope.
pub fn envelope_output_schema(schema_id: &str, data_schema: Value) -> Value {
    let nullable_data = make_object_schema_nullable(data_schema);
    json!({
        "type": "object",
        "properties": {
            "schema": { "type": "string", "const": schema_id },
            "ok": { "type": "boolean" },
            "error": envelope_error_schema(),
            "data": nullable_data,
        },
        "required": ["schema", "ok", "error", "data"],
        "additionalProperties": false,
    })
}

/// Builds a unified success envelope payload `{schema, ok: true, error: null, data}`.
pub fn ok_envelope(schema_id: &str, data: Value) -> Value {
    json!({
        "schema": schema_id,
        "ok": true,
        "error": Value::Null,
        "data": data,
    })
}

/// Builds a unified domain-error envelope payload `{schema, ok: false, error: {code, message, missing?}, data: null}`.
pub fn err_envelope_with_missing(
    schema_id: &str,
    code: &str,
    message: &str,
    missing: Option<&str>,
) -> Value {
    let mut error = json!({
        "code": code,
        "message": message,
    });
    if let Some(missing) = missing {
        error["missing"] = json!(missing);
    }
    json!({
        "schema": schema_id,
        "ok": false,
        "error": error,
        "data": Value::Null,
    })
}

/// Builds a dual-payload MCP `CallToolResult` carrying both `structuredContent` and identical JSON in `content[0].text`.
pub fn dual_payload_tool_result(structured: Value, is_error: bool) -> Value {
    let text = serde_json::to_string(&structured).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": is_error,
    })
}

/// Builds a dual-payload MCP `CallToolResult` (`isError: false`) wrapping a unified success envelope.
pub fn ok_tool_call_result(schema_id: &str, data: Value) -> Value {
    dual_payload_tool_result(ok_envelope(schema_id, data), false)
}

/// Builds a dual-payload MCP `CallToolResult` (`isError: true`) wrapping a unified error envelope with optional `missing`.
pub fn err_tool_call_result_with_missing(
    schema_id: &str,
    code: &str,
    message: &str,
    missing: Option<&str>,
) -> Value {
    dual_payload_tool_result(
        err_envelope_with_missing(schema_id, code, message, missing),
        true,
    )
}

/// Builds a dual-payload MCP `CallToolResult` (`isError: true`) wrapping a unified error envelope.
pub fn err_tool_call_result(schema_id: &str, code: &str, message: &str) -> Value {
    err_tool_call_result_with_missing(schema_id, code, message, None)
}

/// Validates that a `tools/list` descriptor declares honest 4-hint boolean `annotations`.
#[cfg(any(test, feature = "test-support"))]
pub fn validate_tool_annotations(descriptor: &Value, path: &str) -> Result<(), String> {
    let Some(annotations) = descriptor.get("annotations").and_then(Value::as_object) else {
        return Err(format!("{path}: missing annotations object"));
    };
    let read_only = require_bool_field(annotations, "readOnlyHint", path)?;
    let destructive = require_bool_field(annotations, "destructiveHint", path)?;
    let _idempotent = require_bool_field(annotations, "idempotentHint", path)?;
    let _open_world = require_bool_field(annotations, "openWorldHint", path)?;
    if read_only && destructive {
        return Err(format!(
            "{path}.annotations: readOnlyHint=true contradicts destructiveHint=true"
        ));
    }
    Ok(())
}

/// Validates that an MCP `inputSchema` declares `additionalProperties: false` on every object node.
#[cfg(any(test, feature = "test-support"))]
pub fn validate_strict_input_schema(schema: &Value, path: &str) -> Result<(), String> {
    validate_strict_input_node(schema, path, true)
}

#[cfg(any(test, feature = "test-support"))]
pub fn validate_mcp_tool_name(name: &str) -> Result<(), String> {
    const MAX_BYTES: usize = 64 - "mcp__agentflow-desk-mcp__".len();
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
    if name.is_empty() || name.len() > MAX_BYTES || !name.bytes().all(allowed) {
        return Err(format!(
            "tool name '{name}' must be 1 to {MAX_BYTES} characters of [a-zA-Z0-9_-]"
        ));
    }
    Ok(())
}

/// Validates a complete `tools/list` descriptor for tri-provider Code Mode compliance.
#[cfg(any(test, feature = "test-support"))]
pub fn validate_codemode_tool_descriptor(descriptor: &Value, path: &str) -> Result<(), String> {
    let Some(obj) = descriptor.as_object() else {
        return Err(format!("{path}: tool descriptor must be an object"));
    };
    let name = obj.get("name").and_then(Value::as_str).unwrap_or_default();
    validate_mcp_tool_name(name).map_err(|err| format!("{path}: {err}"))?;
    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if description.is_empty() {
        return Err(format!("{path}: missing non-empty description"));
    }
    validate_tool_annotations(descriptor, path)?;
    let Some(input_schema) = obj.get("inputSchema") else {
        return Err(format!("{path}: missing inputSchema"));
    };
    validate_strict_input_schema(input_schema, &format!("{path}.inputSchema"))?;
    let Some(output_schema) = obj.get("outputSchema") else {
        return Err(format!("{path}: missing outputSchema"));
    };
    validate_codemode_output_schema(output_schema, &format!("{path}.outputSchema"))?;
    Ok(())
}

/// Enforces strict Code Mode meta-schema rules on an `outputSchema`.
#[cfg(any(test, feature = "test-support"))]
pub fn validate_codemode_output_schema(schema: &Value, path: &str) -> Result<(), String> {
    validate_codemode_output_node(schema, path, true, false)
}

/// Validates a JSON runtime instance against a JSON Schema subset used by MCP tools.
pub fn validate_value_against_schema(
    schema: &Value,
    instance: &Value,
    path: &str,
) -> Result<(), String> {
    let Some(schema_obj) = schema.as_object() else {
        return Err(format!("{path}: schema must be an object"));
    };
    reject_unsupported_schema_keywords(schema_obj, path)?;

    if let Some(expected_const) = schema_obj.get("const")
        && instance != expected_const
    {
        return Err(format!(
            "{path}: expected const {expected_const}, got {instance}"
        ));
    }

    if let Some(enum_vals) = schema_obj.get("enum").and_then(Value::as_array)
        && !enum_vals.iter().any(|candidate| candidate == instance)
    {
        return Err(format!(
            "{path}: value {instance} not in enum {enum_vals:?}"
        ));
    }

    if let Some(type_decl) = schema_obj.get("type") {
        let allowed_types = parse_declared_types(type_decl, path)?;
        let matches_type = allowed_types.iter().any(|ty| match *ty {
            "object" => instance.is_object(),
            "array" => instance.is_array(),
            "string" => instance.is_string(),
            "boolean" => instance.is_boolean(),
            "null" => instance.is_null(),
            "integer" => instance.is_i64() || instance.is_u64(),
            "number" => instance.is_number(),
            _ => false,
        });
        if !matches_type {
            return Err(format!(
                "{path}: expected type {allowed_types:?}, got {instance}"
            ));
        }
    }

    if let Some(s) = instance.as_str() {
        let char_len = s.chars().count() as u64;
        if let Some(min_len) = schema_obj.get("minLength").and_then(Value::as_u64)
            && char_len < min_len
        {
            return Err(format!("{path}: string shorter than minLength {min_len}"));
        }
        if let Some(max_len) = schema_obj.get("maxLength").and_then(Value::as_u64)
            && char_len > max_len
        {
            return Err(format!("{path}: string longer than maxLength {max_len}"));
        }
    }

    if let Some(num) = instance.as_f64() {
        if let Some(min_val) = schema_obj.get("minimum").and_then(Value::as_f64)
            && num < min_val
        {
            return Err(format!("{path}: number {instance} < minimum {min_val}"));
        }
        if let Some(max_val) = schema_obj.get("maximum").and_then(Value::as_f64)
            && num > max_val
        {
            return Err(format!("{path}: number {instance} > maximum {max_val}"));
        }
    }

    if let Some(arr) = instance.as_array() {
        if let Some(min_items) = schema_obj.get("minItems").and_then(Value::as_u64)
            && (arr.len() as u64) < min_items
        {
            return Err(format!("{path}: array shorter than minItems {min_items}"));
        }
        if let Some(max_items) = schema_obj.get("maxItems").and_then(Value::as_u64)
            && (arr.len() as u64) > max_items
        {
            return Err(format!("{path}: array longer than maxItems {max_items}"));
        }
        if let Some(item_schema) = schema_obj.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                validate_value_against_schema(item_schema, item, &format!("{path}[{idx}]"))?;
            }
        }
    }

    if let Some(obj) = instance.as_object() {
        if let Some(required) = schema_obj.get("required").and_then(Value::as_array) {
            for req in required.iter().filter_map(Value::as_str) {
                if !obj.contains_key(req) {
                    return Err(format!("{path}: missing required key '{req}'"));
                }
            }
        }
        let props = schema_obj.get("properties").and_then(Value::as_object);
        let additional_policy = schema_obj.get("additionalProperties");
        for (key, val) in obj {
            if let Some(prop_schema) = props.and_then(|p| p.get(key)) {
                validate_value_against_schema(prop_schema, val, &format!("{path}.{key}"))?;
            } else if additional_policy == Some(&Value::Bool(false)) {
                return Err(format!("{path}: unexpected additional property '{key}'"));
            } else if let Some(extra_schema) = additional_policy.filter(|v| v.is_object()) {
                validate_value_against_schema(extra_schema, val, &format!("{path}.{key}"))?;
            }
        }
    }

    Ok(())
}

/// Validates a dual-payload MCP `CallToolResult` (`structuredContent` + identical `content[0].text`) against `output_schema`.
#[cfg(any(test, feature = "test-support"))]
pub fn validate_dual_payload_tool_call_result(
    result: &Value,
    output_schema: &Value,
    path: &str,
) -> Result<(), String> {
    let Some(res_obj) = result.as_object() else {
        return Err(format!("{path}: tool call result must be an object"));
    };
    let Some(_is_error) = res_obj.get("isError").and_then(Value::as_bool) else {
        return Err(format!("{path}: missing boolean isError"));
    };
    let Some(structured) = res_obj.get("structuredContent") else {
        return Err(format!("{path}: missing structuredContent"));
    };
    if !structured.is_object() {
        return Err(format!("{path}.structuredContent: must be an object"));
    }
    let Some(content) = res_obj.get("content").and_then(Value::as_array) else {
        return Err(format!("{path}: missing content array"));
    };
    let Some(first_block) = content.first().and_then(Value::as_object) else {
        return Err(format!("{path}.content: must contain at least one block"));
    };
    if first_block.get("type").and_then(Value::as_str) != Some("text") {
        return Err(format!("{path}.content[0]: type must be 'text'"));
    }
    let Some(text) = first_block.get("text").and_then(Value::as_str) else {
        return Err(format!("{path}.content[0]: missing string text"));
    };
    let parsed_text: Value = serde_json::from_str(text)
        .map_err(|err| format!("{path}.content[0].text: invalid JSON: {err}"))?;
    if &parsed_text != structured {
        return Err(format!(
            "{path}: content[0].text JSON does not match structuredContent"
        ));
    }

    validate_codemode_output_schema(output_schema, &format!("{path}.outputSchema"))?;
    validate_value_against_schema(
        output_schema,
        structured,
        &format!("{path}.structuredContent"),
    )?;
    Ok(())
}

/// Validates a unified envelope `CallToolResult`, enforcing strict schema and bidirectional `isError` <-> `ok`/`error`/`data` correlation.
#[cfg(any(test, feature = "test-support"))]
pub fn validate_tool_call_result_envelope(
    result: &Value,
    output_schema: &Value,
    path: &str,
) -> Result<(), String> {
    validate_dual_payload_tool_call_result(result, output_schema, path)?;

    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{path}: missing boolean isError"))?;
    let structured = result
        .get("structuredContent")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{path}: structuredContent must be an object"))?;

    let schema_id = structured
        .get("schema")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if schema_id.is_empty() {
        return Err(format!(
            "{path}.structuredContent.schema: must be a non-empty string"
        ));
    }
    let Some(ok) = structured.get("ok").and_then(Value::as_bool) else {
        return Err(format!("{path}.structuredContent.ok: must be a boolean"));
    };
    if is_error == ok {
        return Err(format!(
            "{path}: mismatched correlation isError={is_error} with ok={ok}"
        ));
    }

    let error_val = structured
        .get("error")
        .ok_or_else(|| format!("{path}.structuredContent: missing error field"))?;
    let data_val = structured
        .get("data")
        .ok_or_else(|| format!("{path}.structuredContent: missing data field"))?;

    if ok {
        if !error_val.is_null() {
            return Err(format!(
                "{path}.structuredContent.error: must be null when ok=true"
            ));
        }
        if !data_val.is_object() {
            return Err(format!(
                "{path}.structuredContent.data: must be an object when ok=true"
            ));
        }
    } else {
        if !data_val.is_null() {
            return Err(format!(
                "{path}.structuredContent.data: must be null when ok=false"
            ));
        }
        let Some(err_obj) = error_val.as_object() else {
            return Err(format!(
                "{path}.structuredContent.error: must be an object when ok=false"
            ));
        };
        let code = err_obj
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let message = err_obj
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if code.is_empty() || message.is_empty() {
            return Err(format!(
                "{path}.structuredContent.error: code and message must be non-empty strings"
            ));
        }
    }

    Ok(())
}

fn make_object_schema_nullable(mut schema: Value) -> Value {
    if let Some(obj) = schema.as_object_mut() {
        match obj.get("type") {
            Some(Value::String(ty)) if ty == "object" => {
                obj.insert("type".to_string(), json!(["object", "null"]));
            }
            Some(Value::Array(types)) => {
                let has_object = types.iter().any(|v| v.as_str() == Some("object"));
                let has_null = types.iter().any(|v| v.as_str() == Some("null"));
                if has_object && !has_null {
                    let mut next = types.clone();
                    next.push(Value::String("null".to_string()));
                    obj.insert("type".to_string(), Value::Array(next));
                }
            }
            _ => {}
        }
    }
    schema
}

#[cfg(any(test, feature = "test-support"))]
fn require_bool_field(obj: &Map<String, Value>, key: &str, path: &str) -> Result<bool, String> {
    obj.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{path}.annotations.{key}: must be a boolean"))
}

fn parse_declared_types<'a>(type_decl: &'a Value, path: &str) -> Result<Vec<&'a str>, String> {
    let types = match type_decl {
        Value::String(s) => vec![s.as_str()],
        Value::Array(arr) => {
            if arr.is_empty() {
                return Err(format!("{path}: type array must not be empty"));
            }
            let mut out = Vec::with_capacity(arr.len());
            let mut seen = BTreeSet::new();
            for item in arr {
                let Some(s) = item.as_str() else {
                    return Err(format!("{path}: type array entries must be strings"));
                };
                if !seen.insert(s) {
                    return Err(format!("{path}: duplicate type '{s}'"));
                }
                out.push(s);
            }
            out
        }
        _ => return Err(format!("{path}: type must be a string or array of strings")),
    };
    for ty in &types {
        if !VALID_SCHEMA_TYPES.contains(ty) {
            return Err(format!("{path}: unsupported schema type '{ty}'"));
        }
    }
    Ok(types)
}

fn reject_unsupported_schema_keywords(obj: &Map<String, Value>, path: &str) -> Result<(), String> {
    for key in obj.keys() {
        if !SUPPORTED_SCHEMA_KEYWORDS.contains(&key.as_str()) {
            return Err(format!(
                "{path}: unsupported JSON Schema keyword '{key}' is rejected fail-closed"
            ));
        }
    }
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn is_optional_envelope_error_missing(
    is_top_level_error: bool,
    prop_key: &str,
    prop_schema: &Value,
) -> bool {
    is_top_level_error
        && prop_key == "missing"
        && *prop_schema == json!({ "type": "string", "minLength": 1 })
}

#[cfg(any(test, feature = "test-support"))]
fn validate_codemode_output_node(
    schema: &Value,
    path: &str,
    is_root: bool,
    is_top_level_error: bool,
) -> Result<(), String> {
    let Some(obj) = schema.as_object() else {
        return Err(format!("{path}: schema node must be an object"));
    };
    reject_unsupported_schema_keywords(obj, path)?;
    let Some(type_decl) = obj.get("type") else {
        return Err(format!("{path}: missing type declaration"));
    };
    let types = parse_declared_types(type_decl, path)?;
    if is_root && types != ["object"] {
        return Err(format!("{path}: root outputSchema type must be 'object'"));
    }

    if types.contains(&"object") {
        let Some(props) = obj.get("properties").and_then(Value::as_object) else {
            return Err(format!(
                "{path}: bare object schema without properties is forbidden"
            ));
        };
        if props.is_empty() {
            return Err(format!(
                "{path}: object schema properties must not be empty"
            ));
        }
        if obj.get("additionalProperties") != Some(&Value::Bool(false)) {
            return Err(format!(
                "{path}: object schema must declare additionalProperties: false"
            ));
        }
        let Some(required_arr) = obj.get("required").and_then(Value::as_array) else {
            return Err(format!("{path}: object schema must declare required array"));
        };
        let mut required_set = BTreeSet::new();
        for item in required_arr {
            let Some(req_key) = item.as_str() else {
                return Err(format!("{path}.required: entries must be strings"));
            };
            if !required_set.insert(req_key) {
                return Err(format!("{path}.required: duplicate key '{req_key}'"));
            }
            if !props.contains_key(req_key) {
                return Err(format!(
                    "{path}.required: key '{req_key}' is not declared in properties"
                ));
            }
        }
        for (prop_key, prop_schema) in props {
            if !required_set.contains(prop_key.as_str())
                && !is_optional_envelope_error_missing(is_top_level_error, prop_key, prop_schema)
            {
                return Err(format!(
                    "{path}: property '{prop_key}' is missing from required"
                ));
            }
        }
        for (prop_key, prop_schema) in props {
            validate_codemode_output_node(
                prop_schema,
                &format!("{path}.properties.{prop_key}"),
                false,
                is_root && prop_key == "error",
            )?;
        }
    }

    if types.contains(&"array") {
        let Some(items_schema) = obj.get("items") else {
            return Err(format!("{path}: array schema must declare items"));
        };
        validate_codemode_output_node(items_schema, &format!("{path}.items"), false, false)?;
    }

    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn validate_strict_input_node(schema: &Value, path: &str, is_root: bool) -> Result<(), String> {
    let Some(obj) = schema.as_object() else {
        return Err(format!("{path}: inputSchema node must be an object"));
    };
    reject_unsupported_schema_keywords(obj, path)?;
    let Some(type_decl) = obj.get("type") else {
        return Err(format!("{path}: missing type declaration"));
    };
    let types = parse_declared_types(type_decl, path)?;
    if is_root && types != ["object"] {
        return Err(format!("{path}: root inputSchema type must be 'object'"));
    }
    if types.contains(&"object") {
        if obj.get("additionalProperties") != Some(&Value::Bool(false)) {
            return Err(format!(
                "{path}: inputSchema object must declare additionalProperties: false"
            ));
        }
        let Some(props) = obj.get("properties").and_then(Value::as_object) else {
            return Err(format!(
                "{path}: inputSchema object must declare properties"
            ));
        };
        for (prop_key, prop_schema) in props {
            validate_strict_input_node(
                prop_schema,
                &format!("{path}.properties.{prop_key}"),
                false,
            )?;
        }
    }
    if types.contains(&"array") {
        let Some(items_schema) = obj.get("items") else {
            return Err(format!("{path}: array inputSchema must declare items"));
        };
        validate_strict_input_node(items_schema, &format!("{path}.items"), false)?;
    }
    Ok(())
}

pub const LEGACY_DOTTED_MCP_TOOLS: [&str; 14] = [
    "desk.snapshot",
    "desk.projects.list",
    "desk.sessions.list",
    "desk.bots.list",
    "desk.bots.estop",
    "desk.inbox.list",
    "desk.bots.memory.pack",
    "desk.bots.skills.list",
    "desk.session.work_items.list",
    "desk.session.work_items.upsert",
    "desk.session.work_items.transition",
    "desk.session.work.submit_result",
    "desk.session.work.ask_owner",
    "desk.session.work.request_send",
];

pub fn current_mcp_tool_name(tool: &str) -> Cow<'_, str> {
    if LEGACY_DOTTED_MCP_TOOLS.contains(&tool) {
        Cow::Owned(tool.replace('.', "_"))
    } else {
        Cow::Borrowed(tool)
    }
}

/// MCP tool name for listing work items attached to a session.
pub const MCP_TOOL_WORK_ITEMS_LIST: &str = "desk_session_work_items_list";
/// MCP tool name for creating or updating a session work item.
pub const MCP_TOOL_WORK_ITEMS_UPSERT: &str = "desk_session_work_items_upsert";
/// MCP tool name for transitioning a session work item's status with completion evidence.
pub const MCP_TOOL_WORK_ITEMS_TRANSITION: &str = "desk_session_work_items_transition";
/// Canonical MCP server name exposed to general session turns for session-scoped work items.
pub const SESSION_WORK_ITEMS_MCP_SERVER_NAME: &str = "afdesk_work_items";
/// Environment variable name carrying the per-turn bearer token for Codex without exposing it in argv.
pub const SESSION_WORK_ITEMS_TOKEN_ENV_VAR: &str = "AFDESK_WORK_ITEMS_TOKEN";
/// Closed set of work-item MCP tools exposed to session-scoped tokens.
pub const SESSION_WORK_ITEMS_MCP_TOOLS: [&str; 3] = [
    MCP_TOOL_WORK_ITEMS_LIST,
    MCP_TOOL_WORK_ITEMS_UPSERT,
    MCP_TOOL_WORK_ITEMS_TRANSITION,
];
pub const MCP_TOOL_WORK_SUBMIT_RESULT: &str = "desk_session_work_submit_result";
pub const MCP_TOOL_WORK_ASK_OWNER: &str = "desk_session_work_ask_owner";
pub const MCP_TOOL_WORK_REQUEST_SEND: &str = "desk_session_work_request_send";
pub const SESSION_WORK_TASK_MCP_TOOLS: [&str; 3] = [
    MCP_TOOL_WORK_SUBMIT_RESULT,
    MCP_TOOL_WORK_ASK_OWNER,
    MCP_TOOL_WORK_REQUEST_SEND,
];
pub const INLINE_REPORT_MCP_SERVER_NAME: &str = "afdesk_report";
pub const INLINE_REPORT_TOKEN_ENV_VAR: &str = "AFDESK_REPORT_TOKEN";
pub const INLINE_REPORT_MCP_FILE_PREFIX: &str = "afdesk-report-mcp";
pub const MCP_TOOL_RENDER_REPORT: &str = "render_report";
pub const INLINE_REPORT_MCP_TOOLS: [&str; 1] = [MCP_TOOL_RENDER_REPORT];
pub const SIDE_CHAT_DELIVER_MCP_SERVER_NAME: &str = "afdesk_side_chat";
pub const SIDE_CHAT_DELIVER_TOKEN_ENV_VAR: &str = "AFDESK_SIDE_CHAT_TOKEN";
pub const SIDE_CHAT_DELIVER_MCP_FILE_PREFIX: &str = "afdesk-side-chat-mcp";
pub const MCP_TOOL_DELIVER_TO_PARENT: &str = "deliver_to_parent";
pub const SIDE_CHAT_DELIVER_MCP_TOOLS: [&str; 1] = [MCP_TOOL_DELIVER_TO_PARENT];
pub const SIDE_CHAT_DELIVER_SCHEMA_ID: &str = "afdesk.side-chat-deliver/1";
pub const MCP_TOOL_PROPOSE_SCHEDULE: &str = "propose_schedule";
pub const PROPOSE_SCHEDULE_SCHEMA_ID: &str = "afdesk.propose-schedule/1";
pub const SECRET_REQUEST_MCP_SERVER_NAME: &str = "afdesk_secret";
pub const SECRET_REQUEST_TOKEN_ENV_VAR: &str = "AFDESK_SECRET_REQUEST_TOKEN";
pub const SECRET_REQUEST_MCP_FILE_PREFIX: &str = "afdesk-secret-request-mcp";
pub const MCP_TOOL_REQUEST_SECRET: &str = "request_secret";
pub const MCP_TOOL_MATERIALIZE_SECRET_REF: &str = "materialize_secret_ref";
pub const SECRET_REQUEST_MCP_TOOLS: [&str; 2] =
    [MCP_TOOL_REQUEST_SECRET, MCP_TOOL_MATERIALIZE_SECRET_REF];
pub const SECRET_REQUEST_SCHEMA_ID: &str = "afdesk.secret-request/1";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample_envelope_schema() -> Value {
        envelope_output_schema(
            "afdesk.sample/1",
            json!({
                "type": "object",
                "properties": {
                    "count": { "type": "integer", "minimum": 0 },
                    "items": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string", "minLength": 1 },
                                "note": { "type": ["string", "null"] },
                            },
                            "required": ["id", "note"],
                            "additionalProperties": false,
                        },
                    },
                },
                "required": ["count", "items"],
                "additionalProperties": false,
            }),
        )
    }

    #[test]
    fn unified_envelope_ok_and_err_results_validate_cleanly() {
        let schema = sample_envelope_schema();
        validate_codemode_output_schema(&schema, "sample").expect("valid outputSchema");

        let ok_res = ok_tool_call_result(
            "afdesk.sample/1",
            json!({
                "count": 1,
                "items": [{ "id": "i-1", "note": null }],
            }),
        );
        validate_tool_call_result_envelope(&ok_res, &schema, "ok_result")
            .expect("ok envelope must validate");

        let err_res = err_tool_call_result("afdesk.sample/1", "not_found", "item not found");
        assert!(
            err_res["structuredContent"]["error"]
                .as_object()
                .is_some_and(|err| !err.contains_key("missing")),
            "{err_res}"
        );
        validate_tool_call_result_envelope(&err_res, &schema, "err_result")
            .expect("error envelope must validate");

        let err_with_missing = err_tool_call_result_with_missing(
            "afdesk.sample/1",
            "unsupported_af_coding_provider",
            "unsupported",
            Some("attached"),
        );
        assert_eq!(
            err_with_missing["structuredContent"]["error"]["missing"],
            "attached"
        );
        validate_tool_call_result_envelope(&err_with_missing, &schema, "err_with_missing")
            .expect("error envelope with missing must validate");

        let mut null_missing = err_res.clone();
        null_missing["structuredContent"]["error"]["missing"] = Value::Null;
        null_missing["content"][0]["text"] =
            Value::String(null_missing["structuredContent"].to_string());
        assert!(
            validate_tool_call_result_envelope(&null_missing, &schema, "null_missing").is_err(),
            "missing: null must be rejected"
        );
    }

    #[test]
    fn meta_schema_validator_rejects_bare_object_missing_required_and_open_nested_object() {
        let bare = json!({
            "type": "object",
            "properties": {
                "data": { "type": "object" },
            },
            "required": ["data"],
            "additionalProperties": false,
        });
        assert!(validate_codemode_output_schema(&bare, "bare").is_err());

        let missing_req = json!({
            "type": "object",
            "properties": {
                "a": { "type": "string" },
                "b": { "type": "string" },
            },
            "required": ["a"],
            "additionalProperties": false,
        });
        assert!(validate_codemode_output_schema(&missing_req, "missing_req").is_err());

        let open_nested = json!({
            "type": "object",
            "properties": {
                "nested": {
                    "type": "object",
                    "properties": { "k": { "type": "string" } },
                    "required": ["k"],
                },
            },
            "required": ["nested"],
            "additionalProperties": false,
        });
        assert!(validate_codemode_output_schema(&open_nested, "open_nested").is_err());

        let nested_error_missing = envelope_output_schema(
            "afdesk.nested/1",
            json!({
                "type": "object",
                "properties": {
                    "error": {
                        "type": "object",
                        "properties": {
                            "code": { "type": "string", "minLength": 1 },
                            "missing": { "type": "string", "minLength": 1 },
                        },
                        "required": ["code"],
                        "additionalProperties": false,
                    }
                },
                "required": ["error"],
                "additionalProperties": false,
            }),
        );
        assert!(
            validate_codemode_output_schema(&nested_error_missing, "nested_error").is_err(),
            "nested data.error.missing must not be allowed as optional"
        );
    }

    #[test]
    fn envelope_validator_rejects_mismatched_correlation_and_missing_dual_payload() {
        let schema = sample_envelope_schema();

        let mut mismatch_ok =
            ok_tool_call_result("afdesk.sample/1", json!({ "count": 0, "items": [] }));
        mismatch_ok["isError"] = json!(true);
        assert!(validate_tool_call_result_envelope(&mismatch_ok, &schema, "mismatch_ok").is_err());

        let mut mismatch_err = err_tool_call_result("afdesk.sample/1", "denied", "forbidden");
        mismatch_err["isError"] = json!(false);
        assert!(
            validate_tool_call_result_envelope(&mismatch_err, &schema, "mismatch_err").is_err()
        );

        let missing_structured = json!({
            "content": [{ "type": "text", "text": "{}" }],
            "isError": true,
        });
        assert!(
            validate_tool_call_result_envelope(&missing_structured, &schema, "missing_sc").is_err()
        );

        let mut text_drift =
            ok_tool_call_result("afdesk.sample/1", json!({ "count": 0, "items": [] }));
        text_drift["content"][0]["text"] = json!("{\"different\":true}");
        assert!(validate_tool_call_result_envelope(&text_drift, &schema, "drift").is_err());
    }

    #[test]
    fn annotations_validator_rejects_missing_or_contradictory_hints() {
        let good = json!({ "annotations": ToolAnnotations::read_only().to_json() });
        validate_tool_annotations(&good, "good").expect("valid read_only");

        let missing = json!({});
        assert!(validate_tool_annotations(&missing, "missing").is_err());

        let contradictory = json!({
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": true,
                "idempotentHint": true,
                "openWorldHint": false,
            }
        });
        assert!(validate_tool_annotations(&contradictory, "contradictory").is_err());
    }

    #[test]
    fn unsupported_schema_keywords_fail_closed() {
        let unsupported_nodes = [
            json!({ "type": "string", "pattern": "^[a-z]+$" }),
            json!({ "type": "integer", "exclusiveMinimum": 0 }),
            json!({ "type": "integer", "exclusiveMaximum": 10 }),
            json!({ "type": "integer", "multipleOf": 2 }),
            json!({ "type": "array", "items": { "type": "string" }, "uniqueItems": true }),
            json!({ "type": "object", "properties": { "a": { "type": "string" } }, "required": ["a"], "additionalProperties": false, "patternProperties": { "^x_": { "type": "string" } } }),
            json!({ "$ref": "#/$defs/Item" }),
            json!({ "allOf": [{ "type": "string" }] }),
            json!({ "not": { "type": "null" } }),
            json!({ "oneOf": [{ "type": "string" }] }),
            json!({ "anyOf": [{ "type": "string" }] }),
        ];

        for (idx, bad_prop) in unsupported_nodes.iter().enumerate() {
            let output_schema = json!({
                "type": "object",
                "properties": { "field": bad_prop },
                "required": ["field"],
                "additionalProperties": false,
            });
            assert!(
                validate_codemode_output_schema(&output_schema, &format!("out_{idx}")).is_err(),
                "outputSchema case {idx} must fail closed: {bad_prop}"
            );
            assert!(
                validate_strict_input_schema(&output_schema, &format!("in_{idx}")).is_err(),
                "inputSchema case {idx} must fail closed: {bad_prop}"
            );
            assert!(
                validate_value_against_schema(
                    &output_schema,
                    &json!({ "field": "val" }),
                    &format!("val_{idx}")
                )
                .is_err(),
                "value validation case {idx} must fail closed: {bad_prop}"
            );
        }
    }
}
