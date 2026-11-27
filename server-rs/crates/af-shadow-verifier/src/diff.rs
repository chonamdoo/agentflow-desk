use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::cassette::{VolatileFieldRule, is_forbidden_volatile_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponseSnapshot {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpResponseSnapshot {
    pub fn content_type(&self) -> Option<&str> {
        self.headers.get("content-type").map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HeaderCompareOptions {
    pub method: Option<String>,
    pub legacy_host: Option<String>,
    pub candidate_host: Option<String>,
    pub legacy_port: Option<u16>,
    pub candidate_port: Option<u16>,
    pub normalize_host_port: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WsFrameSnapshot {
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mismatch {
    pub case_id: String,
    pub kind: String,
    pub path: String,
    pub legacy: String,
    pub candidate: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffReport {
    pub ok: bool,
    pub total: usize,
    pub matched: usize,
    pub mismatched: usize,
    pub mismatches: Vec<Mismatch>,
    pub fingerprints: BTreeMap<String, usize>,
}

impl DiffReport {
    pub fn build(total: usize, mismatched_cases: usize, mismatches: Vec<Mismatch>) -> Self {
        let mut fingerprints = BTreeMap::new();
        for mismatch in &mismatches {
            *fingerprints
                .entry(mismatch.fingerprint.clone())
                .or_insert(0) += 1;
        }
        let matched = total.saturating_sub(mismatched_cases);
        Self {
            ok: mismatched_cases == 0 && mismatches.is_empty(),
            total,
            matched,
            mismatched: mismatched_cases,
            mismatches,
            fingerprints,
        }
    }
}

pub fn compute_fingerprint(
    kind: &str,
    path: &str,
    legacy_shape: &str,
    candidate_shape: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(b"\0");
    hasher.update(path.as_bytes());
    hasher.update(b"\0");
    hasher.update(legacy_shape.as_bytes());
    hasher.update(b"\0");
    hasher.update(candidate_shape.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn sha256_short_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(12);
    for byte in digest.iter().take(6) {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn make_mismatch(
    case_id: &str,
    kind: &str,
    path: &str,
    legacy: String,
    candidate: String,
    legacy_shape: &str,
    candidate_shape: &str,
) -> Mismatch {
    let fingerprint = compute_fingerprint(kind, path, legacy_shape, candidate_shape);
    Mismatch {
        case_id: case_id.to_string(),
        kind: kind.to_string(),
        path: path.to_string(),
        legacy,
        candidate,
        fingerprint,
    }
}

fn json_shape(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("passwd")
        || lower.contains("apikey")
        || lower.contains("api_key")
        || lower.contains("private_key")
        || lower.contains("authorization")
        || lower.contains("cookie")
        || lower.contains("credential")
        || lower.contains("ticket")
}

fn path_has_sensitive_segment(path: &str) -> bool {
    path.split(['.', '[', ']'])
        .map(|seg| seg.trim_matches('"'))
        .any(|seg| !seg.is_empty() && seg != "$" && is_sensitive_key(seg))
}

fn redacted_marker(raw: &str) -> String {
    format!("[REDACTED sha256:{}]", sha256_short_hex(raw.as_bytes()))
}

fn redact_json_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if is_sensitive_key(k) {
                    let serialized = serde_json::to_string(v).unwrap_or_default();
                    out.insert(k.clone(), Value::String(redacted_marker(&serialized)));
                } else {
                    out.insert(k.clone(), redact_json_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_json_value).collect()),
        other => other.clone(),
    }
}

fn format_json_preview(path: &str, value: &Value) -> String {
    if path_has_sensitive_segment(path) {
        let serialized = serde_json::to_string(value).unwrap_or_default();
        return redacted_marker(&serialized);
    }
    let redacted = redact_json_value(value);
    let serialized =
        serde_json::to_string(&redacted).unwrap_or_else(|_| "<unserializable>".to_string());
    truncate_preview(&serialized, 200)
}

fn redact_sensitive_text(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.contains("bearer ")
        || lower.contains("token=")
        || lower.contains("ticket=")
        || lower.contains("password=")
        || lower.contains("secret=")
        || lower.contains("codeden_token_")
    {
        return redacted_marker(text);
    }
    truncate_preview(text, 200)
}

fn format_bytes_preview(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "<empty>".to_string();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => redact_sensitive_text(s),
        Err(_) => format!("<{} bytes sha256:{}>", bytes.len(), sha256_short_hex(bytes)),
    }
}

fn redact_header_preview(name: &str, value: &str) -> String {
    if name == "set-cookie" {
        return redacted_marker(value);
    }
    if name == "location" {
        return redact_sensitive_text(value);
    }
    truncate_preview(value, 200)
}

fn is_simple_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn format_child_path(parent: &str, key: &str) -> String {
    if is_simple_key(key) {
        format!("{parent}.{key}")
    } else {
        let escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
        format!("{parent}[\"{escaped}\"]")
    }
}

fn is_non_negative_number(value: &Value) -> bool {
    let Some(num) = value.as_number() else {
        return false;
    };
    if num.as_u64().is_some() {
        return true;
    }
    if let Some(i) = num.as_i64() {
        return i >= 0;
    }
    match num.as_f64() {
        Some(f) => f.is_finite() && f >= 0.0,
        None => false,
    }
}

fn is_non_empty_string(value: &Value) -> bool {
    match value.as_str() {
        Some(s) => !s.trim().is_empty(),
        None => false,
    }
}

fn parse_two_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 2 || !bytes[0].is_ascii_digit() || !bytes[1].is_ascii_digit() {
        return None;
    }
    Some((u32::from(bytes[0] - b'0')) * 10 + u32::from(bytes[1] - b'0'))
}

fn parse_four_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 4 || !bytes.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut val = 0u32;
    for &b in bytes {
        val = val * 10 + u32::from(b - b'0');
    }
    Some(val)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = year.is_multiple_of(4)
                && (!year.is_multiple_of(100) || year.is_multiple_of(400));
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

fn is_iso_timestamp(value: &Value) -> bool {
    let Some(s) = value.as_str() else {
        return false;
    };
    let bytes = s.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    let Some(year) = parse_four_digits(&bytes[0..4]) else {
        return false;
    };
    if bytes[4] != b'-' {
        return false;
    }
    let Some(month) = parse_two_digits(&bytes[5..7]) else {
        return false;
    };
    if !(1..=12).contains(&month) || bytes[7] != b'-' {
        return false;
    }
    let Some(day) = parse_two_digits(&bytes[8..10]) else {
        return false;
    };
    if day < 1 || day > days_in_month(year, month) || bytes[10] != b'T' {
        return false;
    }
    let Some(hour) = parse_two_digits(&bytes[11..13]) else {
        return false;
    };
    if hour > 23 || bytes[13] != b':' {
        return false;
    }
    let Some(minute) = parse_two_digits(&bytes[14..16]) else {
        return false;
    };
    if minute > 59 || bytes[16] != b':' {
        return false;
    }
    let Some(second) = parse_two_digits(&bytes[17..19]) else {
        return false;
    };
    if second > 59 {
        return false;
    }

    let mut pos = 19;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let frac_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        let frac_len = pos - frac_start;
        if !(1..=9).contains(&frac_len) {
            return false;
        }
    }

    let rest = &bytes[pos..];
    if rest == b"Z" {
        return true;
    }
    if rest.len() == 6 && (rest[0] == b'+' || rest[0] == b'-') && rest[3] == b':' {
        let Some(tz_hour) = parse_two_digits(&rest[1..3]) else {
            return false;
        };
        let Some(tz_min) = parse_two_digits(&rest[4..6]) else {
            return false;
        };
        return tz_hour <= 23 && tz_min <= 59;
    }
    false
}

fn satisfies_volatile_rule(value: &Value, rule: VolatileFieldRule) -> bool {
    match rule {
        VolatileFieldRule::NumberNonNegative => is_non_negative_number(value),
        VolatileFieldRule::NonEmptyString => is_non_empty_string(value),
        VolatileFieldRule::IsoTimestamp => is_iso_timestamp(value),
    }
}

fn numbers_equal(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    if a == b {
        return true;
    }
    if let (Some(ia), Some(ib)) = (a.as_i64(), b.as_i64()) {
        return ia == ib;
    }
    if let (Some(ua), Some(ub)) = (a.as_u64(), b.as_u64()) {
        return ua == ub;
    }
    if let (Some(fa), Some(fb)) = (a.as_f64(), b.as_f64()) {
        return fa == fb;
    }
    false
}

fn lookup_volatile_rule(
    volatile: &BTreeMap<String, VolatileFieldRule>,
    path: &str,
    ws_relative_path: Option<&str>,
) -> Option<(String, VolatileFieldRule)> {
    if let Some(rule) = volatile.get(path) {
        return Some((path.to_string(), *rule));
    }
    if let Some(rel) = ws_relative_path
        && let Some(rule) = volatile.get(rel)
    {
        return Some((rel.to_string(), *rule));
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn diff_json_recursive(
    case_id: &str,
    path: &str,
    ws_rel_path: Option<&str>,
    legacy: &Value,
    candidate: &Value,
    volatile: &BTreeMap<String, VolatileFieldRule>,
    visited_volatile: &mut BTreeSet<String>,
    reported_paths: &mut BTreeSet<String>,
    mismatches: &mut Vec<Mismatch>,
) {
    if let Some((matched_key, rule)) = lookup_volatile_rule(volatile, path, ws_rel_path) {
        visited_volatile.insert(matched_key);
        let legacy_ok = satisfies_volatile_rule(legacy, rule);
        let candidate_ok = satisfies_volatile_rule(candidate, rule);
        if !legacy_ok || !candidate_ok {
            let legacy_shape = if legacy_ok {
                json_shape(legacy).to_string()
            } else {
                format!("invalid:{}", json_shape(legacy))
            };
            let candidate_shape = if candidate_ok {
                json_shape(candidate).to_string()
            } else {
                format!("invalid:{}", json_shape(candidate))
            };
            mismatches.push(make_mismatch(
                case_id,
                "volatile_rule",
                path,
                format_json_preview(path, legacy),
                format_json_preview(path, candidate),
                &legacy_shape,
                &candidate_shape,
            ));
        }
        return;
    }

    match (legacy, candidate) {
        (Value::Null, Value::Null) => {}
        (Value::Bool(a), Value::Bool(b)) => {
            if a != b {
                mismatches.push(make_mismatch(
                    case_id,
                    "json_diff",
                    path,
                    a.to_string(),
                    b.to_string(),
                    "boolean",
                    "boolean",
                ));
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            if !numbers_equal(a, b) {
                mismatches.push(make_mismatch(
                    case_id,
                    "json_diff",
                    path,
                    a.to_string(),
                    b.to_string(),
                    "number",
                    "number",
                ));
            }
        }
        (Value::String(a), Value::String(b)) => {
            if a != b {
                mismatches.push(make_mismatch(
                    case_id,
                    "json_diff",
                    path,
                    format_json_preview(path, legacy),
                    format_json_preview(path, candidate),
                    "string",
                    "string",
                ));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            let shared = a.len().min(b.len());
            for idx in 0..shared {
                let child_path = format!("{path}[{idx}]");
                let child_rel = ws_rel_path.map(|r| format!("{r}[{idx}]"));
                diff_json_recursive(
                    case_id,
                    &child_path,
                    child_rel.as_deref(),
                    &a[idx],
                    &b[idx],
                    volatile,
                    visited_volatile,
                    reported_paths,
                    mismatches,
                );
            }
            if a.len() != b.len() {
                mismatches.push(make_mismatch(
                    case_id,
                    "array_length",
                    path,
                    a.len().to_string(),
                    b.len().to_string(),
                    "array",
                    "array",
                ));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            let mut keys = BTreeSet::new();
            for key in a.keys() {
                keys.insert(key.as_str());
            }
            for key in b.keys() {
                keys.insert(key.as_str());
            }
            for key in keys {
                let child_path = format_child_path(path, key);
                let child_rel = ws_rel_path.map(|r| format_child_path(r, key));
                match (a.get(key), b.get(key)) {
                    (Some(va), Some(vb)) => diff_json_recursive(
                        case_id,
                        &child_path,
                        child_rel.as_deref(),
                        va,
                        vb,
                        volatile,
                        visited_volatile,
                        reported_paths,
                        mismatches,
                    ),
                    (Some(va), None) => {
                        reported_paths.insert(child_path.clone());
                        if let Some(rel) = &child_rel {
                            reported_paths.insert(rel.clone());
                        }
                        mismatches.push(make_mismatch(
                            case_id,
                            "missing_field",
                            &child_path,
                            format_json_preview(&child_path, va),
                            "<missing>".to_string(),
                            json_shape(va),
                            "missing",
                        ));
                    }
                    (None, Some(vb)) => {
                        reported_paths.insert(child_path.clone());
                        if let Some(rel) = &child_rel {
                            reported_paths.insert(rel.clone());
                        }
                        mismatches.push(make_mismatch(
                            case_id,
                            "extra_field",
                            &child_path,
                            "<missing>".to_string(),
                            format_json_preview(&child_path, vb),
                            "missing",
                            json_shape(vb),
                        ));
                    }
                    (None, None) => {}
                }
            }
        }
        (a, b) => {
            mismatches.push(make_mismatch(
                case_id,
                "type_mismatch",
                path,
                format_json_preview(path, a),
                format_json_preview(path, b),
                json_shape(a),
                json_shape(b),
            ));
        }
    }
}

fn check_volatile_invariants(
    case_id: &str,
    volatile: &BTreeMap<String, VolatileFieldRule>,
    visited_volatile: &BTreeSet<String>,
    reported_paths: &BTreeSet<String>,
    mismatches: &mut Vec<Mismatch>,
) {
    for vol_path in volatile.keys() {
        if is_forbidden_volatile_path(vol_path) {
            mismatches.push(make_mismatch(
                case_id,
                "forbidden_volatile_rule",
                vol_path,
                "<forbidden>".to_string(),
                "<forbidden>".to_string(),
                "forbidden",
                "forbidden",
            ));
            continue;
        }
        if !visited_volatile.contains(vol_path) && !reported_paths.contains(vol_path) {
            mismatches.push(make_mismatch(
                case_id,
                "volatile_missing",
                vol_path,
                "<missing>".to_string(),
                "<missing>".to_string(),
                "missing",
                "missing",
            ));
        }
    }
}

fn normalize_csp(raw: &str, options: &HeaderCompareOptions) -> String {
    let mut normalized = raw.trim().to_string();
    if !options.normalize_host_port {
        return normalized;
    }
    for host in [&options.legacy_host, &options.candidate_host]
        .into_iter()
        .flatten()
    {
        if !host.is_empty() {
            normalized = normalized
                .replace(&format!("ws://{host}"), "ws://<target-host>")
                .replace(&format!("wss://{host}"), "wss://<target-host>");
        }
    }
    normalized
}

fn normalize_set_cookie_for_port(raw: &str, port: Option<u16>, normalize: bool) -> String {
    let trimmed = raw.trim().to_string();
    if !normalize {
        return trimmed;
    }
    let Some(p) = port else {
        return trimmed;
    };
    trimmed
        .replace(&format!("codeden_token_{p}="), "codeden_token_<port>=")
        .replace(&format!("codeden_session_{p}="), "codeden_session_<port>=")
}

fn compare_header_value(
    case_id: &str,
    header_name: &str,
    legacy_val: Option<String>,
    candidate_val: Option<String>,
    mismatches: &mut Vec<Mismatch>,
) {
    if legacy_val != candidate_val {
        let legacy_str = legacy_val
            .as_deref()
            .map(|v| redact_header_preview(header_name, v))
            .unwrap_or_else(|| "<none>".to_string());
        let candidate_str = candidate_val
            .as_deref()
            .map(|v| redact_header_preview(header_name, v))
            .unwrap_or_else(|| "<none>".to_string());
        let legacy_shape = if legacy_val.is_some() {
            "present"
        } else {
            "none"
        };
        let candidate_shape = if candidate_val.is_some() {
            "present"
        } else {
            "none"
        };
        let kind = if header_name == "content-type" {
            "content_type"
        } else {
            "header"
        };
        mismatches.push(make_mismatch(
            case_id,
            kind,
            &format!("${header_name}"),
            legacy_str,
            candidate_str,
            legacy_shape,
            candidate_shape,
        ));
    }
}

fn compare_http_headers(
    case_id: &str,
    legacy: &HttpResponseSnapshot,
    candidate: &HttpResponseSnapshot,
    volatile: &BTreeMap<String, VolatileFieldRule>,
    options: &HeaderCompareOptions,
    mismatches: &mut Vec<Mismatch>,
) {
    let legacy_ct = legacy
        .headers
        .get("content-type")
        .map(|s| s.trim().to_string());
    let candidate_ct = candidate
        .headers
        .get("content-type")
        .map(|s| s.trim().to_string());
    compare_header_value(case_id, "content-type", legacy_ct, candidate_ct, mismatches);

    let legacy_csp = legacy
        .headers
        .get("content-security-policy")
        .map(|s| normalize_csp(s, options));
    let candidate_csp = candidate
        .headers
        .get("content-security-policy")
        .map(|s| normalize_csp(s, options));
    compare_header_value(
        case_id,
        "content-security-policy",
        legacy_csp,
        candidate_csp,
        mismatches,
    );

    let legacy_loc = legacy.headers.get("location").map(|s| s.trim().to_string());
    let candidate_loc = candidate
        .headers
        .get("location")
        .map(|s| s.trim().to_string());
    compare_header_value(case_id, "location", legacy_loc, candidate_loc, mismatches);

    let legacy_cookie = legacy
        .headers
        .get("set-cookie")
        .map(|s| normalize_set_cookie_for_port(s, options.legacy_port, options.normalize_host_port));
    let candidate_cookie = candidate
        .headers
        .get("set-cookie")
        .map(|s| {
            normalize_set_cookie_for_port(s, options.candidate_port, options.normalize_host_port)
        });
    compare_header_value(
        case_id,
        "set-cookie",
        legacy_cookie,
        candidate_cookie,
        mismatches,
    );

    if options
        .method
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("HEAD"))
    {
        let legacy_cl = legacy
            .headers
            .get("content-length")
            .map(|s| s.trim().to_string());
        let candidate_cl = candidate
            .headers
            .get("content-length")
            .map(|s| s.trim().to_string());
        if volatile.is_empty() {
            compare_header_value(
                case_id,
                "content-length",
                legacy_cl,
                candidate_cl,
                mismatches,
            );
        } else {
            let legacy_nonzero = legacy_cl
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok())
                .map(|n| n > 0);
            let candidate_nonzero = candidate_cl
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok())
                .map(|n| n > 0);
            if legacy_nonzero != candidate_nonzero {
                mismatches.push(make_mismatch(
                    case_id,
                    "header",
                    "$content-length",
                    legacy_cl.unwrap_or_else(|| "<none>".to_string()),
                    candidate_cl.unwrap_or_else(|| "<none>".to_string()),
                    "content_length",
                    "content_length",
                ));
            }
        }
    }
}

pub fn compare_http_responses_with_options(
    case_id: &str,
    legacy: &HttpResponseSnapshot,
    candidate: &HttpResponseSnapshot,
    volatile: &BTreeMap<String, VolatileFieldRule>,
    options: &HeaderCompareOptions,
) -> Vec<Mismatch> {
    let mut mismatches = Vec::new();
    let mut visited_volatile = BTreeSet::new();
    let mut reported_paths = BTreeSet::new();

    if legacy.status != candidate.status {
        let legacy_str = legacy.status.to_string();
        let candidate_str = candidate.status.to_string();
        mismatches.push(make_mismatch(
            case_id,
            "status",
            "$status",
            legacy_str.clone(),
            candidate_str.clone(),
            &legacy_str,
            &candidate_str,
        ));
    }

    compare_http_headers(
        case_id,
        legacy,
        candidate,
        volatile,
        options,
        &mut mismatches,
    );

    if legacy.body.is_empty() && candidate.body.is_empty() {
        let is_head = options
            .method
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("HEAD"));
        if !is_head {
            check_volatile_invariants(
                case_id,
                volatile,
                &visited_volatile,
                &reported_paths,
                &mut mismatches,
            );
        } else {
            for vol_path in volatile.keys() {
                if is_forbidden_volatile_path(vol_path) {
                    mismatches.push(make_mismatch(
                        case_id,
                        "forbidden_volatile_rule",
                        vol_path,
                        "<forbidden>".to_string(),
                        "<forbidden>".to_string(),
                        "forbidden",
                        "forbidden",
                    ));
                }
            }
        }
        return mismatches;
    }

    let legacy_json = serde_json::from_slice::<Value>(&legacy.body);
    let candidate_json = serde_json::from_slice::<Value>(&candidate.body);
    match (legacy_json, candidate_json) {
        (Ok(lv), Ok(cv)) => {
            diff_json_recursive(
                case_id,
                "$",
                None,
                &lv,
                &cv,
                volatile,
                &mut visited_volatile,
                &mut reported_paths,
                &mut mismatches,
            );
            check_volatile_invariants(
                case_id,
                volatile,
                &visited_volatile,
                &reported_paths,
                &mut mismatches,
            );
        }
        (Ok(lv), Err(_)) => {
            mismatches.push(make_mismatch(
                case_id,
                "body",
                "$",
                format_json_preview("$", &lv),
                format_bytes_preview(&candidate.body),
                "json",
                "non_json",
            ));
        }
        (Err(_), Ok(cv)) => {
            mismatches.push(make_mismatch(
                case_id,
                "body",
                "$",
                format_bytes_preview(&legacy.body),
                format_json_preview("$", &cv),
                "non_json",
                "json",
            ));
        }
        (Err(_), Err(_)) => {
            if legacy.body != candidate.body {
                mismatches.push(make_mismatch(
                    case_id,
                    "body",
                    "$",
                    format_bytes_preview(&legacy.body),
                    format_bytes_preview(&candidate.body),
                    "bytes",
                    "bytes",
                ));
            }
            check_volatile_invariants(
                case_id,
                volatile,
                &visited_volatile,
                &reported_paths,
                &mut mismatches,
            );
        }
    }

    mismatches
}

pub fn compare_http_responses(
    case_id: &str,
    legacy: &HttpResponseSnapshot,
    candidate: &HttpResponseSnapshot,
    volatile: &BTreeMap<String, VolatileFieldRule>,
) -> Vec<Mismatch> {
    compare_http_responses_with_options(
        case_id,
        legacy,
        candidate,
        volatile,
        &HeaderCompareOptions::default(),
    )
}

pub fn compare_ws_transcripts(
    case_id: &str,
    legacy: &[WsFrameSnapshot],
    candidate: &[WsFrameSnapshot],
    volatile: &BTreeMap<String, VolatileFieldRule>,
) -> Vec<Mismatch> {
    let mut mismatches = Vec::new();
    let mut visited_volatile = BTreeSet::new();
    let mut reported_paths = BTreeSet::new();
    let shared = legacy.len().min(candidate.len());

    for idx in 0..shared {
        let lf = &legacy[idx];
        let cf = &candidate[idx];
        let frame_path = format!("$[{idx}]");

        if lf.kind != cf.kind {
            mismatches.push(make_mismatch(
                case_id,
                "ws_frame_kind",
                &format!("{frame_path}.kind"),
                lf.kind.clone(),
                cf.kind.clone(),
                &lf.kind,
                &cf.kind,
            ));
            continue;
        }

        let legacy_json = serde_json::from_str::<Value>(&lf.text);
        let candidate_json = serde_json::from_str::<Value>(&cf.text);
        match (legacy_json, candidate_json) {
            (Ok(lv), Ok(cv)) => {
                diff_json_recursive(
                    case_id,
                    &frame_path,
                    Some("$"),
                    &lv,
                    &cv,
                    volatile,
                    &mut visited_volatile,
                    &mut reported_paths,
                    &mut mismatches,
                );
            }
            (Ok(lv), Err(_)) => {
                mismatches.push(make_mismatch(
                    case_id,
                    "ws_frame_text",
                    &frame_path,
                    format_json_preview(&frame_path, &lv),
                    redact_sensitive_text(&cf.text),
                    "json",
                    "text",
                ));
            }
            (Err(_), Ok(cv)) => {
                mismatches.push(make_mismatch(
                    case_id,
                    "ws_frame_text",
                    &frame_path,
                    redact_sensitive_text(&lf.text),
                    format_json_preview(&frame_path, &cv),
                    "text",
                    "json",
                ));
            }
            (Err(_), Err(_)) => {
                if lf.text != cf.text {
                    mismatches.push(make_mismatch(
                        case_id,
                        "ws_frame_text",
                        &frame_path,
                        redact_sensitive_text(&lf.text),
                        redact_sensitive_text(&cf.text),
                        "text",
                        "text",
                    ));
                }
            }
        }
    }

    if legacy.len() != candidate.len() {
        mismatches.push(make_mismatch(
            case_id,
            "ws_frame_count",
            "$",
            legacy.len().to_string(),
            candidate.len().to_string(),
            "frame_count",
            "frame_count",
        ));
    }

    check_volatile_invariants(
        case_id,
        volatile,
        &visited_volatile,
        &reported_paths,
        &mut mismatches,
    );

    mismatches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_snapshot(status: u16, json: &str) -> HttpResponseSnapshot {
        let mut headers = BTreeMap::new();
        headers.insert("content-type".to_string(), "application/json".to_string());
        HttpResponseSnapshot {
            status,
            headers,
            body: json.as_bytes().to_vec(),
        }
    }

    #[test]
    fn status_mismatch_fails_with_fingerprint() {
        let legacy = json_snapshot(200, r#"{"ok":true}"#);
        let candidate = json_snapshot(404, r#"{"ok":true}"#);
        let mismatches = compare_http_responses("case-status", &legacy, &candidate, &BTreeMap::new());
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].kind, "status");
        assert_eq!(mismatches[0].legacy, "200");
        assert_eq!(mismatches[0].candidate, "404");
        assert_eq!(mismatches[0].fingerprint.len(), 64);
        assert!(mismatches[0]
            .fingerprint
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    }

    #[test]
    fn nested_json_field_diff_reports_exact_jsonpath() {
        let legacy = json_snapshot(200, r#"{"meta":{"version":"1.2.3"},"items":[{"key":"a"}]}"#);
        let candidate = json_snapshot(200, r#"{"meta":{"version":"0.0.0"},"items":[{"key":"b"}]}"#);
        let mismatches = compare_http_responses("case-nested", &legacy, &candidate, &BTreeMap::new());
        assert_eq!(mismatches.len(), 2);
        let paths: Vec<&str> = mismatches.iter().map(|m| m.path.as_str()).collect();
        assert!(paths.contains(&"$.meta.version"));
        assert!(paths.contains(&"$.items[0].key"));
    }

    #[test]
    fn volatile_rules_accept_valid_differences_and_reject_invalid_values() {
        let mut volatile = BTreeMap::new();
        volatile.insert(
            "$.uptimeSec".to_string(),
            VolatileFieldRule::NumberNonNegative,
        );
        volatile.insert("$.instanceId".to_string(), VolatileFieldRule::NonEmptyString);
        volatile.insert("$.timestamp".to_string(), VolatileFieldRule::IsoTimestamp);

        let legacy = json_snapshot(
            200,
            r#"{"uptimeSec":12.5,"instanceId":"inst-a","timestamp":"2026-11-27T11:30:34Z"}"#,
        );
        let valid_candidate = json_snapshot(
            200,
            r#"{"uptimeSec":0,"instanceId":"inst-b","timestamp":"2026-11-27T11:31:00.123+09:00"}"#,
        );
        let ok = compare_http_responses("case-vol-ok", &legacy, &valid_candidate, &volatile);
        assert!(ok.is_empty());

        let negative_candidate = json_snapshot(
            200,
            r#"{"uptimeSec":-0.1,"instanceId":"inst-b","timestamp":"2026-11-27T11:31:00Z"}"#,
        );
        let neg_err =
            compare_http_responses("case-vol-neg", &legacy, &negative_candidate, &volatile);
        assert_eq!(neg_err.len(), 1);
        assert_eq!(neg_err[0].path, "$.uptimeSec");
        assert_eq!(neg_err[0].kind, "volatile_rule");

        let bool_candidate = json_snapshot(
            200,
            r#"{"uptimeSec":true,"instanceId":"","timestamp":"2026T12"}"#,
        );
        let type_err =
            compare_http_responses("case-vol-types", &legacy, &bool_candidate, &volatile);
        assert_eq!(type_err.len(), 3);
    }

    #[test]
    fn iso_timestamp_enforces_strict_calendar_and_clock_bounds() {
        let mut volatile = BTreeMap::new();
        volatile.insert("$.ts".to_string(), VolatileFieldRule::IsoTimestamp);
        let good = json_snapshot(200, r#"{"ts":"2024-02-29T23:59:59.999Z"}"#);
        assert!(compare_http_responses("leap", &good, &good, &volatile).is_empty());

        for bad in [
            "2026T12",
            "2026-02-29T12:00:00Z",
            "2026-13-01T12:00:00Z",
            "2026-11-27T24:00:00Z",
            "2026-11-27T12:60:00Z",
            "2026-11-27T12:00:00",
            "2026-11-27T12:00:00.Z",
            "2026-11-27T12:00:00+25:00",
        ] {
            let snap = json_snapshot(200, &format!(r#"{{"ts":"{bad}"}}"#));
            let mismatches = compare_http_responses("bad-ts", &good, &snap, &volatile);
            assert_eq!(mismatches.len(), 1, "expected rejection for {bad}");
            assert_eq!(mismatches[0].kind, "volatile_rule");
        }
    }

    #[test]
    fn volatile_rule_fails_when_missing_on_both_responses_or_on_error_fields() {
        let mut missing_vol = BTreeMap::new();
        missing_vol.insert("$.uptimeSec".to_string(), VolatileFieldRule::NumberNonNegative);
        let both_missing = json_snapshot(200, r#"{"ok":true}"#);
        let mismatches =
            compare_http_responses("vol-missing", &both_missing, &both_missing, &missing_vol);
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].kind, "volatile_missing");
        assert_eq!(mismatches[0].path, "$.uptimeSec");

        let mut error_vol = BTreeMap::new();
        error_vol.insert("$.error.code".to_string(), VolatileFieldRule::NonEmptyString);
        let err_snap = json_snapshot(401, r#"{"error":{"code":"unauthorized"}}"#);
        let forbidden = compare_http_responses("vol-err", &err_snap, &err_snap, &error_vol);
        assert!(forbidden.iter().any(|m| m.kind == "forbidden_volatile_rule"));
    }

    #[test]
    fn exact_content_type_and_security_headers_are_compared() {
        let mut legacy = json_snapshot(200, r#"{"ok":true}"#);
        legacy.headers.insert(
            "content-type".to_string(),
            "text/plain; charset=UTF-8".to_string(),
        );
        legacy.headers.insert(
            "content-security-policy".to_string(),
            "default-src 'self'; connect-src 'self' ws://127.0.0.1:4100 wss://127.0.0.1:4100"
                .to_string(),
        );
        legacy.headers.insert(
            "set-cookie".to_string(),
            "codeden_token_4100=secret-tok; Path=/; HttpOnly".to_string(),
        );

        let mut same = json_snapshot(200, r#"{"ok":true}"#);
        same.headers.insert(
            "content-type".to_string(),
            "text/plain; charset=UTF-8".to_string(),
        );
        same.headers.insert(
            "content-security-policy".to_string(),
            "default-src 'self'; connect-src 'self' ws://127.0.0.1:4200 wss://127.0.0.1:4200"
                .to_string(),
        );
        same.headers.insert(
            "set-cookie".to_string(),
            "codeden_token_4200=secret-tok; Path=/; HttpOnly".to_string(),
        );

        let opts = HeaderCompareOptions {
            method: Some("GET".to_string()),
            legacy_host: Some("127.0.0.1:4100".to_string()),
            candidate_host: Some("127.0.0.1:4200".to_string()),
            legacy_port: Some(4100),
            candidate_port: Some(4200),
            normalize_host_port: true,
        };
        assert!(
            compare_http_responses_with_options("hdr-ok", &legacy, &same, &BTreeMap::new(), &opts)
                .is_empty()
        );

        let mut bad_charset = same.clone();
        bad_charset
            .headers
            .insert("content-type".to_string(), "text/plain".to_string());
        bad_charset
            .headers
            .remove("content-security-policy");
        let mismatches = compare_http_responses_with_options(
            "hdr-diff",
            &legacy,
            &bad_charset,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(mismatches.len(), 2);
    }

    #[test]
    fn head_content_length_mismatch_fails() {
        let mut legacy = HttpResponseSnapshot {
            status: 200,
            headers: BTreeMap::new(),
            body: Vec::new(),
        };
        legacy
            .headers
            .insert("content-length".to_string(), "128".to_string());
        let mut candidate = legacy.clone();
        candidate
            .headers
            .insert("content-length".to_string(), "0".to_string());
        let opts = HeaderCompareOptions {
            method: Some("HEAD".to_string()),
            ..Default::default()
        };
        let mismatches = compare_http_responses_with_options(
            "head-cl",
            &legacy,
            &candidate,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, "$content-length");
    }

    #[test]
    fn sensitive_fields_are_redacted_in_mismatch_previews() {
        let legacy = json_snapshot(200, r#"{"apiKey":"CANARY_SECRET_1"}"#);
        let candidate = json_snapshot(200, r#"{"apiKey":"CANARY_SECRET_2"}"#);
        let mismatches =
            compare_http_responses("secret-diff", &legacy, &candidate, &BTreeMap::new());
        assert_eq!(mismatches.len(), 1);
        assert!(!mismatches[0].legacy.contains("CANARY_SECRET_1"));
        assert!(!mismatches[0].candidate.contains("CANARY_SECRET_2"));
        assert!(mismatches[0].legacy.starts_with("[REDACTED sha256:"));
        assert_ne!(mismatches[0].legacy, mismatches[0].candidate);
    }

    #[test]
    fn ws_frame_divergence_and_volatile_checks() {
        let mut volatile = BTreeMap::new();
        volatile.insert("$.ts".to_string(), VolatileFieldRule::IsoTimestamp);

        let legacy = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"event":"ready","ts":"2026-11-27T11:30:34Z"}"#.to_string(),
        }];
        let matching_candidate = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"event":"ready","ts":"2026-11-27T11:35:00Z"}"#.to_string(),
        }];
        assert!(
            compare_ws_transcripts("ws-ok", &legacy, &matching_candidate, &volatile).is_empty()
        );

        let divergent_candidate = vec![
            WsFrameSnapshot {
                kind: "text".to_string(),
                text: r#"{"event":"error","ts":"2026-11-27T11:35:00Z"}"#.to_string(),
            },
            WsFrameSnapshot {
                kind: "text".to_string(),
                text: r#"{"extra":1}"#.to_string(),
            },
        ];
        let mismatches =
            compare_ws_transcripts("ws-diff", &legacy, &divergent_candidate, &volatile);
        assert_eq!(mismatches.len(), 2);
        assert_eq!(mismatches[0].path, "$[0].event");
        assert_eq!(mismatches[1].kind, "ws_frame_count");
    }
}
