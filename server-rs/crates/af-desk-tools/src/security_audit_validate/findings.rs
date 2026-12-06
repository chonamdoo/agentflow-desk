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

fn severity_rank(score: &str) -> Option<usize> {
    "informational low medium high critical"
        .split(' ')
        .position(|s| s == score)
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
    let quote = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    match value {
        Value::Null => append_canonical(out, "null"),
        Value::Bool(b) => append_canonical(out, if *b { "boolean:true" } else { "boolean:false" }),
        Value::String(s) => append_canonical(out, &format!("string:{}", quote(s))),
        Value::Number(n) => append_canonical(out, &format!("number:{}", format_js_number(n))),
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
                append_canonical(out, &format!("{}:", quote(key)))?;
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
    let mut stack = vec![(left, right, 0usize)];
    while let Some((a, b, depth)) = stack.pop() {
        if depth > MAX_NESTING_DEPTH {
            return false;
        }
        match (a, b) {
            (Value::Array(la), Value::Array(rb)) if la.len() == rb.len() => {
                stack.extend(la.iter().zip(rb).map(|(x, y)| (x, y, depth + 1)));
            }
            (Value::Object(lo), Value::Object(ro)) if lo.len() == ro.len() => {
                for (k, lv) in lo {
                    let Some(rv) = ro.get(k) else { return false };
                    stack.push((lv, rv, depth + 1));
                }
            }
            (Value::Array(_) | Value::Object(_), _) | (_, Value::Array(_) | Value::Object(_)) => {
                return false;
            }
            _ => {
                if js_prim(a).zip(js_prim(b)).is_none_or(|(x, y)| x != y) {
                    return false;
                }
            }
        }
    }
    true
}

pub fn collect_data_limit_errors(value: &Value, location: &str) -> Vec<String> {
    enum Seg<'a> {
        Root(&'a str),
        Idx(usize),
        Key(&'a str),
    }
    enum Iter<'a> {
        Arr(std::iter::Enumerate<std::slice::Iter<'a, Value>>),
        Obj(serde_json::map::Iter<'a>),
    }
    let is_c = |v: &Value| v.is_array() || v.is_object();
    fn to_iter(v: &Value) -> Option<Iter<'_>> {
        match v {
            Value::Array(a) => Some(Iter::Arr(a.iter().enumerate())),
            Value::Object(m) => Some(Iter::Obj(m.iter())),
            _ => None,
        }
    }
    let Some(root_iter) = to_iter(value) else {
        return Vec::new();
    };
    if let Some(a) = value.as_array()
        && a.len() > MAX_COLLECTION_ITEMS
    {
        let msg = format!("{location}: exceeds {MAX_COLLECTION_ITEMS} item array limit");
        return vec![escape_unsafe_diagnostic_characters(&msg)];
    }
    let mut stack = vec![(Seg::Root(location), root_iter)];
    while let Some((_, iter)) = stack.last_mut() {
        let next = match iter {
            Iter::Arr(it) => it.find(|(_, v)| is_c(v)).map(|(i, v)| (Seg::Idx(i), v)),
            Iter::Obj(it) => it.find(|(_, v)| is_c(v)).map(|(k, v)| (Seg::Key(k), v)),
        };
        let Some((seg, child)) = next else {
            stack.pop();
            continue;
        };
        let lim = if stack.len() + 1 > MAX_NESTING_DEPTH {
            Some(format!(
                "exceeds {MAX_NESTING_DEPTH} level nesting depth limit"
            ))
        } else if child
            .as_array()
            .is_some_and(|a| a.len() > MAX_COLLECTION_ITEMS)
        {
            Some(format!("exceeds {MAX_COLLECTION_ITEMS} item array limit"))
        } else {
            None
        };
        if let Some(suffix) = lim {
            let mut loc = String::new();
            for s in stack.iter().map(|(s, _)| s).chain(std::iter::once(&seg)) {
                match s {
                    Seg::Root(r) => loc.push_str(r),
                    Seg::Idx(i) => loc.push_str(&format!("[{i}]")),
                    Seg::Key(k) => loc = property_path(&loc, k),
                }
            }
            let msg = format!("{loc}: {suffix}");
            return vec![escape_unsafe_diagnostic_characters(&msg)];
        }
        if let Some(ci) = to_iter(child) {
            stack.push((seg, ci));
        }
    }
    Vec::new()
}

fn check_schema(node: &Value, p: &str, depth: usize, e: &mut ErrorList, c: &mut PatternCache) {
    if e.is_full() {
        return;
    }
    if depth > MAX_NESTING_DEPTH {
        e.push(format!(
            "{p}: exceeds {MAX_NESTING_DEPTH} level nesting depth limit"
        ));
        return;
    }
    let Some(map) = node.as_object() else {
        e.push(format!("{p}: schema must be an object"));
        return;
    };
    for key in map.keys() {
        if !SUPPORTED_KEYWORDS.split(' ').any(|s| s == key) {
            e.push(format!(
                "{p}: unsupported schema keyword {}",
                safe_quote_str(key)
            ));
        }
    }
    for kw in ["$comment", "description"] {
        if map.get(kw).is_some_and(|v| !v.is_string()) {
            e.push(format!("{p}.{kw}: expected string"));
        }
    }
    if let Some(val) = map.get("type")
        && !val
            .as_str()
            .is_some_and(|t| SUPPORTED_TYPES.split(' ').any(|s| s == t))
    {
        e.push(format!("{p}.type: unsupported type {}", safe_quote(val)));
    }
    if let Some(props) = map.get("properties") {
        match props.as_object() {
            None => e.push(format!("{p}.properties: expected object")),
            Some(pm) => {
                let base = format!("{p}.properties");
                for (k, sub) in pm {
                    check_schema(sub, &property_path(&base, k), depth + 1, e, c);
                }
            }
        }
    }
    if let Some(req) = map.get("required") {
        match req.as_array() {
            Some(arr) if arr.iter().all(Value::is_string) => {
                let uniq: HashSet<_> = arr.iter().filter_map(Value::as_str).collect();
                if uniq.len() != arr.len() {
                    e.push(format!("{p}.required: entries must be unique"));
                }
            }
            _ => e.push(format!("{p}.required: expected an array of strings")),
        }
    }
    for (kw, msg) in [
        ("additionalProperties", "only boolean values are supported"),
        ("uniqueItems", "expected boolean"),
    ] {
        if map.get(kw).is_some_and(|v| !v.is_boolean()) {
            e.push(format!("{p}.{kw}: {msg}"));
        }
    }
    if let Some(en) = map.get("enum") {
        match en.as_array() {
            Some(arr) if !arr.is_empty() => {
                let mut seen = HashSet::new();
                for v in arr {
                    match canonical_key(v) {
                        Err(msg) => {
                            e.push(format!("{p}.enum: {msg}"));
                            break;
                        }
                        Ok((k, _)) if !seen.contains(&k) => {
                            seen.insert(k);
                        }
                        Ok(_) => {
                            e.push(format!("{p}.enum: entries must be unique"));
                            break;
                        }
                    }
                }
            }
            _ => e.push(format!("{p}.enum: expected a non-empty array")),
        }
    }
    if let Some(items) = map.get("items") {
        check_schema(items, &format!("{p}.items"), depth + 1, e, c);
    }
    for kw in ["minItems", "minLength"] {
        if map
            .get(kw)
            .is_some_and(|v| !json_integer_f64(Some(v)).is_some_and(|n| n >= 0.0))
        {
            e.push(format!("{p}.{kw}: expected a non-negative integer"));
        }
    }
    if map
        .get("minimum")
        .is_some_and(|v| !v.as_f64().is_some_and(f64::is_finite))
    {
        e.push(format!("{p}.minimum: expected a finite number"));
    }
    if let Some(val) = map.get("pattern") {
        match val.as_str() {
            None => e.push(format!("{p}.pattern: expected string")),
            Some(pat) if pat != FINGERPRINT_SCHEMA_PATTERN && !c.contains_key(pat) => {
                if let Ok(re) = MiniRegex::new_strict(pat) {
                    c.insert(pat.into(), re);
                } else {
                    e.push(format!("{p}.pattern: invalid regular expression"));
                }
            }
            Some(_) => {}
        }
    }
    if let Some(val) = map.get("visibleContent") {
        match val.as_bool() {
            None => e.push(format!("{p}.visibleContent: expected boolean")),
            Some(true) if str_of(map, "type") != Some("string") => {
                e.push(format!("{p}.visibleContent: requires type \"string\""));
            }
            _ => {}
        }
    }
    if let Some(one_of) = map.get("oneOf") {
        match one_of.as_array() {
            Some(arr) if !arr.is_empty() => {
                for (i, b) in arr.iter().enumerate() {
                    check_schema(b, &format!("{p}.oneOf[{i}]"), depth + 1, e, c);
                }
            }
            _ => e.push(format!("{p}.oneOf: expected a non-empty array")),
        }
    }
}

pub fn collect_schema_errors(schema: &Value) -> Vec<String> {
    let (mut e, mut c) = (ErrorList::default(), PatternCache::new());
    check_schema(schema, "schema", 0, &mut e, &mut c);
    e.into_vec()
}

fn validate_node(value: &Value, schema: &Value, path: &str, c: &PatternCache, e: &mut ErrorList) {
    if e.is_full() {
        return;
    }
    let Some(smap) = schema.as_object() else {
        return;
    };
    if let Some(branches) = arr_of(smap, "oneOf") {
        let res: Vec<Vec<String>> = branches
            .iter()
            .map(|b| {
                let mut be = ErrorList::default();
                validate_node(value, b, path, c, &mut be);
                be.into_vec()
            })
            .collect();
        let pass = res.iter().filter(|r| r.is_empty()).count();
        if pass != 1 {
            e.push(format!(
                "{path}: must match exactly one schema in oneOf; matched {pass}"
            ));
            if pass == 0
                && let Some(obj) = value.as_object()
            {
                fn disc(b: &Value) -> Option<(&str, &Value)> {
                    let ps = b.as_object()?.get("properties")?.as_object()?;
                    ps.iter()
                        .find_map(|(k, s)| s.as_object()?.get("const").map(|x| (k.as_str(), x)))
                }
                let hits: Vec<usize> = branches
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| {
                        disc(b).is_some_and(|(k, x)| {
                            obj.get(k).is_some_and(|a| json_values_equal(a, x))
                        })
                    })
                    .map(|(i, _)| i)
                    .collect();
                if hits.len() == 1 {
                    e.extend(res[hits[0]].iter().cloned());
                }
            }
        }
    }
    if let Some(exp) = smap.get("const")
        && !json_values_equal(value, exp)
    {
        let (qe, qv) = (safe_quote(exp), safe_quote(value));
        e.push(format!("{path}: must equal {qe}, got {qv}"));
    }
    if let Some(allowed) = arr_of(smap, "enum") {
        let hit = match js_prim(value) {
            Some(p) => allowed.iter().any(|item| js_prim(item) == Some(p)),
            None => allowed.iter().any(|item| json_values_equal(value, item)),
        };
        if !hit {
            let joined: Vec<_> = allowed.iter().map(safe_quote).collect();
            let (qv, al) = (safe_quote(value), joined.join(", "));
            e.push(format!("{path}: invalid value {qv} (expected one of {al})"));
        }
    }
    if let Some(exp_ty) = str_of(smap, "type") {
        let act_ty = json_type_of(value);
        let is_int = exp_ty == "integer" && json_integer_f64(Some(value)).is_some();
        if act_ty != exp_ty && !is_int {
            e.push(format!("{path}: expected {exp_ty}, got {act_ty}"));
            return;
        }
    }
    match value {
        Value::Object(obj) => {
            if let Some(req) = arr_of(smap, "required") {
                for r in req
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|r| !obj.contains_key(*r))
                {
                    e.push(format!(
                        "{path}: missing required field {}",
                        safe_quote_str(r)
                    ));
                }
            }
            let props = smap.get("properties").and_then(Value::as_object);
            let no_extra = smap.get("additionalProperties").and_then(Value::as_bool) == Some(false);
            for (k, v) in obj {
                if let Some(sub) = props.and_then(|p| p.get(k)) {
                    validate_node(v, sub, &property_path(path, k), c, e);
                } else if no_extra {
                    e.push(format!("{path}: unexpected field {}", safe_quote_str(k)));
                }
            }
        }
        Value::Array(arr) => validate_array(arr, smap, path, c, e),
        Value::String(s) => {
            if let Some(min_len) = json_integer_f64(smap.get("minLength"))
                && (s.chars().count() as f64) < min_len
            {
                let ms = num_str(smap, "minLength", min_len);
                e.push(format!("{path}: must have at least {ms} character(s)"));
            }
            if smap.get("visibleContent").and_then(Value::as_bool) == Some(true)
                && !has_visible_prose(s)
            {
                e.push(format!("{path}: must contain a visible character"));
            }
            if let Some(pat) = str_of(smap, "pattern") {
                let ok = if pat == FINGERPRINT_SCHEMA_PATTERN {
                    is_valid_fingerprint(s)
                } else {
                    c.get(pat).is_some_and(|re| re.is_match(s))
                };
                if !ok {
                    let q = serde_json::to_string(pat).unwrap_or_else(|_| "\"\"".into());
                    e.push(format!("{path}: must match pattern {q}"));
                }
            }
        }
        Value::Number(num) => {
            if let Some(min_n) = smap.get("minimum").and_then(Value::as_number)
                && let (Some(vf), Some(mf)) = (num.as_f64(), min_n.as_f64())
                && vf < mf
            {
                let (ms, vs) = (format_js_number(min_n), format_js_number(num));
                e.push(format!("{path}: must be at least {ms}, got {vs}"));
            }
        }
        _ => {}
    }
}

fn validate_array(
    arr: &[Value],
    schema: &Map<String, Value>,
    path: &str,
    c: &PatternCache,
    e: &mut ErrorList,
) {
    if let Some(min_items) = json_integer_f64(schema.get("minItems"))
        && (arr.len() as f64) < min_items
    {
        let (ms, len) = (num_str(schema, "minItems", min_items), arr.len());
        e.push(format!(
            "{path}: must have at least {ms} item(s), got {len}"
        ));
    }
    if schema.get("uniqueItems").and_then(Value::as_bool) == Some(true) {
        let (mut seen, mut set_bytes) = (HashSet::new(), 0usize);
        for (i, item) in arr.iter().enumerate() {
            let (key, bytes) = match canonical_key(item) {
                Ok(pair) => pair,
                Err(msg) => {
                    e.push(format!("{path}[{i}]: {msg}"));
                    break;
                }
            };
            if seen.contains(&key) {
                e.push(format!(
                    "{path}: items must be unique; duplicate at index {i}"
                ));
                continue;
            }
            set_bytes = set_bytes.saturating_add(bytes);
            if set_bytes > MAX_UNIQUE_SET_BYTES {
                let lim = MAX_UNIQUE_SET_BYTES;
                e.push(format!(
                    "{path}: canonical uniqueness set exceeds {lim} byte limit"
                ));
                break;
            }
            seen.insert(key);
        }
    }
    if let Some(item_schema) = schema.get("items") {
        for (i, item) in arr.iter().enumerate() {
            validate_node(item, item_schema, &format!("{path}[{i}]"), c, e);
        }
    }
}

fn check_forbidden_fields(
    f: &Map<String, Value>,
    base: &str,
    v: &str,
    list: &str,
    e: &mut ErrorList,
) {
    for k in list.split(' ').filter(|k| f.contains_key(*k)) {
        let q = safe_quote_str(k);
        e.push(format!("{base}: {v} finding must not contain {q}"));
    }
}

fn validate_trace_kinds(trace: &[Value], base: &str, errors: &mut ErrorList) {
    if trace.len() == 1 {
        let kind = trace[0].as_object().and_then(|o| str_of(o, "kind"));
        if !matches!(kind, Some("entrypoint" | "sink")) {
            let m = "a one-line trace must be \"entrypoint\" or \"sink\"";
            errors.push(format!("{base}.trace[0].kind: {m}"));
        }
    } else if trace.len() > 1 {
        let last = trace.len() - 1;
        let check_at = |idx: usize, expected: &str, errs: &mut ErrorList| {
            let v = &trace[idx];
            if matches!(v, Value::Null | Value::Bool(false))
                || v.as_f64() == Some(0.0)
                || v.as_str() == Some("")
            {
                return;
            }
            let kind = v.as_object().and_then(|o| o.get("kind"));
            if kind.and_then(Value::as_str) != Some(expected) {
                let q = safe_quote_opt(kind);
                let loc = format!("{base}.trace[{idx}].kind");
                errs.push(format!("{loc}: must be \"{expected}\", got {q}"));
            }
        };
        check_at(0, "entrypoint", errors);
        check_at(last, "sink", errors);
        for idx in 1..last {
            check_at(idx, "propagation", errors);
        }
    }
}

fn validate_verdict_semantics(finding: &Map<String, Value>, base: &str, errors: &mut ErrorList) {
    match str_of(finding, "verdict") {
        Some("confirmed") => {
            check_forbidden_fields(
                finding,
                base,
                "confirmed",
                "claimed_root_cause blockers validation_plan reason",
                errors,
            );
            if !nested_str(finding, "execution", "observed_result").is_some_and(has_visible_prose) {
                let m = "confirmed finding requires a visible execution observed_result";
                errors.push(format!("{base}: {m}"));
            }
            if !nested_str(finding, "remediation", "strategy").is_some_and(has_visible_prose) {
                let m = "confirmed finding requires visible remediation";
                errors.push(format!("{base}: {m}"));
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
                errors.push(format!(
                    "{base}.severity.overall_severity: cannot exceed demonstrated impact {q}"
                ));
            }
        }
        Some("needs_validation") => {
            check_forbidden_fields(
                finding,
                base,
                "needs_validation",
                "severity execution remediation reason root_cause",
                errors,
            );
            let ok = ["local", "deployment"]
                .into_iter()
                .any(|k| nested_str(finding, "validation_plan", k).is_some_and(has_visible_prose));
            if !ok {
                let m = "requires at least one visible local or deployment plan";
                errors.push(format!("{base}.validation_plan: {m}"));
            }
        }
        Some("rejected") => {
            let f = "severity execution remediation blockers validation_plan root_cause";
            check_forbidden_fields(finding, base, "rejected", f, errors);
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
            if let Some(&pi) = fps.get(fp) {
                errors.push(format!(
                    "{base}.fingerprint: duplicate of $[{pi}].fingerprint"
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
                    let loc = format!("{base}.{field}[{ei}].line");
                    errors.push(format!("{loc}: must be a positive integer"));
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
    check_schema(schema, "schema", 0, &mut schema_errors, &mut cache);
    let schema_errs = schema_errors.into_vec();
    if !schema_errs.is_empty() {
        return schema_errs;
    }
    let limit_errors = collect_data_limit_errors(findings, "$");
    if !limit_errors.is_empty() {
        return limit_errors;
    }
    let mut errors = ErrorList::default();
    validate_node(findings, schema, "$", &cache, &mut errors);
    if !errors.is_full() {
        errors.extend(collect_finding_semantic_errors(findings));
    }
    errors.into_vec()
}

pub fn enforce_json_text_limits(contents: &str) -> Result<(), String> {
    let (mut containers, mut in_str, mut esc) = (Vec::<(bool, bool, usize)>::new(), false, false);
    let mark = |stack: &mut [(bool, bool, usize)]| -> Result<(), String> {
        if let Some(f) = stack.last_mut()
            && f.0
            && f.1
        {
            f.1 = false;
            f.2 += 1;
            if f.2 > MAX_COLLECTION_ITEMS {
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
                let is_arr = ch == '[';
                containers.push((is_arr, is_arr, 0));
            }
            ']' | '}' => {
                containers.pop();
            }
            ',' => {
                if let Some(f) = containers.last_mut()
                    && f.0
                {
                    f.1 = true;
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
    let mut errs = collect_data_limit_errors(&schema, "schema");
    if errs.is_empty() {
        errs = collect_schema_errors(&schema);
    }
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

fn load_and_parse(file: &Path, schema_path: Option<&Path>) -> Result<(Value, Value), String> {
    let schema = match schema_path {
        Some(p) => read_file_within_limit(p).and_then(|raw| parse_and_check_schema(&raw)),
        None => load_embedded_schema(),
    }
    .map_err(|e| format!("Failed to load report-schema.json: {e}"))?;
    let contents =
        read_file_within_limit(file).map_err(|r| format!("Failed to read findings JSON: {r}"))?;
    enforce_json_text_limits(&contents)
        .map_err(|r| format!("Failed to parse findings JSON: {r}"))?;
    let findings = serde_json::from_str(&contents)
        .map_err(|_| "Failed to parse findings JSON: invalid JSON syntax".to_string())?;
    Ok((findings, schema))
}

pub fn run_findings(
    file: &Path,
    schema_path: Option<&Path>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let (findings, schema) = match load_and_parse(file, schema_path) {
        Ok(pair) => pair,
        Err(msg) => {
            let _ = writeln!(stderr, "{msg}");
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
