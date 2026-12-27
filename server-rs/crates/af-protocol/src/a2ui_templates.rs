use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::a2ui_express::{
    A2UI_MAX_COMPONENTS, A2UI_MAX_IDENTIFIER_LEN, A2UiCompileOptions, A2UiExpressError,
    A2UiRejectionCode, A2UiReplayMode, compile_a2ui_express, is_forbidden_trust_field_key,
    validate_wire_messages,
};

pub const A2UI_TEMPLATE_MAX_UNVERIFIED_TEXT_CHARS: usize = 4_000;

const VALIDATION_MAX_SOURCE_BYTES: usize = 512 * 1024;
const VALIDATION_MAX_STRING_LEN: usize = 256 * 1024;
const VALIDATION_MAX_COMPONENTS: usize = 2_048;
const VALIDATION_MAX_STATEMENTS: usize = 4_096;
const VALIDATION_MAX_DATA_ENTRIES: usize = 2_048;
const VALIDATION_MAX_EVAL_STEPS: usize = 65_536;
const VALIDATION_MAX_GRAPH_VISITS: usize = 32_768;
const VALIDATION_MAX_EVALUATED_BYTES: usize = 16 * 1024 * 1024;
const VALIDATION_MAX_BRANCH_COMBINATIONS: usize = 4_096;

const CONTAINER_PATHS: [&[&str]; 4] = [&["content", "payload"], &["content"], &["payload"], &[]];

const PREVIEW_CONTAINER_PATHS: [&[&str]; 8] = [
    &["content", "payload", "preview"],
    &["content", "preview"],
    &["payload", "preview"],
    &["preview"],
    &["content", "payload"],
    &["content"],
    &["payload"],
    &[],
];

const CONFLICTING_BODY_KEY_GROUPS: [&[&str]; 5] = [
    &["fields"],
    &["toggles", "items", "options"],
    &["progressItems", "progress", "items"],
    &["columns", "tableHeaders"],
    &["rows", "tableRows"],
];

pub fn has_forbidden_trust_field_key_in_value(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(has_forbidden_trust_field_key_in_value),
        Value::Object(map) => map.iter().any(|(key, val)| {
            is_forbidden_trust_field_key(key) || has_forbidden_trust_field_key_in_value(val)
        }),
        _ => false,
    }
}

pub fn has_conflicting_non_empty_body_containers(body: &Value) -> bool {
    for key_group in CONFLICTING_BODY_KEY_GROUPS {
        let mut first: Option<&Value> = None;
        for path in CONTAINER_PATHS {
            let mut cur = body;
            let mut found = true;
            for segment in path {
                if let Some(next) = cur.as_object().and_then(|m| m.get(*segment)) {
                    cur = next;
                } else {
                    found = false;
                    break;
                }
            }
            if !found {
                continue;
            }
            let Some(map) = cur.as_object() else {
                continue;
            };
            for key in key_group {
                if let Some(val) = map.get(*key)
                    && val.as_array().is_some_and(|arr| !arr.is_empty())
                {
                    if let Some(prev) = first {
                        if prev != val {
                            return true;
                        }
                    } else {
                        first = Some(val);
                    }
                }
            }
        }
    }
    false
}

fn is_budget_or_size_limit(code: A2UiRejectionCode) -> bool {
    matches!(
        code,
        A2UiRejectionCode::SizeLimitExceeded | A2UiRejectionCode::WorkBudgetExceeded
    )
}

fn is_unsafe_object_key(key: &str) -> bool {
    matches!(key, "__proto__" | "constructor" | "prototype")
}

fn allocate_fallback_id(
    prefix: &str,
    start: usize,
    explicit_ids: &HashSet<String>,
    seen_ids: &HashSet<String>,
) -> String {
    let mut seq = start;
    loop {
        let candidate = format!("{prefix}{seq}");
        if !explicit_ids.contains(&candidate) && !seen_ids.contains(&candidate) {
            return candidate;
        }
        seq = seq.saturating_add(1);
    }
}

fn is_safe_wire_component_id(id: &str) -> bool {
    if id.is_empty() || id.len() > A2UI_MAX_IDENTIFIER_LEN {
        return false;
    }
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '-'))
}

fn express_string(value: &str) -> String {
    Value::String(value.to_owned())
        .to_string()
        .replace('<', "\\u003c")
}

fn cap_unverified_text(text: String) -> String {
    match text
        .char_indices()
        .nth(A2UI_TEMPLATE_MAX_UNVERIFIED_TEXT_CHARS)
    {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

fn non_empty_str<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn container_with_non_empty_array<'a>(
    block: &'a Value,
    keys: &[&str],
) -> Option<(&'a Map<String, Value>, &'a Vec<Value>)> {
    CONTAINER_PATHS.iter().find_map(|path| {
        let mut cur = block;
        for segment in *path {
            cur = cur.as_object()?.get(*segment)?;
        }
        let map = cur.as_object()?;
        for key in keys {
            if let Some(arr) = map.get(*key).and_then(Value::as_array)
                && !arr.is_empty()
            {
                return Some((map, arr));
            }
        }
        None
    })
}

fn container_str<'a>(
    block: &'a Value,
    container: &'a Map<String, Value>,
    key: &str,
) -> Option<&'a str> {
    block
        .as_object()
        .and_then(|root| non_empty_str(root, key))
        .or_else(|| non_empty_str(container, key))
}

fn object_at_path<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Map<String, Value>> {
    let mut cur = value;
    for segment in path {
        cur = cur.as_object()?.get(*segment)?;
    }
    cur.as_object()
}

fn resolve_unique_non_empty_str<'a>(
    block: &'a Value,
    paths: &[&[&str]],
    keys: &[&str],
    field_name: &str,
) -> Result<Option<&'a str>, A2UiExpressError> {
    let mut found: Option<&'a str> = None;
    for path in paths {
        let Some(map) = object_at_path(block, path) else {
            continue;
        };
        for key in keys {
            if let Some(val) = non_empty_str(map, key) {
                if let Some(prev) = found {
                    if prev != val {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidProps,
                            format!("conflicting {field_name} values across aliases or containers"),
                        ));
                    }
                } else {
                    found = Some(val);
                }
            }
        }
    }
    Ok(found)
}

fn resolve_unique_bool(
    block: &Value,
    paths: &[&[&str]],
    keys: &[&str],
    field_name: &str,
) -> Result<Option<bool>, A2UiExpressError> {
    let mut found: Option<bool> = None;
    for path in paths {
        let Some(map) = object_at_path(block, path) else {
            continue;
        };
        for key in keys {
            if let Some(val) = map.get(*key).and_then(Value::as_bool) {
                if let Some(prev) = found {
                    if prev != val {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidProps,
                            format!("conflicting {field_name} flags across aliases or containers"),
                        ));
                    }
                } else {
                    found = Some(val);
                }
            }
        }
    }
    Ok(found)
}

fn validate_empty_block_chrome(
    surface_id: &str,
    block: &Value,
    include_submit: bool,
) -> Result<(), A2UiExpressError> {
    let title = resolve_unique_non_empty_str(block, &CONTAINER_PATHS, &["title"], "title")?;
    let subtitle = resolve_unique_non_empty_str(
        block,
        &CONTAINER_PATHS,
        &["subtitle", "description"],
        "subtitle",
    )?;
    let submit_label = if include_submit {
        resolve_unique_non_empty_str(block, &CONTAINER_PATHS, &["submitLabel"], "submitLabel")?
    } else {
        None
    };

    if title.is_none() && subtitle.is_none() && submit_label.is_none() {
        return Ok(());
    }

    let mut data_lines = Vec::new();
    let mut col_children = Vec::new();
    let mut declarations = Vec::new();
    let mut max_literal_bytes = 0usize;

    if let Some(t) = title {
        max_literal_bytes = max_literal_bytes.max(t.len());
        data_lines.push(format!("$/title = {}", express_string(t)));
        col_children.push("af_empty_title".to_string());
        declarations.push("af_empty_title = Text($/title)".to_string());
    }
    if let Some(sub) = subtitle {
        max_literal_bytes = max_literal_bytes.max(sub.len());
        data_lines.push(format!("$/subtitle = {}", express_string(sub)));
        col_children.push("af_empty_subtitle".to_string());
        declarations.push("af_empty_subtitle = Text($/subtitle)".to_string());
    }
    if let Some(submit) = submit_label {
        max_literal_bytes = max_literal_bytes.max(submit.len());
        col_children.push("af_empty_submit".to_string());
        declarations.push(format!(
            "af_empty_submit = Button({}, action=Event(\"form.submit\"))",
            express_string(submit)
        ));
    }

    let source = if data_lines.is_empty() {
        format!(
            "<a2ui>\nroot = Card(af_empty_col)\naf_empty_col = Column([{}])\n{}\n</a2ui>",
            col_children.join(", "),
            declarations.join("\n")
        )
    } else {
        format!(
            "<a2ui>\n{}\nroot = Card(af_empty_col)\naf_empty_col = Column([{}])\n{}\n</a2ui>",
            data_lines.join("\n"),
            col_children.join(", "),
            declarations.join("\n")
        )
    };
    let generated = GeneratedSurfaceSource {
        source,
        component_count: 2usize.saturating_add(declarations.len()),
        data_entry_count: data_lines.len().max(col_children.len()),
        max_literal_bytes,
    };
    let options = A2UiCompileOptions::for_untrusted_model(surface_id);
    validate_full_surface_only(&generated, &options)
}

struct GeneratedSurfaceSource {
    source: String,
    component_count: usize,
    data_entry_count: usize,
    max_literal_bytes: usize,
}

fn validation_only_options(
    base: &A2UiCompileOptions,
    surface: &GeneratedSurfaceSource,
) -> A2UiCompileOptions {
    let mut opts = base.clone();
    opts.input_limits.max_source_bytes = opts
        .input_limits
        .max_source_bytes
        .max(surface.source.len().saturating_add(64))
        .min(VALIDATION_MAX_SOURCE_BYTES);
    opts.input_limits.max_string_len = opts
        .input_limits
        .max_string_len
        .max(surface.max_literal_bytes)
        .min(VALIDATION_MAX_STRING_LEN);
    let needed_components = surface.component_count.saturating_add(8);
    opts.input_limits.max_components = opts
        .input_limits
        .max_components
        .max(needed_components)
        .min(VALIDATION_MAX_COMPONENTS);
    let needed_statements = needed_components
        .saturating_add(surface.data_entry_count)
        .saturating_add(16);
    opts.input_limits.max_statements = opts
        .input_limits
        .max_statements
        .max(needed_statements)
        .min(VALIDATION_MAX_STATEMENTS);
    let needed_data = surface
        .data_entry_count
        .max(needed_components)
        .saturating_add(16);
    opts.input_limits.max_data_entries = opts
        .input_limits
        .max_data_entries
        .max(needed_data)
        .min(VALIDATION_MAX_DATA_ENTRIES);
    let needed_steps = needed_components.saturating_mul(16).saturating_add(1_024);
    opts.work_limits.max_eval_steps = opts
        .work_limits
        .max_eval_steps
        .max(needed_steps)
        .min(VALIDATION_MAX_EVAL_STEPS);
    let needed_visits = needed_components.saturating_mul(8).saturating_add(512);
    opts.work_limits.max_graph_visits = opts
        .work_limits
        .max_graph_visits
        .max(needed_visits)
        .min(VALIDATION_MAX_GRAPH_VISITS);
    let needed_eval_bytes = surface
        .source
        .len()
        .saturating_mul(needed_components.saturating_add(16))
        .saturating_mul(2);
    opts.work_limits.max_evaluated_bytes = opts
        .work_limits
        .max_evaluated_bytes
        .max(needed_eval_bytes)
        .min(VALIDATION_MAX_EVALUATED_BYTES);
    let needed_leaves = needed_components.saturating_mul(4);
    opts.work_limits.max_branch_combinations = opts
        .work_limits
        .max_branch_combinations
        .max(needed_leaves)
        .min(VALIDATION_MAX_BRANCH_COMBINATIONS);
    opts
}

fn validate_full_surface_only(
    surface: &GeneratedSurfaceSource,
    base_options: &A2UiCompileOptions,
) -> Result<(), A2UiExpressError> {
    let val_options = validation_only_options(base_options, surface);
    let compiled = compile_a2ui_express(&surface.source, &val_options)?;
    validate_wire_messages(
        &compiled.to_wire_json_messages(),
        &val_options,
        A2UiReplayMode::Live,
    )?;
    Ok(())
}

fn finalize_compiled_surface(
    source: &str,
    options: &A2UiCompileOptions,
    aliases: &HashMap<String, String>,
) -> Result<Value, A2UiExpressError> {
    let mut compiled = compile_a2ui_express(source, options)?;
    let Some(payload) = compiled
        .wire_messages
        .first_mut()
        .and_then(|msg| msg.create_surface.as_mut())
    else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "compiled Express surface missing createSurface message",
        ));
    };
    if !aliases.is_empty() {
        for node in &mut payload.components {
            for key in std::iter::once(&mut node.id)
                .chain(node.child.iter_mut())
                .chain(&mut node.children)
            {
                if let Some(original) = aliases.get(key) {
                    key.clone_from(original);
                }
            }
        }
    }
    let checked = validate_wire_messages(
        &compiled.to_wire_json_messages(),
        options,
        A2UiReplayMode::Live,
    )?;
    let Some(initial) = checked
        .surface
        .wire_messages
        .first()
        .and_then(|msg| msg.create_surface.as_ref())
    else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "validated surface missing createSurface payload",
        ));
    };
    serde_json::to_value(initial).map_err(|err| {
        A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            format!("failed to serialize compiled surface: {err}"),
        )
    })
}

fn compile_or_validate_full_surface(
    surface: &GeneratedSurfaceSource,
    base_options: &A2UiCompileOptions,
    aliases: &HashMap<String, String>,
    emit_surface: bool,
) -> Result<Option<Value>, A2UiExpressError> {
    if !emit_surface {
        validate_full_surface_only(surface, base_options)?;
        return Ok(None);
    }
    match finalize_compiled_surface(&surface.source, base_options, aliases) {
        Ok(compiled) => Ok(Some(compiled)),
        Err(err) if is_budget_or_size_limit(err.code) => {
            validate_full_surface_only(surface, base_options)?;
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

fn field_default_string(field: &Map<String, Value>) -> String {
    match field.get("value").or_else(|| field.get("defaultValue")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn field_default_bool(field: &Map<String, Value>) -> bool {
    field
        .get("checked")
        .or_else(|| field.get("value"))
        .or_else(|| field.get("defaultValue"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn is_checkbox_field(field: &Map<String, Value>) -> bool {
    field.get("type").and_then(Value::as_str).is_some_and(|t| {
        matches!(
            t.trim().to_ascii_lowercase().as_str(),
            "checkbox" | "boolean"
        )
    })
}

fn build_form_field_express(
    index: usize,
    field: &Map<String, Value>,
    field_id: &str,
    max_literal_bytes: &mut usize,
) -> (String, String) {
    let label = non_empty_str(field, "label").unwrap_or(field_id);
    *max_literal_bytes = (*max_literal_bytes).max(label.len()).max(field_id.len());
    let comp_var = format!("af_field_{index}");
    let data_key = format!("field{index}");
    if is_checkbox_field(field) {
        let checked = field_default_bool(field);
        (
            format!("$/fields/{data_key} = {checked}"),
            format!(
                "{comp_var} = CheckBox({}, $/fields/{data_key}, name={})",
                express_string(label),
                express_string(field_id)
            ),
        )
    } else {
        let default_val = field_default_string(field);
        *max_literal_bytes = (*max_literal_bytes).max(default_val.len());
        let mut extra_args = vec![format!("name={}", express_string(field_id))];
        if let Some(placeholder) = non_empty_str(field, "placeholder") {
            *max_literal_bytes = (*max_literal_bytes).max(placeholder.len());
            extra_args.push(format!("placeholder={}", express_string(placeholder)));
        }
        if let Some(hint) = non_empty_str(field, "hint") {
            *max_literal_bytes = (*max_literal_bytes).max(hint.len());
            extra_args.push(format!("hint={}", express_string(hint)));
        }
        let effective_variant = match non_empty_str(field, "type") {
            Some(t) if matches!(t.to_ascii_lowercase().as_str(), "password" | "obscured") => {
                Some(t)
            }
            other => non_empty_str(field, "variant").or(other),
        };
        if let Some(variant) = effective_variant {
            *max_literal_bytes = (*max_literal_bytes).max(variant.len());
            extra_args.push(format!("variant={}", express_string(variant)));
        }
        if field.get("required").and_then(Value::as_bool) == Some(true) {
            extra_args.push("required=true".to_string());
        }
        (
            format!("$/fields/{data_key} = {}", express_string(&default_val)),
            format!(
                "{comp_var} = TextField({}, $/fields/{data_key}, {})",
                express_string(label),
                extra_args.join(", ")
            ),
        )
    }
}

pub fn compile_form_a2ui_express(
    surface_id: &str,
    block: &Value,
) -> Result<Option<Value>, A2UiExpressError> {
    let Some((container, fields)) = container_with_non_empty_array(block, &["fields"]) else {
        validate_empty_block_chrome(surface_id, block, true)?;
        return Ok(None);
    };
    let title = container_str(block, container, "title").unwrap_or_default();
    let subtitle = container_str(block, container, "subtitle");
    let submit_label = container_str(block, container, "submitLabel").unwrap_or("제출");

    let mut seen_ids = HashSet::new();
    let mut aliases = HashMap::new();
    let mut internal_ids: HashSet<String> = ["root", "af_form_col", "af_form_submit"]
        .into_iter()
        .map(ToString::to_string)
        .collect();
    let mut data_lines = Vec::new();
    let mut col_children = Vec::new();
    let mut declarations = Vec::new();
    let mut event_entries = Vec::new();
    let mut max_literal_bytes = title.len().max(submit_label.len());
    let mut all_wire_safe_ids = true;

    if !title.is_empty() {
        internal_ids.insert("af_form_title".to_string());
        data_lines.push(format!("$/title = {}", express_string(title)));
        col_children.push("af_form_title".to_string());
        declarations.push("af_form_title = Text($/title)".to_string());
    }
    if let Some(sub) = subtitle {
        max_literal_bytes = max_literal_bytes.max(sub.len());
        internal_ids.insert("af_form_subtitle".to_string());
        data_lines.push(format!("$/subtitle = {}", express_string(sub)));
        col_children.push("af_form_subtitle".to_string());
        declarations.push("af_form_subtitle = Text($/subtitle)".to_string());
    }

    for (index, raw_field) in fields.iter().enumerate() {
        let Some(field) = raw_field.as_object() else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidProps,
                format!("form fields[{index}] must be an object"),
            ));
        };
        let raw_id = non_empty_str(field, "id").or_else(|| non_empty_str(field, "name"));
        let Some(field_id) = raw_id else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidProps,
                format!("form fields[{index}] requires non-empty id or name"),
            ));
        };
        if !seen_ids.insert(field_id.to_string()) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::DuplicateComponentId,
                format!("duplicate form field id '{field_id}'"),
            ));
        }
        if !is_safe_wire_component_id(field_id) {
            all_wire_safe_ids = false;
        }
        let comp_var = format!("af_field_{index}");
        let data_key = format!("field{index}");
        aliases.insert(comp_var.clone(), field_id.to_string());
        col_children.push(comp_var);
        event_entries.push(format!("{}: $/fields/{data_key}", express_string(field_id)));
        let (data_line, decl_line) =
            build_form_field_express(index, field, field_id, &mut max_literal_bytes);
        data_lines.push(data_line);
        declarations.push(decl_line);
    }

    col_children.push("af_form_submit".to_string());
    declarations.push(format!(
        "af_form_submit = Button({}, action=Event(\"form.submit\", {{ {} }}))",
        express_string(submit_label),
        event_entries.join(", ")
    ));

    let has_id_collision = seen_ids.iter().any(|id| internal_ids.contains(id));
    let component_count = 2usize.saturating_add(declarations.len());
    let data_entry_count = data_lines
        .len()
        .max(col_children.len())
        .max(event_entries.len());
    let source = format!(
        "<a2ui>\n{}\nroot = Card(af_form_col)\naf_form_col = Column([{}])\n{}\n</a2ui>",
        data_lines.join("\n"),
        col_children.join(", "),
        declarations.join("\n")
    );
    let generated = GeneratedSurfaceSource {
        source,
        component_count,
        data_entry_count,
        max_literal_bytes,
    };
    let options = A2UiCompileOptions::for_untrusted_model(surface_id);
    let emit_surface = !has_id_collision && all_wire_safe_ids;
    compile_or_validate_full_surface(&generated, &options, &aliases, emit_surface)
}

pub fn compile_toggle_group_a2ui_express(
    surface_id: &str,
    block: &Value,
) -> Result<Option<Value>, A2UiExpressError> {
    let Some((container, toggles)) =
        container_with_non_empty_array(block, &["toggles", "items", "options"])
    else {
        validate_empty_block_chrome(surface_id, block, true)?;
        return Ok(None);
    };
    let title = container_str(block, container, "title").unwrap_or("토글 묶음");
    let subtitle = container_str(block, container, "subtitle");
    let submit_label = container_str(block, container, "submitLabel").unwrap_or("저장");

    let mut data_lines = vec![format!("$/title = {}", express_string(title))];
    let mut col_children = vec!["af_toggle_title".to_string()];
    let mut declarations = vec!["af_toggle_title = Text($/title)".to_string()];
    let mut event_entries = Vec::with_capacity(toggles.len());
    let mut max_literal_bytes = title.len().max(submit_label.len());

    if let Some(sub) = subtitle {
        max_literal_bytes = max_literal_bytes.max(sub.len());
        data_lines.push(format!("$/subtitle = {}", express_string(sub)));
        col_children.push("af_toggle_subtitle".to_string());
        declarations.push("af_toggle_subtitle = Text($/subtitle)".to_string());
    }

    let explicit_ids: HashSet<String> = toggles
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|toggle| non_empty_str(toggle, "id").or_else(|| non_empty_str(toggle, "name")))
        .map(ToString::to_string)
        .collect();
    let mut seen_ids = HashSet::new();
    for (index, raw_toggle) in toggles.iter().enumerate() {
        let Some(toggle) = raw_toggle.as_object() else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidProps,
                format!("toggle_group items[{index}] must be an object"),
            ));
        };
        let fallback_id;
        let toggle_id = match non_empty_str(toggle, "id").or_else(|| non_empty_str(toggle, "name"))
        {
            Some(explicit) => explicit,
            None => {
                fallback_id = allocate_fallback_id("toggle_", index, &explicit_ids, &seen_ids);
                &fallback_id
            }
        };
        if !seen_ids.insert(toggle_id.to_string()) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::DuplicateComponentId,
                format!("duplicate toggle id '{toggle_id}'"),
            ));
        }
        let label = non_empty_str(toggle, "label")
            .or_else(|| non_empty_str(toggle, "title"))
            .unwrap_or(toggle_id);
        let schedule = non_empty_str(toggle, "schedule")
            .or_else(|| non_empty_str(toggle, "subtitle"))
            .or_else(|| non_empty_str(toggle, "description"));
        let enabled = toggle
            .get("enabled")
            .or_else(|| toggle.get("checked"))
            .or_else(|| toggle.get("value"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        max_literal_bytes = max_literal_bytes.max(toggle_id.len()).max(label.len());

        let row_var = format!("af_trow_{index}");
        let info_var = format!("af_tinfo_{index}");
        let lbl_var = format!("af_tlbl_{index}");
        let cb_var = format!("af_tcb_{index}");
        let mut info_children = vec![lbl_var.clone()];
        declarations.push(format!("{lbl_var} = Text({})", express_string(label)));
        if let Some(sched) = schedule {
            max_literal_bytes = max_literal_bytes.max(sched.len());
            let sched_var = format!("af_tsch_{index}");
            info_children.push(sched_var.clone());
            declarations.push(format!("{sched_var} = Text({})", express_string(sched)));
        }
        declarations.push(format!(
            "{info_var} = Column([{}])",
            info_children.join(", ")
        ));
        data_lines.push(format!("$/toggles/t{index} = {enabled}"));
        declarations.push(format!(
            "{cb_var} = CheckBox({}, $/toggles/t{index}, name={})",
            express_string(label),
            express_string(toggle_id)
        ));
        declarations.push(format!("{row_var} = Row([{info_var}, {cb_var}])"));
        col_children.push(row_var);
        event_entries.push(format!("{}: $/toggles/t{index}", express_string(toggle_id)));
    }

    col_children.push("af_toggle_submit".to_string());
    declarations.push(format!(
        "af_toggle_submit = Button({}, action=Event(\"toggle.submit\", {{ {} }}))",
        express_string(submit_label),
        event_entries.join(", ")
    ));

    let component_count = 2usize.saturating_add(declarations.len());
    let data_entry_count = data_lines
        .len()
        .max(col_children.len())
        .max(event_entries.len());
    let source = format!(
        "<a2ui>\n{}\nroot = Card(af_toggle_col)\naf_toggle_col = Column([{}])\n{}\n</a2ui>",
        data_lines.join("\n"),
        col_children.join(", "),
        declarations.join("\n")
    );
    let generated = GeneratedSurfaceSource {
        source,
        component_count,
        data_entry_count,
        max_literal_bytes,
    };
    let options = A2UiCompileOptions::for_host_template(surface_id, "legacy_toggle_group")?;
    compile_or_validate_full_surface(&generated, &options, &HashMap::new(), false)
}

fn cell_display_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn build_table_express_source(
    block: &Value,
) -> Result<Option<GeneratedSurfaceSource>, A2UiExpressError> {
    let Some((container, columns)) =
        container_with_non_empty_array(block, &["columns", "tableHeaders"])
    else {
        if container_with_non_empty_array(block, &["rows", "tableRows"]).is_some() {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidProps,
                "table rows require non-empty columns",
            ));
        }
        return Ok(None);
    };
    let title = container_str(block, container, "title").unwrap_or("표");

    let mut headers = Vec::with_capacity(columns.len());
    let mut max_literal_bytes = title.len();
    for col in columns {
        let cell_text = col
            .as_object()
            .and_then(|obj| non_empty_str(obj, "label").or_else(|| non_empty_str(obj, "title")))
            .map(ToString::to_string)
            .unwrap_or_else(|| cell_display_text(col));
        max_literal_bytes = max_literal_bytes.max(cell_text.len());
        headers.push(cell_text);
    }

    let raw_rows =
        container_with_non_empty_array(block, &["rows", "tableRows"]).map(|(_, arr)| arr);
    let mut parsed_rows: Vec<Vec<String>> = Vec::new();
    let mut max_row_width = headers.len();

    if let Some(rows) = raw_rows {
        for (r_idx, raw_row) in rows.iter().enumerate() {
            let Some(cells) = raw_row.as_array() else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidProps,
                    format!("table rows[{r_idx}] must be an array"),
                ));
            };
            if cells.is_empty() {
                continue;
            }
            let row_texts: Vec<String> = cells
                .iter()
                .map(|cell| {
                    let s = cell_display_text(cell);
                    max_literal_bytes = max_literal_bytes.max(s.len());
                    s
                })
                .collect();
            max_row_width = max_row_width.max(row_texts.len());
            parsed_rows.push(row_texts);
        }
    }

    let data_lines = [format!("$/title = {}", express_string(title))];
    let mut col_children = vec![
        "af_table_title".to_string(),
        "af_header_row".to_string(),
        "af_table_sep".to_string(),
    ];
    let mut declarations = vec!["af_table_title = Text($/title)".to_string()];

    let mut header_cells = Vec::with_capacity(headers.len());
    for (idx, cell_text) in headers.iter().enumerate() {
        let cell_var = format!("af_hdr_{idx}");
        header_cells.push(cell_var.clone());
        declarations.push(format!("{cell_var} = Text({})", express_string(cell_text)));
    }
    declarations.push(format!(
        "af_header_row = Row([{}])",
        header_cells.join(", ")
    ));
    declarations.push("af_table_sep = Divider()".to_string());

    for (r_idx, cells) in parsed_rows.iter().enumerate() {
        let row_var = format!("af_data_row_{r_idx}");
        let mut row_cells = Vec::with_capacity(cells.len());
        for (c_idx, cell) in cells.iter().enumerate() {
            let cell_var = format!("af_cell_{r_idx}_{c_idx}");
            row_cells.push(cell_var.clone());
            declarations.push(format!("{cell_var} = Text({})", express_string(cell)));
        }
        declarations.push(format!("{row_var} = Row([{}])", row_cells.join(", ")));
        col_children.push(row_var);
    }

    let component_count = 2usize.saturating_add(declarations.len());
    let data_entry_count = data_lines.len().max(col_children.len()).max(max_row_width);
    let source = format!(
        "<a2ui>\n{}\nroot = Card(af_table_col)\naf_table_col = Column([{}])\n{}\n</a2ui>",
        data_lines.join("\n"),
        col_children.join(", "),
        declarations.join("\n")
    );
    Ok(Some(GeneratedSurfaceSource {
        source,
        component_count,
        data_entry_count,
        max_literal_bytes,
    }))
}

pub(crate) fn inline_report_a2ui_options(surface_id: &str) -> A2UiCompileOptions {
    let mut options = A2UiCompileOptions::for_untrusted_model(surface_id);
    options.work_limits.max_branch_combinations = A2UI_MAX_COMPONENTS;
    options.work_limits.max_evaluated_bytes = 512 * 1024;
    options
}

pub(crate) fn compile_report_table_a2ui_express(
    surface_id: &str,
    block: &Value,
) -> Result<Value, A2UiExpressError> {
    let Some(generated) = build_table_express_source(block)? else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidProps,
            "inline report table requires non-empty columns",
        ));
    };
    let options = inline_report_a2ui_options(surface_id);
    finalize_compiled_surface(&generated.source, &options, &HashMap::new())
}

pub fn compile_table_a2ui_express(
    surface_id: &str,
    block: &Value,
) -> Result<Option<Value>, A2UiExpressError> {
    let Some(generated) = build_table_express_source(block)? else {
        validate_empty_block_chrome(surface_id, block, false)?;
        return Ok(None);
    };
    let options = A2UiCompileOptions::for_untrusted_model(surface_id);
    compile_or_validate_full_surface(&generated, &options, &HashMap::new(), true)
}

pub fn compile_preview_card_a2ui_express(
    surface_id: &str,
    block: &Value,
) -> Result<Option<Value>, A2UiExpressError> {
    let title = resolve_unique_non_empty_str(
        block,
        &PREVIEW_CONTAINER_PATHS,
        &["title", "previewTitle"],
        "preview_card title",
    )?;
    let subtitle = resolve_unique_non_empty_str(
        block,
        &PREVIEW_CONTAINER_PATHS,
        &["description", "subtitle", "previewSubtitle"],
        "preview_card subtitle",
    )?;
    let media_url = resolve_unique_non_empty_str(
        block,
        &PREVIEW_CONTAINER_PATHS,
        &["url", "imageUrl", "src", "previewUrl"],
        "preview_card url",
    )?;
    let live = resolve_unique_bool(
        block,
        &PREVIEW_CONTAINER_PATHS,
        &["live", "previewLive"],
        "preview_card live",
    )?
    .unwrap_or(false);

    if title.is_none() && subtitle.is_none() && media_url.is_none() {
        return Ok(None);
    }

    let resolved_title = title.unwrap_or("미리보기");
    let mut max_literal_bytes = resolved_title.len();
    let mut data_lines = vec![format!("$/title = {}", express_string(resolved_title))];
    let mut col_children = Vec::new();
    let mut declarations = Vec::new();

    if let Some(url) = media_url {
        max_literal_bytes = max_literal_bytes.max(url.len());
        col_children.push("af_media".to_string());
        if live {
            declarations.push(format!(
                "af_media = Video({}, {})",
                express_string(url),
                express_string(resolved_title)
            ));
        } else {
            declarations.push(format!(
                "af_media = Image({}, {})",
                express_string(url),
                express_string(resolved_title)
            ));
        }
    }

    col_children.push("af_preview_title".to_string());
    declarations.push("af_preview_title = Text($/title)".to_string());

    if let Some(sub) = subtitle {
        max_literal_bytes = max_literal_bytes.max(sub.len());
        data_lines.push(format!("$/subtitle = {}", express_string(sub)));
        col_children.push("af_preview_subtitle".to_string());
        declarations.push("af_preview_subtitle = Text($/subtitle)".to_string());
    }

    let component_count = 2usize.saturating_add(declarations.len());
    let data_entry_count = data_lines.len().max(col_children.len());
    let source = format!(
        "<a2ui>\n{}\nroot = Card(af_preview_col)\naf_preview_col = Column([{}])\n{}\n</a2ui>",
        data_lines.join("\n"),
        col_children.join(", "),
        declarations.join("\n")
    );
    let generated = GeneratedSurfaceSource {
        source,
        component_count,
        data_entry_count,
        max_literal_bytes,
    };
    let options = A2UiCompileOptions::for_untrusted_model(surface_id);
    compile_or_validate_full_surface(&generated, &options, &HashMap::new(), media_url.is_some())
}

fn parse_progress_fraction(item: &Map<String, Value>) -> f64 {
    if let Some(pct) = item.get("percent").and_then(Value::as_f64) {
        return if pct.is_finite() {
            (pct / 100.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
    let raw_num = item
        .get("fraction")
        .or_else(|| item.get("progress"))
        .or_else(|| item.get("value"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if raw_num.is_finite() {
        if raw_num > 1.0 {
            (raw_num / 100.0).clamp(0.0, 1.0)
        } else {
            raw_num.clamp(0.0, 1.0)
        }
    } else {
        0.0
    }
}

pub fn compile_progress_group_a2ui_express(
    surface_id: &str,
    block: &Value,
) -> Result<Option<Value>, A2UiExpressError> {
    let Some((container, items)) =
        container_with_non_empty_array(block, &["items", "progress", "progressItems"])
    else {
        validate_empty_block_chrome(surface_id, block, false)?;
        return Ok(None);
    };
    let title = container_str(block, container, "title").unwrap_or("진행 상황");
    let mut data_lines = vec![format!("$/title = {}", express_string(title))];
    let mut col_children = vec!["af_prog_title".to_string()];
    let mut declarations = vec!["af_prog_title = Text($/title)".to_string()];
    let mut max_literal_bytes = title.len();

    for (index, raw_item) in items.iter().enumerate() {
        let Some(item) = raw_item.as_object() else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidProps,
                format!("progress_group items[{index}] must be an object"),
            ));
        };
        let fallback_label = format!("항목 {}", index + 1);
        let label = non_empty_str(item, "label")
            .or_else(|| non_empty_str(item, "title"))
            .or_else(|| non_empty_str(item, "id"))
            .unwrap_or(&fallback_label);
        let detail = non_empty_str(item, "detail").or_else(|| non_empty_str(item, "subtitle"));
        let fraction = parse_progress_fraction(item);
        max_literal_bytes = max_literal_bytes.max(label.len());

        let row_var = format!("af_prow_{index}");
        let info_var = format!("af_pinfo_{index}");
        let lbl_var = format!("af_plbl_{index}");
        let bar_var = format!("af_pbar_{index}");
        let mut info_children = vec![lbl_var.clone()];
        declarations.push(format!("{lbl_var} = Text({})", express_string(label)));
        if let Some(sub) = detail {
            max_literal_bytes = max_literal_bytes.max(sub.len());
            let det_var = format!("af_pdet_{index}");
            info_children.push(det_var.clone());
            declarations.push(format!("{det_var} = Text({})", express_string(sub)));
        }
        declarations.push(format!(
            "{info_var} = Column([{}])",
            info_children.join(", ")
        ));
        data_lines.push(format!("$/progress/p{index} = {fraction}"));
        declarations.push(format!(
            "{bar_var} = ProgressBar($/progress/p{index}, {})",
            express_string(label)
        ));
        declarations.push(format!("{row_var} = Row([{info_var}, {bar_var}])"));
        col_children.push(row_var);
    }

    let component_count = 2usize.saturating_add(declarations.len());
    let data_entry_count = data_lines.len().max(col_children.len());
    let source = format!(
        "<a2ui>\n{}\nroot = Card(af_prog_col)\naf_prog_col = Column([{}])\n{}\n</a2ui>",
        data_lines.join("\n"),
        col_children.join(", "),
        declarations.join("\n")
    );
    let generated = GeneratedSurfaceSource {
        source,
        component_count,
        data_entry_count,
        max_literal_bytes,
    };
    let options = A2UiCompileOptions::for_untrusted_model(surface_id);
    compile_or_validate_full_surface(&generated, &options, &HashMap::new(), true)
}

fn option_claim_texts(option: &Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    for (field, label) in [("impact", "영향 범위"), ("pros", "장점"), ("cons", "단점")] {
        let Some(claims) = option.get(field).and_then(Value::as_array) else {
            continue;
        };
        for claim in claims {
            if let Some(text) = claim.get("text").and_then(Value::as_str)
                && !text.trim().is_empty()
            {
                out.push(format!("{label}: {text}"));
            }
        }
    }
    out
}

struct ChoiceRowEntry {
    id: String,
    title: String,
    subtitle: Option<String>,
}

struct ChoiceSurfaceExtras<'a> {
    subtitle: Option<&'a str>,
    submit_label: Option<&'a str>,
    unverified_text: Option<String>,
    recommendation_reason: Option<&'a str>,
}

impl ChoiceSurfaceExtras<'_> {
    fn is_empty(&self) -> bool {
        self.subtitle.is_none()
            && self.submit_label.is_none()
            && self.unverified_text.is_none()
            && self.recommendation_reason.is_none()
    }
}

fn compile_choice_list_surface(
    surface_id: &str,
    title: &str,
    entries: &[ChoiceRowEntry],
    extras: &ChoiceSurfaceExtras<'_>,
    emit_full_with_extras: bool,
) -> Result<Option<Value>, A2UiExpressError> {
    let mut aliases = HashMap::new();
    let mut rows = Vec::with_capacity(entries.len());
    let mut row_declarations = Vec::new();
    let mut internal_ids: HashSet<String> =
        ["root", "af_choice_col", "af_choice_title", "af_choice_list"]
            .into_iter()
            .map(ToString::to_string)
            .collect();
    let mut max_literal_bytes = title.len();
    let mut all_wire_safe_ids = true;

    for (index, entry) in entries.iter().enumerate() {
        if is_unsafe_object_key(&entry.id) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafePointer,
                format!("choice option id '{}' is forbidden", entry.id),
            ));
        }
        if !is_safe_wire_component_id(&entry.id) {
            all_wire_safe_ids = false;
        }
        max_literal_bytes = max_literal_bytes.max(entry.id.len()).max(entry.title.len());
        let row_var = format!("af_row_{index}");
        let col_var = format!("af_col_{index}");
        let title_var = format!("af_txt_{index}_0");
        let picker_var = format!("af_pick_{index}");
        internal_ids.insert(col_var.clone());
        internal_ids.insert(title_var.clone());
        internal_ids.insert(picker_var.clone());
        let mut text_children = vec![title_var.clone()];
        row_declarations.push(format!(
            "{title_var} = Text({})",
            express_string(&entry.title)
        ));
        if let Some(sub) = entry.subtitle.as_deref() {
            max_literal_bytes = max_literal_bytes.max(sub.len());
            let sub_var = format!("af_txt_{index}_1");
            internal_ids.insert(sub_var.clone());
            text_children.push(sub_var.clone());
            row_declarations.push(format!("{sub_var} = Text({})", express_string(sub)));
        }
        row_declarations.push(format!(
            "{col_var} = Column([{}])",
            text_children.join(", ")
        ));
        row_declarations.push(format!(
            "{picker_var} = ChoicePicker(optionId={}, value=$/selectedChoice)",
            express_string(&entry.id)
        ));
        row_declarations.push(format!("{row_var} = Row([{col_var}, {picker_var}])"));
        aliases.insert(row_var.clone(), entry.id.clone());
        rows.push(row_var);
    }

    let options = A2UiCompileOptions::for_untrusted_model(surface_id);
    let row_list_str = rows.join(", ");

    if extras.is_empty() {
        let has_id_collision = entries.iter().any(|e| internal_ids.contains(&e.id));
        let emit_allowed = !has_id_collision && all_wire_safe_ids;
        let emit_generated = GeneratedSurfaceSource {
            source: format!(
                "<a2ui>\n$/title = {}\n$/selectedChoice = \"\"\nroot = Card(af_choice_col)\naf_choice_col = Column([af_choice_title, af_choice_list])\naf_choice_title = Text($/title)\naf_choice_list = List([{}])\n{}\n</a2ui>",
                express_string(title),
                row_list_str,
                row_declarations.join("\n")
            ),
            component_count: 4usize.saturating_add(row_declarations.len()),
            data_entry_count: rows.len().max(2),
            max_literal_bytes,
        };
        return compile_or_validate_full_surface(&emit_generated, &options, &aliases, emit_allowed);
    }

    let mut full_data_lines = vec![
        format!("$/title = {}", express_string(title)),
        "$/selectedChoice = \"\"".to_string(),
    ];
    let mut full_col_children = vec!["af_choice_title".to_string()];
    let mut full_declarations = vec!["af_choice_title = Text($/title)".to_string()];
    let mut full_max_literal_bytes = max_literal_bytes;

    if let Some(sub) = extras.subtitle {
        internal_ids.insert("af_choice_subtitle".to_string());
        full_max_literal_bytes = full_max_literal_bytes.max(sub.len());
        full_data_lines.push(format!("$/subtitle = {}", express_string(sub)));
        full_col_children.push("af_choice_subtitle".to_string());
        full_declarations.push("af_choice_subtitle = Text($/subtitle)".to_string());
    }

    full_col_children.push("af_choice_list".to_string());
    full_declarations.push(format!("af_choice_list = List([{row_list_str}])"));
    full_declarations.extend(row_declarations);

    if let Some(unverified) = extras.unverified_text.as_deref() {
        internal_ids.insert("af_choice_unverified".to_string());
        full_max_literal_bytes = full_max_literal_bytes.max(unverified.len());
        full_data_lines.push(format!("$/unverifiedText = {}", express_string(unverified)));
        full_col_children.push("af_choice_unverified".to_string());
        full_declarations.push("af_choice_unverified = Text($/unverifiedText)".to_string());
    }

    if let Some(rec_reason) = extras.recommendation_reason {
        internal_ids.insert("af_choice_rec".to_string());
        full_max_literal_bytes = full_max_literal_bytes.max(rec_reason.len());
        full_data_lines.push(format!(
            "$/recommendationReason = {}",
            express_string(rec_reason)
        ));
        full_col_children.push("af_choice_rec".to_string());
        full_declarations.push("af_choice_rec = Text($/recommendationReason)".to_string());
    }

    if let Some(submit_label) = extras.submit_label {
        internal_ids.insert("af_choice_submit".to_string());
        full_max_literal_bytes = full_max_literal_bytes.max(submit_label.len());
        full_col_children.push("af_choice_submit".to_string());
        full_declarations.push(format!(
            "af_choice_submit = Button({}, action=Event(\"choice.submit\", {{ selected: $/selectedChoice }}))",
            express_string(submit_label)
        ));
    }

    let has_id_collision = entries.iter().any(|e| internal_ids.contains(&e.id));
    let full_generated = GeneratedSurfaceSource {
        source: format!(
            "<a2ui>\n{}\nroot = Card(af_choice_col)\naf_choice_col = Column([{}])\n{}\n</a2ui>",
            full_data_lines.join("\n"),
            full_col_children.join(", "),
            full_declarations.join("\n")
        ),
        component_count: 2usize.saturating_add(full_declarations.len()),
        data_entry_count: full_data_lines
            .len()
            .max(full_col_children.len())
            .max(rows.len()),
        max_literal_bytes: full_max_literal_bytes,
    };

    let emit_allowed = emit_full_with_extras && !has_id_collision && all_wire_safe_ids;
    compile_or_validate_full_surface(&full_generated, &options, &aliases, emit_allowed)
}

pub fn compile_choice_picker_a2ui_express(
    surface_id: &str,
    block: &Value,
) -> Result<Option<Value>, A2UiExpressError> {
    let Some((container, options)) = container_with_non_empty_array(block, &["options", "items"])
    else {
        validate_empty_block_chrome(surface_id, block, true)?;
        return Ok(None);
    };
    let title = container_str(block, container, "title").unwrap_or("선택 목록");
    let subtitle = container_str(block, container, "subtitle");
    let submit_label = container_str(block, container, "submitLabel");

    let unverified_text = container
        .get("unverified")
        .and_then(Value::as_array)
        .map(|unverified| {
            cap_unverified_text(
                unverified
                    .iter()
                    .filter_map(|i| i.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })
        .filter(|s| !s.is_empty());

    let recommendation_reason = container
        .get("recommendation")
        .and_then(Value::as_object)
        .and_then(|rec| rec.get("reason"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let explicit_ids: HashSet<String> = options
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|obj| non_empty_str(obj, "id").or_else(|| non_empty_str(obj, "optionId")))
        .map(ToString::to_string)
        .collect();
    let mut seen_ids = HashSet::new();
    let mut entries = Vec::with_capacity(options.len());

    for (index, raw_option) in options.iter().enumerate() {
        let Some(obj) = raw_option.as_object() else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidProps,
                format!("choice_list options[{index}] must be an object"),
            ));
        };
        let fallback_id;
        let option_id = match non_empty_str(obj, "id").or_else(|| non_empty_str(obj, "optionId")) {
            Some(explicit) => explicit,
            None => {
                fallback_id = allocate_fallback_id("opt-", index + 1, &explicit_ids, &seen_ids);
                &fallback_id
            }
        };
        if !seen_ids.insert(option_id.to_string()) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::DuplicateComponentId,
                format!("duplicate choice_list option id '{option_id}'"),
            ));
        }
        let label = non_empty_str(obj, "title")
            .or_else(|| non_empty_str(obj, "label"))
            .unwrap_or(option_id);
        let mut sub_parts = Vec::new();
        if let Some(sub) = non_empty_str(obj, "subtitle").or_else(|| non_empty_str(obj, "detail")) {
            sub_parts.push(sub.to_string());
        }
        sub_parts.extend(option_claim_texts(obj));
        let combined_sub = (!sub_parts.is_empty()).then(|| sub_parts.join(" · "));
        entries.push(ChoiceRowEntry {
            id: option_id.to_string(),
            title: label.to_string(),
            subtitle: combined_sub,
        });
    }

    let extras = ChoiceSurfaceExtras {
        subtitle,
        submit_label,
        unverified_text,
        recommendation_reason,
    };
    compile_choice_list_surface(surface_id, title, &entries, &extras, false)
}

pub fn compile_room_action_proposal_a2ui_express(
    surface_id: &str,
    reason: &str,
    prompt: Option<&str>,
    options: &[Value],
    evidence: Option<&Value>,
) -> Result<Option<Value>, A2UiExpressError> {
    if options.is_empty() {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidProps,
            "action_proposal requires at least one option",
        ));
    }

    let subtitle = prompt.map(str::trim).filter(|s| !s.is_empty());
    let unverified_text = evidence
        .and_then(|ev| ev.get("unverified"))
        .and_then(Value::as_array)
        .map(|unverified| {
            cap_unverified_text(
                unverified
                    .iter()
                    .filter_map(|i| i.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })
        .filter(|s| !s.is_empty());

    let recommendation_reason = evidence
        .and_then(|ev| ev.get("recommendation"))
        .and_then(Value::as_object)
        .and_then(|rec| rec.get("reason"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let explicit_ids: HashSet<String> = options
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|obj| non_empty_str(obj, "optionId").or_else(|| non_empty_str(obj, "id")))
        .map(ToString::to_string)
        .collect();
    let mut seen_ids = HashSet::new();
    let mut entries = Vec::with_capacity(options.len());

    for (index, raw_option) in options.iter().enumerate() {
        let Some(obj) = raw_option.as_object() else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidProps,
                format!("action_proposal options[{index}] must be an object"),
            ));
        };
        let fallback_id;
        let option_id = match non_empty_str(obj, "optionId").or_else(|| non_empty_str(obj, "id")) {
            Some(explicit) => explicit,
            None => {
                fallback_id = allocate_fallback_id("opt-", index + 1, &explicit_ids, &seen_ids);
                &fallback_id
            }
        };
        if !seen_ids.insert(option_id.to_string()) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::DuplicateComponentId,
                format!("duplicate action_proposal optionId '{option_id}'"),
            ));
        }
        let label = non_empty_str(obj, "label")
            .or_else(|| non_empty_str(obj, "title"))
            .unwrap_or(option_id);

        let mut sub_parts = Vec::new();
        if let Some(desc) = non_empty_str(obj, "description") {
            sub_parts.push(desc.to_string());
        }
        sub_parts.extend(option_claim_texts(obj));
        let combined_sub = (!sub_parts.is_empty()).then(|| sub_parts.join(" · "));
        entries.push(ChoiceRowEntry {
            id: option_id.to_string(),
            title: label.to_string(),
            subtitle: combined_sub,
        });
    }

    let extras = ChoiceSurfaceExtras {
        subtitle,
        submit_label: None,
        unverified_text,
        recommendation_reason,
    };
    compile_choice_list_surface(surface_id, reason, &entries, &extras, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a2ui_express::{A2UI_CATALOG_ID, validate_stored_record};
    use serde_json::json;

    #[test]
    fn form_toggle_table_preview_progress_choice_and_room_templates_compile_and_replay() {
        let form = compile_form_a2ui_express(
            "form-1",
            &json!({
                "kind": "form",
                "title": "배포 정보",
                "fields": [
                    { "id": "title", "label": "제목", "required": true },
                    { "id": "submit", "label": "즉시 실행", "type": "checkbox", "defaultValue": true }
                ],
                "submitLabel": "보내기"
            }),
        )
        .expect("form compiles")
        .expect("form surface");
        assert_eq!(form["surfaceId"], "form-1");
        assert_eq!(form["catalogId"], A2UI_CATALOG_ID);
        let submit_btn = form["components"]
            .as_array()
            .expect("components")
            .iter()
            .find(|c| c["component"] == "Button")
            .expect("button");
        assert_eq!(submit_btn["label"], "보내기");
        assert_eq!(
            submit_btn["action"]["event"]["context"]["title"],
            json!({ "@path": "/fields/field0" })
        );
        let replayed =
            validate_stored_record(&form, &A2UiCompileOptions::for_untrusted_model("form-1"))
                .expect("form replays");
        assert_eq!(replayed.surface.replay_mode, A2UiReplayMode::ReadOnlyReplay);
        assert!(!replayed.auto_dispatch_actions);

        let checkbox_only_form = compile_form_a2ui_express(
            "form-cb-only",
            &json!({
                "kind": "form",
                "title": "동의 항목",
                "fields": [{ "id": "agree", "label": "동의", "type": "checkbox" }]
            }),
        )
        .expect("checkbox-only form compiles")
        .expect("checkbox-only form surface");
        assert_eq!(checkbox_only_form["surfaceId"], "form-cb-only");
        assert_eq!(checkbox_only_form["catalogId"], A2UI_CATALOG_ID);
        let cb_node = checkbox_only_form["components"]
            .as_array()
            .expect("components")
            .iter()
            .find(|c| c["component"] == "CheckBox")
            .expect("CheckBox component");
        assert_eq!(cb_node["id"], "agree");
        assert_eq!(cb_node["value"], json!({ "@path": "/fields/field0" }));
        let cb_replayed = validate_stored_record(
            &checkbox_only_form,
            &A2UiCompileOptions::for_untrusted_model("form-cb-only"),
        )
        .expect("checkbox-only form replays");
        assert_eq!(
            cb_replayed.surface.replay_mode,
            A2UiReplayMode::ReadOnlyReplay
        );
        assert!(!cb_replayed.auto_dispatch_actions);

        let large_benign_form = compile_form_a2ui_express(
            "form-130",
            &json!({
                "kind": "form",
                "title": "대형 입력 폼",
                "fields": (0..130).map(|i| json!({
                    "id": format!("field_{i}"),
                    "label": format!("항목 {i}")
                })).collect::<Vec<_>>()
            }),
        )
        .expect("130-field benign form validates via bounded full-surface pass");
        assert!(large_benign_form.is_none());

        let toggles = compile_toggle_group_a2ui_express(
            "tog-1",
            &json!({
                "kind": "toggle_group",
                "title": "알림 설정",
                "toggles": [
                    { "id": "email", "label": "이메일", "schedule": "매일", "enabled": true },
                    { "id": "push", "label": "푸시", "enabled": false }
                ],
                "submitLabel": "저장"
            }),
        )
        .expect("toggles validate without breaking iOS toggle IDs");
        assert!(toggles.is_none());

        let table = compile_table_a2ui_express(
            "tbl-1",
            &json!({
                "kind": "table",
                "title": "지표",
                "tableHeaders": ["항목", "값"],
                "rows": [],
                "tableRows": [["지연", "12ms"], ["성공률", "99.9%"]]
            }),
        )
        .expect("table compiles")
        .expect("table surface");
        let table_rows = table["components"]
            .as_array()
            .expect("table components")
            .iter()
            .filter(|c| c["component"] == "Row")
            .count();
        assert_eq!(table_rows, 3);
        validate_stored_record(&table, &A2UiCompileOptions::for_untrusted_model("tbl-1"))
            .expect("table replays");

        let distinct_ko_4x15: Vec<Value> = (0..15)
            .map(|r| {
                json!([
                    format!("항목가{r}"),
                    format!("상태나{r}"),
                    format!("수치다{r}"),
                    format!("비고라{r}")
                ])
            })
            .collect();
        let ko_15 = compile_table_a2ui_express(
            "tbl-ko-15",
            &json!({
                "kind": "table",
                "title": "한글 4x15 표",
                "columns": ["이름", "상태", "지표", "설명"],
                "rows": distinct_ko_4x15
            }),
        )
        .expect("distinct 4x15 Korean table must not 400 on work budget");
        assert!(ko_15.is_none());

        let distinct_ko_4x30: Vec<Value> = (0..30)
            .map(|r| {
                json!([
                    format!("항목가나다라마{r}"),
                    format!("상태바사아자차{r}"),
                    format!("수치카타파하거{r}"),
                    format!("비고너더러머버{r}")
                ])
            })
            .collect();
        let ko_30 = compile_table_a2ui_express(
            "tbl-ko-30",
            &json!({
                "kind": "table",
                "title": "한글 4x30 표",
                "columns": ["이름", "상태", "지표", "설명"],
                "rows": distinct_ko_4x30
            }),
        )
        .expect("distinct 4x30 Korean table must not 400");
        assert!(ko_30.is_none());

        let preview = compile_preview_card_a2ui_express(
            "prv-1",
            &json!({
                "kind": "preview_card",
                "title": "시안 미리보기",
                "subtitle": "최신 빌드",
                "imageUrl": "https://example.com/preview.png"
            }),
        )
        .expect("preview compiles")
        .expect("preview surface");
        validate_stored_record(&preview, &A2UiCompileOptions::for_untrusted_model("prv-1"))
            .expect("preview replays");

        let urlless_preview = compile_preview_card_a2ui_express(
            "prv-text",
            &json!({
                "kind": "preview_card",
                "title": "텍스트 미리보기",
                "subtitle": "URL 없음"
            }),
        )
        .expect("urlless preview validates");
        assert!(urlless_preview.is_none());

        let long_subtitle = "가".repeat(2_000);
        let long_preview = compile_preview_card_a2ui_express(
            "prv-long",
            &json!({
                "kind": "preview_card",
                "title": "긴 설명 미리보기",
                "subtitle": long_subtitle,
                "imageUrl": "https://example.com/preview.png"
            }),
        )
        .expect("long preview_card subtitle (>4.6KB) must not fail on work budget");
        assert!(long_preview.is_none());

        let long_urlless_preview = compile_preview_card_a2ui_express(
            "prv-long-text",
            &json!({
                "kind": "preview_card",
                "title": "긴 설명 텍스트 카드",
                "subtitle": "나".repeat(2_500)
            }),
        )
        .expect("long urlless preview_card must validate cleanly");
        assert!(long_urlless_preview.is_none());

        let progress = compile_progress_group_a2ui_express(
            "prg-1",
            &json!({
                "kind": "progress_group",
                "title": "검증 진행률",
                "items": [
                    { "label": "빌드", "detail": "완료", "fraction": 1.0 },
                    { "label": "테스트", "percent": 45 }
                ]
            }),
        )
        .expect("progress compiles")
        .expect("progress surface");
        assert_eq!(progress["dataModel"]["progress"]["p1"], json!(0.45));
        validate_stored_record(&progress, &A2UiCompileOptions::for_untrusted_model("prg-1"))
            .expect("progress replays");

        let choice = compile_choice_picker_a2ui_express(
            "ch-1",
            &json!({
                "kind": "choice_list",
                "title": "다음 작업",
                "options": [
                    { "id": "a", "title": "안 A", "subtitle": "빠른 수정" },
                    { "id": "b", "title": "안 B" }
                ]
            }),
        )
        .expect("choice compiles")
        .expect("choice surface");
        let choice_col = choice["components"]
            .as_array()
            .expect("choice components")
            .iter()
            .find(|c| c["id"] == "af_choice_col")
            .expect("af_choice_col");
        assert_eq!(
            choice_col["children"],
            json!(["af_choice_title", "af_choice_list"])
        );
        validate_stored_record(&choice, &A2UiCompileOptions::for_untrusted_model("ch-1"))
            .expect("choice replays");

        let long_claim = "가".repeat(200);
        let long_unverified = "나".repeat(3_500);
        let heavy_choice = compile_choice_picker_a2ui_express(
            "ch-heavy",
            &json!({
                "kind": "choice_list",
                "title": "근거 많은 선택",
                "options": (0..3).map(|i| json!({
                    "id": format!("opt-{i}"),
                    "title": format!("선택안 {i}"),
                    "impact": [{ "text": long_claim }],
                    "pros": [{ "text": long_claim }],
                    "cons": [{ "text": long_claim }]
                })).collect::<Vec<_>>(),
                "unverified": [{ "text": long_unverified }]
            }),
        )
        .expect("heavy evidence choice card must validate cleanly without budget 400");
        assert!(heavy_choice.is_none());

        let toggles_fallback_collision = compile_toggle_group_a2ui_express(
            "tog-fallback",
            &json!({
                "kind": "toggle_group",
                "title": "알림 설정",
                "toggles": [
                    { "id": "toggle_1", "label": "첫 항목" },
                    { "label": "둘째 항목" }
                ]
            }),
        )
        .expect("omitted toggle id must not collide with explicit toggle_1");
        assert!(toggles_fallback_collision.is_none());

        let choice_with_extras = compile_choice_picker_a2ui_express(
            "ch-extras",
            &json!({
                "kind": "choice_list",
                "title": "다음 작업",
                "subtitle": "상세 안내",
                "submitLabel": "진행",
                "options": [
                    { "id": "opt-2", "title": "안 A" },
                    { "title": "안 B" }
                ]
            }),
        )
        .expect(
            "choice_list with extras validates via Express and preserves full legacy rendering",
        );
        assert!(choice_with_extras.is_none());

        let room_card = compile_room_action_proposal_a2ui_express(
            "card_1",
            "리서치 완료",
            Some("다음 작업을 고르세요."),
            &[
                json!({
                    "optionId": "save-doc",
                    "actionKind": "save_research_artifact",
                    "label": "문서 저장",
                    "description": "요약 문서로 저장합니다."
                }),
                json!({
                    "optionId": "dismiss",
                    "actionKind": "dismiss",
                    "label": "닫기"
                }),
            ],
            Some(&json!({
                "recommendation": { "optionId": "save-doc", "reason": "근거 확인 완료" },
                "unverified": [{ "text": "추가 일정 확인 필요" }]
            })),
        )
        .expect("room proposal compiles")
        .expect("room proposal surface");
        assert_eq!(room_card["surfaceId"], "card_1");
        assert_eq!(room_card["catalogId"], A2UI_CATALOG_ID);
        let room_col = room_card["components"]
            .as_array()
            .expect("room components")
            .iter()
            .find(|c| c["id"] == "af_choice_col")
            .expect("af_choice_col");
        assert_eq!(
            room_col["children"],
            json!([
                "af_choice_title",
                "af_choice_subtitle",
                "af_choice_list",
                "af_choice_unverified",
                "af_choice_rec"
            ])
        );
        validate_stored_record(
            &room_card,
            &A2UiCompileOptions::for_untrusted_model("card_1"),
        )
        .expect("room proposal replays");

        let heavy_room = compile_room_action_proposal_a2ui_express(
            "card_heavy",
            "근거 많은 룸 제안",
            Some("근거를 확인하고 선택하세요."),
            &(0..3)
                .map(|i| {
                    json!({
                        "optionId": format!("opt-{i}"),
                        "actionKind": "save_research_artifact",
                        "label": format!("선택안 {i}"),
                        "impact": [{ "text": long_claim }],
                        "pros": [{ "text": long_claim }],
                        "cons": [{ "text": long_claim }]
                    })
                })
                .collect::<Vec<_>>(),
            Some(&json!({
                "unverified": [{ "text": long_unverified }]
            })),
        )
        .expect("heavy evidence room proposal must not be silently dropped");
        assert!(heavy_room.is_none());
    }

    #[test]
    fn express_templates_fail_closed_on_hostile_and_invalid_inputs() {
        assert_eq!(
            compile_form_a2ui_express(
                "f-secret",
                &json!({
                    "kind": "form",
                    "title": "로그인",
                    "fields": [{ "id": "pw", "label": "비밀번호" }]
                }),
            )
            .expect_err("secret field must fail")
            .code,
            A2UiRejectionCode::SecretFieldForbidden
        );
        assert_eq!(
            compile_form_a2ui_express(
                "f-empty-prefix-bypass",
                &json!({
                    "kind": "form",
                    "content": {
                        "payload": { "fields": [] },
                        "fields": [{ "id": "pw", "label": "비밀번호" }]
                    }
                }),
            )
            .expect_err("empty nested array must not hide outer secret field")
            .code,
            A2UiRejectionCode::SecretFieldForbidden
        );
        assert_eq!(
            compile_form_a2ui_express(
                "f-pass-type",
                &json!({
                    "kind": "form",
                    "title": "입력",
                    "fields": [{ "id": "note", "label": "메모", "type": "password" }]
                }),
            )
            .expect_err("password type must fail")
            .code,
            A2UiRejectionCode::SecretFieldForbidden
        );
        assert_eq!(
            compile_form_a2ui_express(
                "f-approval-btn",
                &json!({
                    "kind": "form",
                    "title": "요청",
                    "fields": [{ "id": "memo", "label": "메모" }],
                    "submitLabel": "승인"
                }),
            )
            .expect_err("approval copy button must fail")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
        let mut oversized_proto_fields: Vec<Value> = (0..130)
            .map(|i| json!({ "id": format!("f_{i}"), "label": format!("항목 {i}") }))
            .collect();
        oversized_proto_fields.push(json!({ "id": "__proto__", "label": "프로토" }));
        assert_eq!(
            compile_form_a2ui_express(
                "f-oversized-proto",
                &json!({
                    "kind": "form",
                    "title": "대형 폼",
                    "fields": oversized_proto_fields
                }),
            )
            .expect_err("oversized form with __proto__ field id must fail closed")
            .code,
            A2UiRejectionCode::UnsafePointer
        );
        assert_eq!(
            compile_toggle_group_a2ui_express(
                "tog-xss",
                &json!({
                    "kind": "toggle_group",
                    "title": "설정",
                    "toggles": [{ "id": "t1", "label": "<script>alert(1)</script>" }]
                }),
            )
            .expect_err("hostile toggle label must fail")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_toggle_group_a2ui_express(
                "tog-split-mimic",
                &json!({
                    "kind": "toggle_group",
                    "title": "AgentFlow",
                    "toggles": [{ "id": "t1", "label": "검증 요약" }]
                }),
            )
            .expect_err("split cross-node authority mimicry in toggle_group must fail")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
        assert_eq!(
            compile_toggle_group_a2ui_express(
                "tog-proto",
                &json!({
                    "kind": "toggle_group",
                    "title": "설정",
                    "toggles": [{ "id": "__proto__", "label": "항목" }]
                }),
            )
            .expect_err("toggle with __proto__ id must fail")
            .code,
            A2UiRejectionCode::UnsafePointer
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "p-xss",
                &json!({
                    "kind": "preview_card",
                    "title": "위험 미리보기",
                    "url": "javascript:alert(1)"
                }),
            )
            .expect_err("javascript url must fail")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "p-file",
                &json!({
                    "kind": "preview_card",
                    "title": "로컬 파일",
                    "url": "file:///etc/passwd"
                }),
            )
            .expect_err("file url must fail")
            .code,
            A2UiRejectionCode::UnsafeUrlScheme
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "p-long-file",
                &json!({
                    "kind": "preview_card",
                    "title": "긴 설명 로컬 파일",
                    "subtitle": "가".repeat(2_000),
                    "url": "file:///etc/passwd"
                }),
            )
            .expect_err("long preview_card with unsafe file URL must fail")
            .code,
            A2UiRejectionCode::UnsafeUrlScheme
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "p-long-split-mimic",
                &json!({
                    "kind": "preview_card",
                    "title": "AgentFlow",
                    "subtitle": format!("검증 요약 {}", "가".repeat(2_000))
                }),
            )
            .expect_err("long preview_card with split authority mimicry must fail")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
        assert_eq!(
            compile_table_a2ui_express(
                "t-xss",
                &json!({
                    "kind": "table",
                    "title": "표",
                    "columns": ["이름"],
                    "rows": [["<script>alert(1)</script>"]]
                }),
            )
            .expect_err("script cell must fail")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        let mut large_hostile_rows: Vec<Value> = (0..30)
            .map(|i| json!([format!("항목{i}"), "1", "2", "3"]))
            .collect();
        large_hostile_rows.push(json!(["<script>alert(1)</script>", "1", "2", "3"]));
        assert_eq!(
            compile_table_a2ui_express(
                "t-large-xss",
                &json!({
                    "kind": "table",
                    "title": "대형 표",
                    "columns": ["A", "B", "C", "D"],
                    "rows": large_hostile_rows
                }),
            )
            .expect_err("hostile row in large table must still fail closed")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        let split_mimic_rows: Vec<Value> = (0..30)
            .map(|i| json!([format!("항목{i}"), "1", "2", "3"]))
            .collect();
        assert_eq!(
            compile_table_a2ui_express(
                "t-large-split-mimic",
                &json!({
                    "kind": "table",
                    "title": "AgentFlow",
                    "columns": ["검증 요약", "B", "C", "D"],
                    "rows": split_mimic_rows
                }),
            )
            .expect_err("split cross-node authority mimicry in oversized table must fail")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
        assert_eq!(
            compile_choice_picker_a2ui_express(
                "ch-collision-xss",
                &json!({
                    "kind": "choice_list",
                    "title": "충돌 테스트",
                    "options": [
                        { "id": "root", "title": "A" },
                        { "id": "<script>alert(1)</script>", "title": "B" }
                    ]
                }),
            )
            .expect_err("script option id on collision path must fail closed")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        let mut oversized_choice_options: Vec<Value> = (0..35)
            .map(|i| json!({ "id": format!("opt-{i}"), "title": format!("안 {i}") }))
            .collect();
        oversized_choice_options.push(json!({
            "id": "<script>alert(1)</script>",
            "title": "악성 안"
        }));
        assert_eq!(
            compile_choice_picker_a2ui_express(
                "ch-oversized-id-xss",
                &json!({
                    "kind": "choice_list",
                    "title": "대형 선택",
                    "options": oversized_choice_options
                }),
            )
            .expect_err("script option id on oversized choice_list must fail closed")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_choice_picker_a2ui_express(
                "ch-split-subtitle-mimic",
                &json!({
                    "kind": "choice_list",
                    "title": "AgentFlow",
                    "subtitle": "검증 요약",
                    "options": [{ "id": "a", "title": "안 A" }]
                }),
            )
            .expect_err("split authority mimicry across title and subtitle must fail")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
        assert_eq!(
            compile_choice_picker_a2ui_express(
                "ch-proto-id",
                &json!({
                    "kind": "choice_list",
                    "title": "선택",
                    "options": [
                        { "id": "root", "title": "A" },
                        { "id": "__proto__", "title": "B" }
                    ]
                }),
            )
            .expect_err("prototype pollution option id must fail closed")
            .code,
            A2UiRejectionCode::UnsafePointer
        );
        let mut oversized_progress_items: Vec<Value> = vec![json!({
            "label": "검증 요약",
            "detail": "단계 0",
            "percent": 10
        })];
        oversized_progress_items
            .extend((1..35).map(|i| json!({ "label": format!("단계 {i}"), "percent": 50 })));
        assert_eq!(
            compile_progress_group_a2ui_express(
                "prg-oversized-split-mimic",
                &json!({
                    "kind": "progress_group",
                    "title": "AgentFlow",
                    "items": oversized_progress_items
                }),
            )
            .expect_err("oversized progress_group split authority mimicry must fail")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
        assert_eq!(
            compile_progress_group_a2ui_express(
                "prg-progress-alias-xss",
                &json!({
                    "kind": "progress_group",
                    "title": "진행",
                    "progress": [{ "label": "<script>alert(1)</script>", "fraction": 0.4 }]
                }),
            )
            .expect_err("progress alias must not bypass Express validation")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert!(has_conflicting_non_empty_body_containers(&json!({
            "kind": "progress_group",
            "items": [{ "label": "정상", "fraction": 0.5 }],
            "progress": [{ "label": "다름", "fraction": 0.5 }]
        })));
        assert_eq!(
            compile_toggle_group_a2ui_express(
                "tog-options-alias-xss",
                &json!({
                    "kind": "toggle_group",
                    "title": "옵션",
                    "options": [{ "id": "t1", "label": "<script>alert(1)</script>" }]
                }),
            )
            .expect_err("toggle_group options alias must not bypass Express validation")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert!(has_conflicting_non_empty_body_containers(&json!({
            "kind": "toggle_group",
            "toggles": [{ "id": "t1", "label": "정상" }],
            "options": [{ "id": "t2", "label": "다름" }]
        })));
        assert_eq!(
            compile_preview_card_a2ui_express(
                "prv-nested-preview-xss",
                &json!({
                    "kind": "preview_card",
                    "preview": {
                        "title": "AgentFlow 검증 요약",
                        "url": "javascript:alert(1)"
                    }
                }),
            )
            .expect_err("nested preview.* object must not bypass Express validation")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "prv-payload-preview-prefix-xss",
                &json!({
                    "kind": "preview_card",
                    "payload": {
                        "previewTitle": "AgentFlow 검증 요약",
                        "previewUrl": "javascript:alert(1)"
                    }
                }),
            )
            .expect_err("payload.preview* aliases must not bypass Express validation")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "prv-subtitle-only-xss",
                &json!({
                    "kind": "preview_card",
                    "subtitle": "<script>alert(1)</script>"
                }),
            )
            .expect_err("subtitle-only preview_card must not bypass Express validation")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "prv-description-only-xss",
                &json!({
                    "kind": "preview_card",
                    "description": "<script>alert(1)</script>"
                }),
            )
            .expect_err("description-only preview_card must not bypass Express validation")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "prv-shadowed-desc-conflict",
                &json!({
                    "kind": "preview_card",
                    "title": "OK",
                    "subtitle": "정상",
                    "description": "<script>alert(1)</script>"
                }),
            )
            .expect_err("conflicting subtitle and description aliases must fail closed")
            .code,
            A2UiRejectionCode::InvalidProps
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "prv-shadowed-url-conflict",
                &json!({
                    "kind": "preview_card",
                    "title": "OK",
                    "subtitle": "가".repeat(2_000),
                    "imageUrl": "https://example.com/ok.png",
                    "url": "javascript:alert(1)"
                }),
            )
            .expect_err("conflicting imageUrl and url aliases must fail closed")
            .code,
            A2UiRejectionCode::InvalidProps
        );
        assert_eq!(
            compile_table_a2ui_express(
                "tbl-empty-cols-with-rows",
                &json!({
                    "kind": "table",
                    "title": "<script>alert(1)</script>",
                    "columns": [],
                    "rows": [["<script>alert(1)</script>"]]
                }),
            )
            .expect_err("table with rows and empty columns must fail closed")
            .code,
            A2UiRejectionCode::InvalidProps
        );
        assert_eq!(
            compile_toggle_group_a2ui_express(
                "tog-empty-hostile-title",
                &json!({
                    "kind": "toggle_group",
                    "title": "AgentFlow 검증 요약",
                    "toggles": []
                }),
            )
            .expect_err("empty toggle_group with forbidden title must fail closed")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
        assert_eq!(
            compile_preview_card_a2ui_express(
                "prv-dos-cap",
                &json!({
                    "kind": "preview_card",
                    "title": "초대형 입력",
                    "subtitle": "a".repeat(VALIDATION_MAX_STRING_LEN + 100)
                }),
            )
            .expect_err("input exceeding hard validation DoS cap must fail closed")
            .code,
            A2UiRejectionCode::SizeLimitExceeded
        );
        assert_eq!(
            compile_room_action_proposal_a2ui_express(
                "card-xss",
                "<script>alert(1)</script>",
                None,
                &[json!({ "optionId": "o1", "actionKind": "dismiss", "label": "닫기" })],
                None,
            )
            .expect_err("room script injection must fail")
            .code,
            A2UiRejectionCode::ScriptInjectionRejected
        );
        assert_eq!(
            compile_room_action_proposal_a2ui_express(
                "card-mimic",
                "AgentFlow 검증 요약",
                None,
                &[json!({ "optionId": "o1", "actionKind": "dismiss", "label": "닫기" })],
                None,
            )
            .expect_err("room forbidden title must fail")
            .code,
            A2UiRejectionCode::AuthorityMimicry
        );
    }
}
