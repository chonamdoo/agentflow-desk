use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value, json};

const MAX_SCHEMA_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaValidationIssue {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSchemaValidationError {
    pub issues: Vec<SchemaValidationIssue>,
}

impl fmt::Display for ToolSchemaValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for issue in &self.issues {
            if !first {
                f.write_str("; ")?;
            }
            first = false;
            write!(f, "{}: {}", issue.path, issue.reason)?;
        }
        Ok(())
    }
}

impl std::error::Error for ToolSchemaValidationError {}

pub fn validate_args(args: &Value, input_schema: &Value) -> Result<(), ToolSchemaValidationError> {
    let mut issues = Vec::new();
    validate_node(args, input_schema, "$", 0, &mut issues);
    if issues.is_empty() {
        Ok(())
    } else {
        Err(ToolSchemaValidationError { issues })
    }
}

pub fn computer_click_input_schema() -> Value {
    json!({
        "type": "object",
        "required": ["bundleId"],
        "properties": {
            "bundleId": { "type": "string", "minLength": 1 },
            "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
            "refId": { "type": "string", "minLength": 1 },
            "x": { "type": "number" },
            "y": { "type": "number" },
            "button": { "type": "string", "enum": ["left", "right"] },
            "doubleClick": { "type": "boolean" },
            "backgroundButton": { "type": "string", "minLength": 1, "maxLength": 256 },
            "restorePreviousApp": { "type": "boolean" }
        },
        "additionalProperties": false
    })
}

pub fn builtin_tool_input_schema(tool_name: &str) -> Option<Value> {
    match tool_name {
        "get_qa_request" => Some(json!({
            "type": "object",
            "required": ["requestId"],
            "properties": {
                "requestId": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        })),
        "list_bots" | "list_registered_projects" => Some(json!({
            "type": "object"
        })),
        "inspect_project_status" => Some(json!({
            "type": "object",
            "required": ["projectId"],
            "properties": {
                "projectId": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        })),
        "read_project_file" => Some(json!({
            "type": "object",
            "required": ["path"],
            "properties": {
                "projectId": { "type": "string", "minLength": 1 },
                "path": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        })),
        "computer_list_apps" => Some(json!({
            "type": "object",
            "additionalProperties": false
        })),
        "computer_list_windows" => Some(json!({
            "type": "object",
            "properties": {
                "bundleId": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        })),
        "computer_get_app_state" => Some(json!({
            "type": "object",
            "required": ["bundleId"],
            "properties": {
                "bundleId": { "type": "string", "minLength": 1 },
                "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                "maxDepth": { "type": "integer", "minimum": 1, "maximum": 32 },
                "includeScreenshot": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        "computer_click" => Some(computer_click_input_schema()),
        "computer_set_value" => Some(json!({
            "type": "object",
            "required": ["bundleId", "refId", "value"],
            "properties": {
                "bundleId": { "type": "string", "minLength": 1 },
                "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                "refId": { "type": "string", "minLength": 1 },
                "value": { "type": "string" }
            },
            "additionalProperties": false
        })),
        "computer_type_text" => Some(json!({
            "type": "object",
            "required": ["bundleId", "text"],
            "properties": {
                "bundleId": { "type": "string", "minLength": 1 },
                "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                "text": { "type": "string", "minLength": 1, "maxLength": 4096 },
                "restorePreviousApp": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        "computer_press_key" => Some(json!({
            "type": "object",
            "required": ["bundleId", "key"],
            "properties": {
                "bundleId": { "type": "string", "minLength": 1 },
                "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                "key": { "type": "string", "minLength": 1 },
                "modifiers": {
                    "type": "array",
                    "items": { "type": "string", "minLength": 1 },
                    "maxItems": 6
                },
                "allowSystemShortcut": { "type": "boolean" },
                "restorePreviousApp": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        "computer_scroll" => Some(json!({
            "type": "object",
            "required": ["bundleId", "deltaX", "deltaY"],
            "properties": {
                "bundleId": { "type": "string", "minLength": 1 },
                "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                "refId": { "type": "string", "minLength": 1 },
                "x": { "type": "number" },
                "y": { "type": "number" },
                "deltaX": { "type": "number" },
                "deltaY": { "type": "number" },
                "restorePreviousApp": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        "computer_activate_app" | "computer_launch_app" => Some(json!({
            "type": "object",
            "required": ["bundleId"],
            "properties": {
                "bundleId": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        })),
        _ => None,
    }
}

fn push_issue(issues: &mut Vec<SchemaValidationIssue>, path: &str, reason: impl Into<String>) {
    issues.push(SchemaValidationIssue {
        path: path.to_string(),
        reason: reason.into(),
    });
}

fn child_property_path(parent: &str, key: &str) -> String {
    format!("{parent}.{key}")
}

fn child_index_path(parent: &str, index: usize) -> String {
    format!("{parent}[{index}]")
}

fn value_type_name(val: &Value) -> &'static str {
    match val {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if is_json_integer(n) => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn is_json_integer(n: &Number) -> bool {
    if n.is_i64() || n.is_u64() {
        return true;
    }
    n.as_f64()
        .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
}

fn matches_type_name(val: &Value, expected: &str) -> Result<bool, String> {
    match expected {
        "object" => Ok(val.is_object()),
        "string" => Ok(val.is_string()),
        "integer" => Ok(matches!(val, Value::Number(n) if is_json_integer(n))),
        "number" => Ok(val.is_number()),
        "boolean" => Ok(val.is_boolean()),
        "array" => Ok(val.is_array()),
        "null" => Ok(val.is_null()),
        other => Err(format!("unsupported schema type '{other}'")),
    }
}

fn compare_json_numbers(a: &Number, b: &Number) -> Option<Ordering> {
    if let (Some(ai), Some(bi)) = (a.as_i64(), b.as_i64()) {
        return Some(ai.cmp(&bi));
    }
    if let (Some(au), Some(bu)) = (a.as_u64(), b.as_u64()) {
        return Some(au.cmp(&bu));
    }
    if let (Some(ai), Some(bu)) = (a.as_i64(), b.as_u64()) {
        return Some(i128::from(ai).cmp(&i128::from(bu)));
    }
    if let (Some(au), Some(bi)) = (a.as_u64(), b.as_i64()) {
        return Some(i128::from(au).cmp(&i128::from(bi)));
    }
    a.as_f64()?.partial_cmp(&b.as_f64()?)
}

fn json_values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => compare_json_numbers(x, y) == Some(Ordering::Equal),
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(xs), Value::Array(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys.iter())
                    .all(|(x, y)| json_values_equal(x, y))
        }
        (Value::Object(xm), Value::Object(ym)) => {
            xm.len() == ym.len()
                && xm
                    .iter()
                    .all(|(k, xv)| ym.get(k).is_some_and(|yv| json_values_equal(xv, yv)))
        }
        _ => false,
    }
}

fn parse_non_negative_usize(val: &Value, keyword: &str) -> Result<usize, String> {
    let Some(n) = val.as_u64() else {
        return Err(format!(
            "schema keyword '{keyword}' must be a non-negative integer"
        ));
    };
    usize::try_from(n).map_err(|_| format!("schema keyword '{keyword}' exceeds platform size"))
}

fn validate_type(
    val: &Value,
    type_schema: &Value,
    path: &str,
    issues: &mut Vec<SchemaValidationIssue>,
) -> bool {
    match type_schema {
        Value::String(expected) => match matches_type_name(val, expected) {
            Ok(true) => true,
            Ok(false) => {
                push_issue(
                    issues,
                    path,
                    format!("expected type {expected}, got {}", value_type_name(val)),
                );
                false
            }
            Err(err) => {
                push_issue(issues, path, err);
                false
            }
        },
        Value::Array(allowed) if !allowed.is_empty() => {
            let mut names = Vec::with_capacity(allowed.len());
            for item in allowed {
                let Some(name) = item.as_str() else {
                    push_issue(
                        issues,
                        path,
                        "schema keyword 'type' array must contain strings",
                    );
                    return false;
                };
                match matches_type_name(val, name) {
                    Ok(true) => return true,
                    Ok(false) => names.push(name),
                    Err(err) => {
                        push_issue(issues, path, err);
                        return false;
                    }
                }
            }
            push_issue(
                issues,
                path,
                format!(
                    "expected type in [{}], got {}",
                    names.join(", "),
                    value_type_name(val)
                ),
            );
            false
        }
        _ => {
            push_issue(
                issues,
                path,
                "schema keyword 'type' must be a string or non-empty string array",
            );
            false
        }
    }
}

fn validate_enum(
    val: &Value,
    enum_schema: &Value,
    path: &str,
    issues: &mut Vec<SchemaValidationIssue>,
) {
    let Some(variants) = enum_schema.as_array() else {
        push_issue(issues, path, "schema keyword 'enum' must be an array");
        return;
    };
    if !variants
        .iter()
        .any(|allowed| json_values_equal(val, allowed))
    {
        push_issue(issues, path, "value is not one of the allowed enum values");
    }
}

fn validate_string_bounds(
    s: &str,
    schema: &Map<String, Value>,
    path: &str,
    issues: &mut Vec<SchemaValidationIssue>,
) {
    let char_len = s.chars().count();
    if let Some(min_val) = schema.get("minLength") {
        match parse_non_negative_usize(min_val, "minLength") {
            Ok(min_len) => {
                if char_len < min_len {
                    push_issue(
                        issues,
                        path,
                        format!("string length {char_len} is less than minLength {min_len}"),
                    );
                }
            }
            Err(err) => push_issue(issues, path, err),
        }
    }
    if let Some(max_val) = schema.get("maxLength") {
        match parse_non_negative_usize(max_val, "maxLength") {
            Ok(max_len) => {
                if char_len > max_len {
                    push_issue(
                        issues,
                        path,
                        format!("string length {char_len} exceeds maxLength {max_len}"),
                    );
                }
            }
            Err(err) => push_issue(issues, path, err),
        }
    }
}

fn validate_number_bounds(
    n: &Number,
    schema: &Map<String, Value>,
    path: &str,
    issues: &mut Vec<SchemaValidationIssue>,
) {
    if let Some(min_val) = schema.get("minimum") {
        let Some(min_num) = min_val.as_number() else {
            push_issue(issues, path, "schema keyword 'minimum' must be a number");
            return;
        };
        if compare_json_numbers(n, min_num) == Some(Ordering::Less) {
            push_issue(
                issues,
                path,
                format!("value {n} is less than minimum {min_num}"),
            );
        }
    }
    if let Some(max_val) = schema.get("maximum") {
        let Some(max_num) = max_val.as_number() else {
            push_issue(issues, path, "schema keyword 'maximum' must be a number");
            return;
        };
        if compare_json_numbers(n, max_num) == Some(Ordering::Greater) {
            push_issue(issues, path, format!("value {n} exceeds maximum {max_num}"));
        }
    }
    if let Some(ex_min_val) = schema.get("exclusiveMinimum") {
        if let Some(ex_min_num) = ex_min_val.as_number() {
            if matches!(
                compare_json_numbers(n, ex_min_num),
                Some(Ordering::Less | Ordering::Equal)
            ) {
                push_issue(
                    issues,
                    path,
                    format!("value {n} must be greater than exclusiveMinimum {ex_min_num}"),
                );
            }
        } else if let Some(flag) = ex_min_val.as_bool() {
            if flag
                && let Some(min_num) = schema.get("minimum").and_then(Value::as_number)
                && compare_json_numbers(n, min_num) == Some(Ordering::Equal)
            {
                push_issue(
                    issues,
                    path,
                    format!("value {n} must be greater than exclusiveMinimum {min_num}"),
                );
            }
        } else {
            push_issue(
                issues,
                path,
                "schema keyword 'exclusiveMinimum' must be a number or boolean",
            );
        }
    }
    if let Some(ex_max_val) = schema.get("exclusiveMaximum") {
        if let Some(ex_max_num) = ex_max_val.as_number() {
            if matches!(
                compare_json_numbers(n, ex_max_num),
                Some(Ordering::Greater | Ordering::Equal)
            ) {
                push_issue(
                    issues,
                    path,
                    format!("value {n} must be less than exclusiveMaximum {ex_max_num}"),
                );
            }
        } else if let Some(flag) = ex_max_val.as_bool() {
            if flag
                && let Some(max_num) = schema.get("maximum").and_then(Value::as_number)
                && compare_json_numbers(n, max_num) == Some(Ordering::Equal)
            {
                push_issue(
                    issues,
                    path,
                    format!("value {n} must be less than exclusiveMaximum {max_num}"),
                );
            }
        } else {
            push_issue(
                issues,
                path,
                "schema keyword 'exclusiveMaximum' must be a number or boolean",
            );
        }
    }
}

fn validate_array_constraints(
    arr: &[Value],
    schema: &Map<String, Value>,
    path: &str,
    depth: usize,
    issues: &mut Vec<SchemaValidationIssue>,
) {
    if let Some(min_val) = schema.get("minItems") {
        match parse_non_negative_usize(min_val, "minItems") {
            Ok(min_items) => {
                if arr.len() < min_items {
                    push_issue(
                        issues,
                        path,
                        format!(
                            "array length {} is less than minItems {min_items}",
                            arr.len()
                        ),
                    );
                }
            }
            Err(err) => push_issue(issues, path, err),
        }
    }
    if let Some(max_val) = schema.get("maxItems") {
        match parse_non_negative_usize(max_val, "maxItems") {
            Ok(max_items) => {
                if arr.len() > max_items {
                    push_issue(
                        issues,
                        path,
                        format!("array length {} exceeds maxItems {max_items}", arr.len()),
                    );
                }
            }
            Err(err) => push_issue(issues, path, err),
        }
    }
    if let Some(items_schema) = schema.get("items") {
        match items_schema {
            Value::Object(_) | Value::Bool(_) => {
                for (index, item) in arr.iter().enumerate() {
                    let item_path = child_index_path(path, index);
                    validate_node(item, items_schema, &item_path, depth + 1, issues);
                }
            }
            Value::Array(tuple_schemas) => {
                for (index, (item, item_schema)) in arr.iter().zip(tuple_schemas.iter()).enumerate()
                {
                    let item_path = child_index_path(path, index);
                    validate_node(item, item_schema, &item_path, depth + 1, issues);
                }
            }
            _ => push_issue(
                issues,
                path,
                "schema keyword 'items' must be a schema object, boolean, or array",
            ),
        }
    }
}

fn validate_object_constraints(
    obj: &Map<String, Value>,
    schema: &Map<String, Value>,
    path: &str,
    depth: usize,
    issues: &mut Vec<SchemaValidationIssue>,
) {
    if let Some(required_val) = schema.get("required") {
        let Some(required_list) = required_val.as_array() else {
            push_issue(issues, path, "schema keyword 'required' must be an array");
            return;
        };
        for req_item in required_list {
            let Some(req_key) = req_item.as_str() else {
                push_issue(
                    issues,
                    path,
                    "schema keyword 'required' entries must be strings",
                );
                continue;
            };
            if !obj.contains_key(req_key) {
                let prop_path = child_property_path(path, req_key);
                push_issue(issues, &prop_path, "missing required property");
            }
        }
    }

    let properties = match schema.get("properties") {
        Some(Value::Object(map)) => Some(map),
        Some(_) => {
            push_issue(
                issues,
                path,
                "schema keyword 'properties' must be an object",
            );
            return;
        }
        None => None,
    };

    let additional = schema.get("additionalProperties");

    for (key, val) in obj {
        let prop_path = child_property_path(path, key);
        if let Some(prop_schema) = properties.and_then(|props| props.get(key)) {
            validate_node(val, prop_schema, &prop_path, depth + 1, issues);
            continue;
        }
        if let Some(add_schema) = additional {
            match add_schema {
                Value::Bool(true) => {}
                Value::Bool(false) => {
                    push_issue(issues, &prop_path, "additional property is not allowed");
                }
                Value::Object(_) => {
                    validate_node(val, add_schema, &prop_path, depth + 1, issues);
                }
                _ => push_issue(
                    issues,
                    &prop_path,
                    "schema keyword 'additionalProperties' must be a boolean or schema object",
                ),
            }
        }
    }
}

fn validate_node(
    val: &Value,
    schema: &Value,
    path: &str,
    depth: usize,
    issues: &mut Vec<SchemaValidationIssue>,
) {
    if depth > MAX_SCHEMA_DEPTH {
        push_issue(issues, path, "maximum schema validation depth exceeded");
        return;
    }
    match schema {
        Value::Bool(true) => {}
        Value::Bool(false) => {
            push_issue(issues, path, "value is forbidden by schema");
        }
        Value::Object(schema_obj) => {
            if let Some(type_schema) = schema_obj.get("type")
                && !validate_type(val, type_schema, path, issues)
            {
                return;
            }
            if let Some(enum_schema) = schema_obj.get("enum") {
                validate_enum(val, enum_schema, path, issues);
            }
            match val {
                Value::String(s) => validate_string_bounds(s, schema_obj, path, issues),
                Value::Number(n) => validate_number_bounds(n, schema_obj, path, issues),
                Value::Array(arr) => {
                    validate_array_constraints(arr, schema_obj, path, depth, issues);
                }
                Value::Object(obj) => {
                    validate_object_constraints(obj, schema_obj, path, depth, issues);
                }
                Value::Null | Value::Bool(_) => {}
            }
        }
        _ => push_issue(issues, path, "schema must be a JSON object or boolean"),
    }
}
