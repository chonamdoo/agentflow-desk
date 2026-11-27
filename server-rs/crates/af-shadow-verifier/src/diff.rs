pub mod http_diff;
pub mod redact;
pub mod timestamp;
pub mod ws_diff;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::cassette::{VolatileFieldRule, is_forbidden_volatile_path};
use crate::diff::redact::format_json_preview;
use crate::diff::timestamp::is_iso_timestamp;

pub use crate::diff::http_diff::{compare_http_responses, compare_http_responses_with_options};
pub use crate::diff::ws_diff::{compare_ws_transcripts, compare_ws_transcripts_with_options};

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

pub(crate) struct DiffContext<'a> {
    pub case_id: &'a str,
    pub volatile: &'a BTreeMap<String, VolatileFieldRule>,
    pub visited_volatile: BTreeSet<String>,
    pub reported_paths: BTreeSet<String>,
    pub mismatches: Vec<Mismatch>,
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

pub(crate) fn make_mismatch(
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

fn satisfies_volatile_rule(value: &Value, rule: VolatileFieldRule) -> bool {
    match rule {
        VolatileFieldRule::NumberNonNegative => is_non_negative_number(value),
        VolatileFieldRule::NonEmptyString => is_non_empty_string(value),
        VolatileFieldRule::IsoTimestamp => is_iso_timestamp(value),
    }
}

fn exact_int(n: &serde_json::Number) -> Option<i128> {
    n.as_i64()
        .map(i128::from)
        .or_else(|| n.as_u64().map(i128::from))
}

fn int_equals_float(i: i128, f: f64) -> bool {
    if !f.is_finite() || f.fract() != 0.0 {
        return false;
    }
    let min_f = i128::MIN as f64;
    if !(min_f..-min_f).contains(&f) {
        return false;
    }
    let fi = f as i128;
    (fi as f64) == f && fi == i
}

fn numbers_equal(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    if a == b {
        return true;
    }
    match (exact_int(a), exact_int(b)) {
        (Some(ia), Some(ib)) => ia == ib,
        (Some(ia), None) => b.as_f64().is_some_and(|fb| int_equals_float(ia, fb)),
        (None, Some(ib)) => a.as_f64().is_some_and(|fa| int_equals_float(ib, fa)),
        (None, None) => a.as_f64() == b.as_f64(),
    }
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

pub(crate) fn diff_json_recursive(
    ctx: &mut DiffContext<'_>,
    path: &str,
    ws_rel_path: Option<&str>,
    legacy: &Value,
    candidate: &Value,
) {
    if let Some((matched_key, rule)) = lookup_volatile_rule(ctx.volatile, path, ws_rel_path) {
        ctx.visited_volatile.insert(matched_key.clone());
        if is_forbidden_volatile_path(path) || is_forbidden_volatile_path(&matched_key) {
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
                "forbidden_volatile_rule",
                path,
                "<forbidden>".to_string(),
                "<forbidden>".to_string(),
                "forbidden",
                "forbidden",
            ));
            return;
        }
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
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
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
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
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
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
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
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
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
                    ctx,
                    &child_path,
                    child_rel.as_deref(),
                    &a[idx],
                    &b[idx],
                );
            }
            if a.len() != b.len() {
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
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
                    (Some(va), Some(vb)) => {
                        diff_json_recursive(ctx, &child_path, child_rel.as_deref(), va, vb)
                    }
                    (Some(va), None) => {
                        ctx.reported_paths.insert(child_path.clone());
                        if let Some(rel) = &child_rel {
                            ctx.reported_paths.insert(rel.clone());
                        }
                        ctx.mismatches.push(make_mismatch(
                            ctx.case_id,
                            "missing_field",
                            &child_path,
                            format_json_preview(&child_path, va),
                            "<missing>".to_string(),
                            json_shape(va),
                            "missing",
                        ));
                    }
                    (None, Some(vb)) => {
                        ctx.reported_paths.insert(child_path.clone());
                        if let Some(rel) = &child_rel {
                            ctx.reported_paths.insert(rel.clone());
                        }
                        ctx.mismatches.push(make_mismatch(
                            ctx.case_id,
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
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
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

pub(crate) fn check_volatile_invariants(ctx: &mut DiffContext<'_>) {
    for vol_path in ctx.volatile.keys() {
        if is_forbidden_volatile_path(vol_path) {
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
                "forbidden_volatile_rule",
                vol_path,
                "<forbidden>".to_string(),
                "<forbidden>".to_string(),
                "forbidden",
                "forbidden",
            ));
            continue;
        }
        if !ctx.visited_volatile.contains(vol_path) && !ctx.reported_paths.contains(vol_path) {
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_equal_avoids_int_float_precision_loss() {
        let int_9007199254740993: serde_json::Number = serde_json::from_str("9007199254740993").unwrap();
        let float_9007199254740992: serde_json::Number = serde_json::from_str("9007199254740992.0").unwrap();
        assert!(!numbers_equal(&int_9007199254740993, &float_9007199254740992));

        let int_u64_max: serde_json::Number = serde_json::from_str("18446744073709551615").unwrap();
        let float_u64_next: serde_json::Number = serde_json::from_str("18446744073709551616.0").unwrap();
        assert!(!numbers_equal(&int_u64_max, &float_u64_next));

        let int_9007199254740992: serde_json::Number = serde_json::from_str("9007199254740992").unwrap();
        assert!(numbers_equal(&int_9007199254740992, &float_9007199254740992));

        let int_1: serde_json::Number = serde_json::from_str("1").unwrap();
        let float_1: serde_json::Number = serde_json::from_str("1.0").unwrap();
        assert!(numbers_equal(&int_1, &float_1));
    }
}
