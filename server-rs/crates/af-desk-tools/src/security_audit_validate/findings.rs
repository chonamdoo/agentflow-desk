use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use serde_json::{Map, Value};

use super::common::{
    ErrorList, MAX_COLLECTION_ITEMS, MAX_NESTING_DEPTH, MAX_VALIDATION_ERRORS, arr_of, cmp_utf16,
    escape_unsafe_diagnostic_characters, format_js_number, has_visible_prose, is_js_whitespace,
    is_safe_relative_path, is_valid_fingerprint, js_prim, json_integer_f64, json_type_of,
    property_path, read_file_within_limit, safe_quote, safe_quote_opt, safe_quote_str, str_of,
};
use crate::skill_eval::mini_regex::MiniRegex;

pub const EMBEDDED_REPORT_SCHEMA: &str =
    include_str!("../../../../../skills/desk/security-audit/1.0.0/references/report-schema.json");
pub const MAX_CANONICAL_KEY_BYTES: usize = 1024 * 1024;
pub const MAX_UNIQUE_SET_BYTES: usize = 5 * 1024 * 1024;

const FINGERPRINT_SCHEMA_PATTERN: &str = "^[A-Za-z0-9][A-Za-z0-9._:/@+-]*$";
const SUPPORTED_TYPES: &str = "object array string integer number boolean null";
const SUPPORTED_KEYWORDS: &str = "$comment additionalProperties const description enum items minimum minItems minLength oneOf pattern properties required type uniqueItems visibleContent";

type PatternCache = HashMap<String, MiniRegex>;

fn severity_rank(score: &str) -> Option<u8> {
    match score {
        "informational" => Some(0),
        "low" => Some(1),
        "medium" => Some(2),
        "high" => Some(3),
        "critical" => Some(4),
        _ => None,
    }
}

fn nested_str<'a>(map: &'a Map<String, Value>, k1: &str, k2: &str) -> Option<&'a str> {
    str_of(map.get(k1)?.as_object()?, k2)
}

fn num_str(schema: &Map<String, Value>, key: &str, fallback: f64) -> String {
    schema
        .get(key)
        .and_then(Value::as_number)
        .map_or_else(|| fallback.to_string(), format_js_number)
}

fn append_canonical(out: &mut String, chunk: &str) -> Result<(), String> {
    if out.len().saturating_add(chunk.len()) > MAX_CANONICAL_KEY_BYTES {
        return Err(format!(
            "canonical key exceeds {MAX_CANONICAL_KEY_BYTES} byte limit"
        ));
    }
    out.push_str(chunk);
    Ok(())
}

fn encode_canonical(value: &Value, depth: usize, out: &mut String) -> Result<(), String> {
    if depth > MAX_NESTING_DEPTH {
        return Err(format!(
            "exceeds {MAX_NESTING_DEPTH} level nesting depth limit"
        ));
    }
    match value {
        Value::Null => append_canonical(out, "null"),
        Value::String(s) => {
            append_canonical(out, "string:")?;
            let q = serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
            append_canonical(out, &q)
        }
        Value::Number(n) => {
            append_canonical(out, "number:")?;
            append_canonical(out, &format_js_number(n))
        }
        Value::Bool(b) => append_canonical(out, if *b { "boolean:true" } else { "boolean:false" }),
        Value::Array(items) => {
            append_canonical(out, "array:[")?;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    append_canonical(out, ",")?;
                }
                encode_canonical(item, depth + 1, out)?;
            }
            append_canonical(out, "]")
        }
        Value::Object(map) => {
            append_canonical(out, "object:{")?;
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_by(|a, b| cmp_utf16(a, b));
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    append_canonical(out, ",")?;
                }
                let q = serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into());
                append_canonical(out, &q)?;
                append_canonical(out, ":")?;
                encode_canonical(&map[key], depth + 1, out)?;
            }
            append_canonical(out, "}")
        }
    }
}

fn canonical_key(value: &Value) -> Result<(String, usize), String> {
    let mut out = String::new();
    encode_canonical(value, 0, &mut out)?;
    let bytes = out.len();
    Ok((out, bytes))
}

fn json_values_equal(left: &Value, right: &Value) -> bool {
    match (js_prim(left), js_prim(right)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => canonical_key(left)
            .ok()
            .zip(canonical_key(right).ok())
            .is_some_and(|(a, b)| a.0 == b.0),
        _ => false,
    }
}

pub fn collect_data_limit_errors(value: &Value, location: &str) -> Vec<String> {
    let init = usize::from(value.is_array() || value.is_object());
    let mut stack = vec![(value, location.to_string(), init)];
    while let Some((cur, loc, depth)) = stack.pop() {
        if !(cur.is_array() || cur.is_object()) {
            continue;
        }
        if depth > MAX_NESTING_DEPTH {
            let msg = format!("{loc}: exceeds {MAX_NESTING_DEPTH} level nesting depth limit");
            return vec![escape_unsafe_diagnostic_characters(&msg)];
        }
        match cur {
            Value::Array(arr) => {
                if arr.len() > MAX_COLLECTION_ITEMS {
                    let msg = format!("{loc}: exceeds {MAX_COLLECTION_ITEMS} item array limit");
                    return vec![escape_unsafe_diagnostic_characters(&msg)];
                }
                for (i, ch) in arr.iter().enumerate().rev() {
                    if ch.is_array() || ch.is_object() {
                        stack.push((ch, format!("{loc}[{i}]"), depth + 1));
                    }
                }
            }
            Value::Object(map) => {
                for (k, ch) in map.iter().rev() {
                    if ch.is_array() || ch.is_object() {
                        stack.push((ch, property_path(&loc, k), depth + 1));
                    }
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

fn check_schema_node(
    node: &Value,
    path: &str,
    depth: usize,
    errors: &mut ErrorList,
    cache: &mut PatternCache,
) {
    if errors.is_full() {
        return;
    }
    if depth > MAX_NESTING_DEPTH {
        errors.push(format!(
            "{path}: exceeds {MAX_NESTING_DEPTH} level nesting depth limit"
        ));
        return;
    }
    let Some(map) = node.as_object() else {
        errors.push(format!("{path}: schema must be an object"));
        return;
    };
    for key in map.keys() {
        if !SUPPORTED_KEYWORDS.split(' ').any(|k| k == key) {
            let q = safe_quote_str(key);
            errors.push(format!("{path}: unsupported schema keyword {q}"));
        }
    }
    for kw in ["$comment", "description"] {
        if map.get(kw).is_some_and(|v| !v.is_string()) {
            errors.push(format!("{path}.{kw}: expected string"));
        }
    }
    if let Some(val) = map.get("type")
        && !val
            .as_str()
            .is_some_and(|t| SUPPORTED_TYPES.split(' ').any(|s| s == t))
    {
        errors.push(format!("{path}.type: unsupported type {}", safe_quote(val)));
    }
    if let Some(props) = map.get("properties") {
        match props.as_object() {
            None => errors.push(format!("{path}.properties: expected object")),
            Some(pm) => {
                let base = format!("{path}.properties");
                for (k, sub) in pm {
                    check_schema_node(sub, &property_path(&base, k), depth + 1, errors, cache);
                }
            }
        }
    }
    if let Some(req) = map.get("required") {
        match req.as_array() {
            Some(arr) if arr.iter().all(Value::is_string) => {
                let uniq: HashSet<&str> = arr.iter().filter_map(Value::as_str).collect();
                if uniq.len() != arr.len() {
                    errors.push(format!("{path}.required: entries must be unique"));
                }
            }
            _ => errors.push(format!("{path}.required: expected an array of strings")),
        }
    }
    if map
        .get("additionalProperties")
        .is_some_and(|v| !v.is_boolean())
    {
        errors.push(format!(
            "{path}.additionalProperties: only boolean values are supported"
        ));
    }
    if let Some(en) = map.get("enum") {
        match en.as_array() {
            Some(arr) if !arr.is_empty() => {
                let mut seen = HashSet::new();
                for v in arr {
                    match canonical_key(v) {
                        Err(msg) => {
                            errors.push(format!("{path}.enum: {msg}"));
                            break;
                        }
                        Ok((k, _)) => {
                            if !seen.insert(k) {
                                errors.push(format!("{path}.enum: entries must be unique"));
                                break;
                            }
                        }
                    }
                }
            }
            _ => errors.push(format!("{path}.enum: expected a non-empty array")),
        }
    }
    if let Some(items) = map.get("items") {
        check_schema_node(items, &format!("{path}.items"), depth + 1, errors, cache);
    }
    for kw in ["minItems", "minLength"] {
        if map
            .get(kw)
            .is_some_and(|v| !json_integer_f64(Some(v)).is_some_and(|n| n >= 0.0))
        {
            errors.push(format!("{path}.{kw}: expected a non-negative integer"));
        }
    }
    if map
        .get("minimum")
        .is_some_and(|v| !v.as_f64().is_some_and(f64::is_finite))
    {
        errors.push(format!("{path}.minimum: expected a finite number"));
    }
    if let Some(val) = map.get("pattern") {
        match val.as_str() {
            None => errors.push(format!("{path}.pattern: expected string")),
            Some(pat) if pat != FINGERPRINT_SCHEMA_PATTERN && !cache.contains_key(pat) => {
                match MiniRegex::new_strict(pat) {
                    Ok(re) => {
                        cache.insert(pat.into(), re);
                    }
                    Err(_) => errors.push(format!("{path}.pattern: invalid regular expression")),
                }
            }
            Some(_) => {}
        }
    }
    if map.get("uniqueItems").is_some_and(|v| !v.is_boolean()) {
        errors.push(format!("{path}.uniqueItems: expected boolean"));
    }
    if let Some(val) = map.get("visibleContent") {
        match val.as_bool() {
            None => errors.push(format!("{path}.visibleContent: expected boolean")),
            Some(true) if str_of(map, "type") != Some("string") => {
                errors.push(format!("{path}.visibleContent: requires type \"string\""));
            }
            _ => {}
        }
    }
    if let Some(one_of) = map.get("oneOf") {
        match one_of.as_array() {
            Some(arr) if !arr.is_empty() => {
                for (i, b) in arr.iter().enumerate() {
                    check_schema_node(b, &format!("{path}.oneOf[{i}]"), depth + 1, errors, cache);
                }
            }
            _ => errors.push(format!("{path}.oneOf: expected a non-empty array")),
        }
    }
}

pub fn collect_schema_errors(schema: &Value) -> Vec<String> {
    let (mut errors, mut cache) = (ErrorList::default(), PatternCache::new());
    check_schema_node(schema, "schema", 0, &mut errors, &mut cache);
    errors.into_vec()
}

fn find_discriminator(schema: &Value) -> Option<(&str, &Value)> {
    let props = schema.as_object()?.get("properties")?.as_object()?;
    props
        .iter()
        .find_map(|(k, sub)| sub.as_object()?.get("const").map(|exp| (k.as_str(), exp)))
}

fn matches_enum(value: &Value, allowed: &[Value]) -> bool {
    if let Some(p) = js_prim(value) {
        return allowed.iter().any(|item| js_prim(item) == Some(p));
    }
    let Ok((target, _)) = canonical_key(value) else {
        return false;
    };
    allowed
        .iter()
        .filter(|item| js_prim(item).is_none())
        .any(|item| canonical_key(item).is_ok_and(|(k, _)| k == target))
}

fn validate_against_schema(
    value: &Value,
    schema: &Value,
    path: &str,
    cache: &PatternCache,
    errors: &mut ErrorList,
) {
    if errors.is_full() {
        return;
    }
    let Some(smap) = schema.as_object() else {
        return;
    };
    if let Some(branches) = arr_of(smap, "oneOf") {
        let res: Vec<Vec<String>> = branches
            .iter()
            .map(|b| collect_unchecked(value, b, path, cache))
            .collect();
        let pass = res.iter().filter(|r| r.is_empty()).count();
        if pass != 1 {
            let msg = format!("{path}: must match exactly one schema in oneOf; matched {pass}");
            errors.push(msg);
            if pass == 0
                && let Some(obj) = value.as_object()
            {
                let hits: Vec<usize> = branches
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| {
                        find_discriminator(b).is_some_and(|(k, exp)| {
                            obj.get(k).is_some_and(|act| json_values_equal(act, exp))
                        })
                    })
                    .map(|(i, _)| i)
                    .collect();
                if hits.len() == 1 {
                    errors.extend(res[hits[0]].iter().cloned());
                }
            }
        }
    }
    if let Some(exp) = smap.get("const")
        && !json_values_equal(value, exp)
    {
        let (qe, qv) = (safe_quote(exp), safe_quote(value));
        errors.push(format!("{path}: must equal {qe}, got {qv}"));
    }
    if let Some(allowed) = arr_of(smap, "enum")
        && !matches_enum(value, allowed)
    {
        let joined = allowed
            .iter()
            .map(safe_quote)
            .collect::<Vec<_>>()
            .join(", ");
        let qv = safe_quote(value);
        errors.push(format!(
            "{path}: invalid value {qv} (expected one of {joined})"
        ));
    }
    if let Some(exp_ty) = str_of(smap, "type") {
        let act_ty = json_type_of(value);
        let ok =
            act_ty == exp_ty || (exp_ty == "integer" && json_integer_f64(Some(value)).is_some());
        if !ok {
            errors.push(format!("{path}: expected {exp_ty}, got {act_ty}"));
            return;
        }
    }
    match value {
        Value::Object(obj) => validate_object_schema(obj, smap, path, cache, errors),
        Value::Array(arr) => validate_array_schema(arr, smap, path, cache, errors),
        Value::String(s) => validate_string_schema(s, smap, path, cache, errors),
        Value::Number(num) => {
            if let Some(min_n) = smap.get("minimum").and_then(Value::as_number)
                && let (Some(vf), Some(mf)) = (num.as_f64(), min_n.as_f64())
                && vf < mf
            {
                let (ms, vs) = (format_js_number(min_n), format_js_number(num));
                errors.push(format!("{path}: must be at least {ms}, got {vs}"));
            }
        }
        _ => {}
    }
}

fn validate_object_schema(
    obj: &Map<String, Value>,
    schema: &Map<String, Value>,
    path: &str,
    cache: &PatternCache,
    errors: &mut ErrorList,
) {
    if let Some(required) = arr_of(schema, "required") {
        for req in required.iter().filter_map(Value::as_str) {
            if !obj.contains_key(req) {
                let q = safe_quote_str(req);
                errors.push(format!("{path}: missing required field {q}"));
            }
        }
    }
    let props = schema.get("properties").and_then(Value::as_object);
    let no_extra = schema.get("additionalProperties").and_then(Value::as_bool) == Some(false);
    for (k, v) in obj {
        if let Some(sub) = props.and_then(|p| p.get(k)) {
            validate_against_schema(v, sub, &property_path(path, k), cache, errors);
        } else if no_extra {
            errors.push(format!("{path}: unexpected field {}", safe_quote_str(k)));
        }
    }
}

fn validate_array_schema(
    arr: &[Value],
    schema: &Map<String, Value>,
    path: &str,
    cache: &PatternCache,
    errors: &mut ErrorList,
) {
    if let Some(min_items) = json_integer_f64(schema.get("minItems"))
        && (arr.len() as f64) < min_items
    {
        let ms = num_str(schema, "minItems", min_items);
        let len = arr.len();
        errors.push(format!(
            "{path}: must have at least {ms} item(s), got {len}"
        ));
    }
    if schema.get("uniqueItems").and_then(Value::as_bool) == Some(true) {
        let (mut seen, mut set_bytes) = (HashSet::new(), 0usize);
        for (i, item) in arr.iter().enumerate() {
            let (key, bytes) = match canonical_key(item) {
                Ok(pair) => pair,
                Err(msg) => {
                    errors.push(format!("{path}[{i}]: {msg}"));
                    break;
                }
            };
            if seen.contains(&key) {
                errors.push(format!(
                    "{path}: items must be unique; duplicate at index {i}"
                ));
                continue;
            }
            set_bytes = set_bytes.saturating_add(bytes);
            if set_bytes > MAX_UNIQUE_SET_BYTES {
                let msg = format!(
                    "{path}: canonical uniqueness set exceeds {MAX_UNIQUE_SET_BYTES} byte limit"
                );
                errors.push(msg);
                break;
            }
            seen.insert(key);
        }
    }
    if let Some(item_schema) = schema.get("items") {
        for (i, item) in arr.iter().enumerate() {
            validate_against_schema(item, item_schema, &format!("{path}[{i}]"), cache, errors);
        }
    }
}

fn validate_string_schema(
    value: &str,
    schema: &Map<String, Value>,
    path: &str,
    cache: &PatternCache,
    errors: &mut ErrorList,
) {
    if let Some(min_len) = json_integer_f64(schema.get("minLength"))
        && (value.chars().count() as f64) < min_len
    {
        let ms = num_str(schema, "minLength", min_len);
        errors.push(format!("{path}: must have at least {ms} character(s)"));
    }
    if schema.get("visibleContent").and_then(Value::as_bool) == Some(true)
        && !has_visible_prose(value)
    {
        errors.push(format!("{path}: must contain a visible character"));
    }
    if let Some(pat) = str_of(schema, "pattern") {
        let matched = if pat == FINGERPRINT_SCHEMA_PATTERN {
            is_valid_fingerprint(value)
        } else {
            cache.get(pat).is_some_and(|re| re.is_match(value))
        };
        if !matched {
            let q = serde_json::to_string(pat).unwrap_or_else(|_| "\"\"".into());
            errors.push(format!("{path}: must match pattern {q}"));
        }
    }
}

fn collect_unchecked(v: &Value, schema: &Value, path: &str, cache: &PatternCache) -> Vec<String> {
    let mut errors = ErrorList::default();
    validate_against_schema(v, schema, path, cache, &mut errors);
    errors.into_vec()
}

fn is_js_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn check_forbidden_fields(
    finding: &Map<String, Value>,
    base: &str,
    verdict: &str,
    fields: &str,
    errors: &mut ErrorList,
) {
    for f in fields.split(' ') {
        if finding.contains_key(f) {
            let q = safe_quote_str(f);
            errors.push(format!("{base}: {verdict} finding must not contain {q}"));
        }
    }
}

fn validate_trace_kinds(trace: &[Value], base: &str, errors: &mut ErrorList) {
    if trace.len() == 1 {
        let kind = trace[0].as_object().and_then(|o| str_of(o, "kind"));
        if !matches!(kind, Some("entrypoint" | "sink")) {
            let m = "a one-line trace must be \"entrypoint\" or \"sink\"";
            errors.push(format!("{base}.trace[0].kind: {m}"));
        }
        return;
    }
    if trace.len() <= 1 {
        return;
    }
    let last = trace.len() - 1;
    let check_at = |idx: usize, expected: &str, errs: &mut ErrorList| {
        if !is_js_truthy(&trace[idx]) {
            return;
        }
        let kind = trace[idx].as_object().and_then(|o| o.get("kind"));
        if kind.and_then(Value::as_str) != Some(expected) {
            let q = safe_quote_opt(kind);
            errs.push(format!(
                "{base}.trace[{idx}].kind: must be \"{expected}\", got {q}"
            ));
        }
    };
    check_at(0, "entrypoint", errors);
    check_at(last, "sink", errors);
    for idx in 1..last {
        check_at(idx, "propagation", errors);
    }
}

fn validate_verdict_semantics(finding: &Map<String, Value>, base: &str, errors: &mut ErrorList) {
    match str_of(finding, "verdict") {
        Some("confirmed") => {
            let forb = "claimed_root_cause blockers validation_plan reason";
            check_forbidden_fields(finding, base, "confirmed", forb, errors);
            if !nested_str(finding, "execution", "observed_result").is_some_and(has_visible_prose) {
                let m = "confirmed finding requires a visible execution observed_result";
                errors.push(format!("{base}: {m}"));
            }
            if !nested_str(finding, "remediation", "strategy").is_some_and(has_visible_prose) {
                errors.push(format!(
                    "{base}: confirmed finding requires visible remediation"
                ));
            }
            if let Some(sev) = finding.get("severity").and_then(Value::as_object)
                && let (Some(ov), Some(imp)) = (
                    str_of(sev, "overall_severity"),
                    nested_str(sev, "impact", "score"),
                )
                && let (Some(or), Some(ir)) = (severity_rank(ov), severity_rank(imp))
                && or > ir
            {
                let q = safe_quote_str(imp);
                let m = format!("cannot exceed demonstrated impact {q}");
                errors.push(format!("{base}.severity.overall_severity: {m}"));
            }
        }
        Some("needs_validation") => {
            let forb = "severity execution remediation reason root_cause";
            check_forbidden_fields(finding, base, "needs_validation", forb, errors);
            let has_plan = ["local", "deployment"]
                .into_iter()
                .any(|k| nested_str(finding, "validation_plan", k).is_some_and(has_visible_prose));
            if !has_plan {
                let m = "requires at least one visible local or deployment plan";
                errors.push(format!("{base}.validation_plan: {m}"));
            }
        }
        Some("rejected") => {
            let forb = "severity execution remediation blockers validation_plan root_cause";
            check_forbidden_fields(finding, base, "rejected", forb, errors);
        }
        _ => {}
    }
}

pub fn collect_finding_semantic_errors(findings: &Value) -> Vec<String> {
    let mut errors = ErrorList::default();
    let Some(items) = findings.as_array() else {
        return errors.into_vec();
    };
    let (mut fps, mut prev_fp) = (HashMap::<&str, usize>::new(), None::<&str>);
    for (index, item) in items.iter().enumerate() {
        if errors.is_full() {
            break;
        }
        let Some(finding) = item.as_object() else {
            continue;
        };
        let base = format!("$[{index}]");
        if let Some(fp) = str_of(finding, "fingerprint") {
            if let Some(&prev_idx) = fps.get(fp) {
                errors.push(format!(
                    "{base}.fingerprint: duplicate of $[{prev_idx}].fingerprint"
                ));
            } else {
                fps.insert(fp, index);
            }
            if prev_fp.is_some_and(|p| cmp_utf16(p, fp) == Ordering::Greater) {
                let m = "findings must be sorted lexicographically";
                errors.push(format!("{base}.fingerprint: {m}"));
            }
            prev_fp = Some(fp);
        }
        let path_msg = "must be a safe repository-relative source path";
        for field in ["trace", "evidence"] {
            let Some(entries) = arr_of(finding, field) else {
                continue;
            };
            for (ei, ev) in entries.iter().enumerate() {
                let Some(entry) = ev.as_object() else {
                    continue;
                };
                if entry.contains_key("line")
                    && !json_integer_f64(entry.get("line")).is_some_and(|n| n >= 1.0)
                {
                    errors.push(format!(
                        "{base}.{field}[{ei}].line: must be a positive integer"
                    ));
                }
                if entry.contains_key("file") && !is_safe_relative_path(entry.get("file")) {
                    errors.push(format!("{base}.{field}[{ei}].file: {path_msg}"));
                }
            }
        }
        if let Some(changes) = finding
            .get("remediation")
            .and_then(Value::as_object)
            .and_then(|r| arr_of(r, "code_changes"))
        {
            for (ci, ch_val) in changes.iter().enumerate() {
                if let Some(ch) = ch_val.as_object()
                    && ch.contains_key("file_name")
                    && !is_safe_relative_path(ch.get("file_name"))
                {
                    let loc = format!("{base}.remediation.code_changes[{ci}].file_name");
                    errors.push(format!("{loc}: {path_msg}"));
                }
            }
        }
        if let Some(trace) = arr_of(finding, "trace") {
            validate_trace_kinds(trace, &base, &mut errors);
        }
        validate_verdict_semantics(finding, &base, &mut errors);
    }
    errors.into_vec()
}

pub fn validate_document(findings: &Value, schema: &Value) -> Vec<String> {
    let (mut schema_errors, mut cache) = (ErrorList::default(), PatternCache::new());
    check_schema_node(schema, "schema", 0, &mut schema_errors, &mut cache);
    let schema_errs = schema_errors.into_vec();
    if !schema_errs.is_empty() {
        return schema_errs;
    }
    let limit_errors = collect_data_limit_errors(findings, "$");
    if !limit_errors.is_empty() {
        return limit_errors;
    }
    let mut errors = ErrorList::default();
    errors.extend(collect_unchecked(findings, schema, "$", &cache));
    if !errors.is_full() {
        errors.extend(collect_finding_semantic_errors(findings));
    }
    errors.into_vec()
}

pub fn enforce_json_text_limits(contents: &str) -> Result<(), String> {
    struct Frame {
        is_array: bool,
        expects_item: bool,
        items: usize,
    }
    let (mut containers, mut in_str, mut esc) = (Vec::<Frame>::new(), false, false);
    let mark = |stack: &mut [Frame]| -> Result<(), String> {
        if let Some(f) = stack.last_mut()
            && f.is_array
            && f.expects_item
        {
            f.expects_item = false;
            f.items += 1;
            if f.items > MAX_COLLECTION_ITEMS {
                return Err(format!(
                    "input exceeds {MAX_COLLECTION_ITEMS} item array limit"
                ));
            }
        }
        Ok(())
    };
    for ch in contents.chars() {
        if in_str {
            match (esc, ch) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => {
                mark(&mut containers)?;
                in_str = true;
            }
            '[' | '{' => {
                mark(&mut containers)?;
                if containers.len() >= MAX_NESTING_DEPTH {
                    return Err(format!(
                        "input exceeds {MAX_NESTING_DEPTH} level nesting depth limit"
                    ));
                }
                let is_array = ch == '[';
                containers.push(Frame {
                    is_array,
                    expects_item: is_array,
                    items: 0,
                });
            }
            ']' | '}' => {
                containers.pop();
            }
            ',' => {
                if let Some(f) = containers.last_mut()
                    && f.is_array
                {
                    f.expects_item = true;
                }
            }
            _ if !is_js_whitespace(ch) => mark(&mut containers)?,
            _ => {}
        }
    }
    Ok(())
}

fn parse_and_check_schema(raw: &str) -> Result<Value, String> {
    enforce_json_text_limits(raw)?;
    let schema: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let errs = collect_data_limit_errors(&schema, "schema");
    let errs = if errs.is_empty() {
        collect_schema_errors(&schema)
    } else {
        errs
    };
    if !errs.is_empty() {
        return Err(format!(
            "unsupported or invalid report schema:\n{}",
            errs.join("\n")
        ));
    }
    Ok(schema)
}

pub fn load_embedded_schema() -> Result<Value, String> {
    parse_and_check_schema(EMBEDDED_REPORT_SCHEMA)
}

pub fn run_findings(
    file: &Path,
    schema_path: Option<&Path>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let schema = match schema_path {
        Some(path) => read_file_within_limit(path).and_then(|raw| parse_and_check_schema(&raw)),
        None => load_embedded_schema(),
    };
    let schema = match schema {
        Ok(val) => val,
        Err(err) => {
            let _ = writeln!(stderr, "Failed to load report-schema.json: {err}");
            return 1;
        }
    };
    let contents = match read_file_within_limit(file) {
        Ok(text) => text,
        Err(reason) => {
            let _ = writeln!(stderr, "Failed to read findings JSON: {reason}");
            return 1;
        }
    };
    let findings: Value = match enforce_json_text_limits(&contents)
        .and_then(|()| serde_json::from_str(&contents).map_err(|_| "invalid JSON syntax".into()))
    {
        Ok(val) => val,
        Err(reason) => {
            let _ = writeln!(stderr, "Failed to parse findings JSON: {reason}");
            return 1;
        }
    };
    let errors = validate_document(&findings, &schema);
    for msg in &errors {
        let _ = writeln!(stderr, "ERROR: {msg}");
    }
    if !errors.is_empty() {
        let cap = if errors.len() == MAX_VALIDATION_ERRORS {
            format!("; output capped at {MAX_VALIDATION_ERRORS}")
        } else {
            String::new()
        };
        let _ = writeln!(stderr, "FAIL: {} validation error(s){cap}", errors.len());
        return 1;
    }
    let count = findings.as_array().map_or(0, Vec::len);
    let _ = writeln!(stdout, "PASS: {count} findings valid");
    0
}
