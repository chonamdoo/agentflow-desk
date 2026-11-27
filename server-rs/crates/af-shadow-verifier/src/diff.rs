use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::cassette::VolatileFieldRule;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponseSnapshot {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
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

fn normalize_content_type(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split(';');
    let media = parts.next()?.trim().to_ascii_lowercase();
    if media.is_empty() {
        return None;
    }
    let mut params: Vec<String> = parts
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty() && p != "charset=utf-8")
        .collect();
    params.sort();
    if params.is_empty() {
        Some(media)
    } else {
        Some(format!("{media}; {}", params.join("; ")))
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

fn format_json_preview(value: &Value) -> String {
    let serialized = serde_json::to_string(value).unwrap_or_else(|_| "<unserializable>".to_string());
    truncate_preview(&serialized, 200)
}

fn format_bytes_preview(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "<empty>".to_string();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => truncate_preview(s, 200),
        Err(_) => format!("<{} bytes>", bytes.len()),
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
    if let Some(u) = num.as_u64() {
        let _ = u;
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

fn is_iso_timestamp(value: &Value) -> bool {
    let Some(s) = value.as_str() else {
        return false;
    };
    if s.is_empty() {
        return false;
    }
    let Some((date_part, time_part)) = s.split_once('T') else {
        return false;
    };
    let date_digits = date_part.bytes().filter(|b| b.is_ascii_digit()).count();
    let date_valid_chars = date_part
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'-');
    let time_digits = time_part.bytes().filter(|b| b.is_ascii_digit()).count();
    let time_valid_chars = time_part.bytes().all(|b| {
        b.is_ascii_digit() || matches!(b, b':' | b'.' | b'Z' | b'+' | b'-')
    });
    date_valid_chars && time_valid_chars && date_digits >= 4 && time_digits >= 2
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
) -> Option<VolatileFieldRule> {
    if let Some(rule) = volatile.get(path) {
        return Some(*rule);
    }
    if let Some(rel) = ws_relative_path {
        return volatile.get(rel).copied();
    }
    None
}

fn diff_json_recursive(
    case_id: &str,
    path: &str,
    ws_rel_path: Option<&str>,
    legacy: &Value,
    candidate: &Value,
    volatile: &BTreeMap<String, VolatileFieldRule>,
    mismatches: &mut Vec<Mismatch>,
) {
    if let Some(rule) = lookup_volatile_rule(volatile, path, ws_rel_path) {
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
                format_json_preview(legacy),
                format_json_preview(candidate),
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
                    format_json_preview(legacy),
                    format_json_preview(candidate),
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
                        mismatches,
                    ),
                    (Some(va), None) => mismatches.push(make_mismatch(
                        case_id,
                        "missing_field",
                        &child_path,
                        format_json_preview(va),
                        "<missing>".to_string(),
                        json_shape(va),
                        "missing",
                    )),
                    (None, Some(vb)) => mismatches.push(make_mismatch(
                        case_id,
                        "extra_field",
                        &child_path,
                        "<missing>".to_string(),
                        format_json_preview(vb),
                        "missing",
                        json_shape(vb),
                    )),
                    (None, None) => {}
                }
            }
        }
        (a, b) => {
            mismatches.push(make_mismatch(
                case_id,
                "type_mismatch",
                path,
                format_json_preview(a),
                format_json_preview(b),
                json_shape(a),
                json_shape(b),
            ));
        }
    }
}

pub fn compare_http_responses(
    case_id: &str,
    legacy: &HttpResponseSnapshot,
    candidate: &HttpResponseSnapshot,
    volatile: &BTreeMap<String, VolatileFieldRule>,
) -> Vec<Mismatch> {
    let mut mismatches = Vec::new();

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

    let legacy_ct = normalize_content_type(legacy.content_type.as_deref());
    let candidate_ct = normalize_content_type(candidate.content_type.as_deref());
    if legacy_ct != candidate_ct {
        let legacy_str = legacy_ct.unwrap_or_else(|| "<none>".to_string());
        let candidate_str = candidate_ct.unwrap_or_else(|| "<none>".to_string());
        mismatches.push(make_mismatch(
            case_id,
            "content_type",
            "$content-type",
            legacy_str.clone(),
            candidate_str.clone(),
            &legacy_str,
            &candidate_str,
        ));
    }

    if legacy.body.is_empty() && candidate.body.is_empty() {
        return mismatches;
    }

    let legacy_json = serde_json::from_slice::<Value>(&legacy.body);
    let candidate_json = serde_json::from_slice::<Value>(&candidate.body);
    match (legacy_json, candidate_json) {
        (Ok(lv), Ok(cv)) => {
            diff_json_recursive(case_id, "$", None, &lv, &cv, volatile, &mut mismatches);
        }
        (Ok(lv), Err(_)) => {
            mismatches.push(make_mismatch(
                case_id,
                "body",
                "$",
                format_json_preview(&lv),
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
                format_json_preview(&cv),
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
        }
    }

    mismatches
}

pub fn compare_ws_transcripts(
    case_id: &str,
    legacy: &[WsFrameSnapshot],
    candidate: &[WsFrameSnapshot],
    volatile: &BTreeMap<String, VolatileFieldRule>,
) -> Vec<Mismatch> {
    let mut mismatches = Vec::new();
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
                    &mut mismatches,
                );
            }
            (Ok(lv), Err(_)) => {
                mismatches.push(make_mismatch(
                    case_id,
                    "ws_frame_text",
                    &frame_path,
                    format_json_preview(&lv),
                    truncate_preview(&cf.text, 200),
                    "json",
                    "text",
                ));
            }
            (Err(_), Ok(cv)) => {
                mismatches.push(make_mismatch(
                    case_id,
                    "ws_frame_text",
                    &frame_path,
                    truncate_preview(&lf.text, 200),
                    format_json_preview(&cv),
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
                        truncate_preview(&lf.text, 200),
                        truncate_preview(&cf.text, 200),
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

    mismatches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_snapshot(status: u16, json: &str) -> HttpResponseSnapshot {
        HttpResponseSnapshot {
            status,
            content_type: Some("application/json".to_string()),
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
            r#"{"uptimeSec":true,"instanceId":"","timestamp":"not-iso"}"#,
        );
        let type_err =
            compare_http_responses("case-vol-types", &legacy, &bool_candidate, &volatile);
        assert_eq!(type_err.len(), 3);
    }

    #[test]
    fn volatile_rule_also_fails_when_legacy_is_invalid() {
        let mut volatile = BTreeMap::new();
        volatile.insert(
            "$.uptimeSec".to_string(),
            VolatileFieldRule::NumberNonNegative,
        );
        let bad_legacy = json_snapshot(200, r#"{"uptimeSec":-1}"#);
        let good_candidate = json_snapshot(200, r#"{"uptimeSec":1}"#);
        let mismatches =
            compare_http_responses("case-bad-legacy", &bad_legacy, &good_candidate, &volatile);
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, "$.uptimeSec");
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

    #[test]
    fn content_type_charset_utf8_normalizes_cleanly_while_media_mismatch_fails() {
        let legacy = HttpResponseSnapshot {
            status: 200,
            content_type: Some("application/json; charset=UTF-8".to_string()),
            body: br#"{"ok":true}"#.to_vec(),
        };
        let same_media = HttpResponseSnapshot {
            status: 200,
            content_type: Some("application/json".to_string()),
            body: br#"{"ok":true}"#.to_vec(),
        };
        assert!(compare_http_responses("ct-ok", &legacy, &same_media, &BTreeMap::new()).is_empty());

        let diff_media = HttpResponseSnapshot {
            status: 200,
            content_type: Some("text/plain".to_string()),
            body: br#"{"ok":true}"#.to_vec(),
        };
        let mismatches =
            compare_http_responses("ct-diff", &legacy, &diff_media, &BTreeMap::new());
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].kind, "content_type");
    }
}
