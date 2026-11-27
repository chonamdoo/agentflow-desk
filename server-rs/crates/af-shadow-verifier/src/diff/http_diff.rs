use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::cassette::{VolatileFieldRule, is_forbidden_volatile_path};
use crate::diff::redact::{format_bytes_preview, format_json_preview, redact_header_preview};
use crate::diff::{
    HeaderCompareOptions, HttpResponseSnapshot, Mismatch, check_volatile_invariants,
    diff_json_recursive, make_mismatch,
};

fn normalize_csp_for_host(raw: &str, own_host: Option<&str>, normalize: bool) -> String {
    let trimmed = raw.trim().to_string();
    if !normalize {
        return trimmed;
    }
    let Some(host) = own_host.filter(|h| !h.is_empty()) else {
        return trimmed;
    };
    trimmed
        .replace(&format!("ws://{host}"), "ws://<normalized_host>")
        .replace(&format!("wss://{host}"), "wss://<normalized_host>")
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

    let legacy_csp = legacy.headers.get("content-security-policy").map(|s| {
        normalize_csp_for_host(
            s,
            options.legacy_host.as_deref(),
            options.normalize_host_port,
        )
    });
    let candidate_csp = candidate.headers.get("content-security-policy").map(|s| {
        normalize_csp_for_host(
            s,
            options.candidate_host.as_deref(),
            options.normalize_host_port,
        )
    });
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
    let candidate_cookie = candidate.headers.get("set-cookie").map(|s| {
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
        compare_header_value(
            case_id,
            "content-length",
            legacy_cl,
            candidate_cl,
            mismatches,
        );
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

    compare_http_headers(case_id, legacy, candidate, options, &mut mismatches);

    let is_head = options
        .method
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("HEAD"));

    if legacy.body.is_empty() && candidate.body.is_empty() {
        if is_head {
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
        } else {
            check_volatile_invariants(
                case_id,
                volatile,
                &visited_volatile,
                &reported_paths,
                &mut mismatches,
            );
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
    fn catches_upstream_host_leak_in_candidate_csp() {
        let mut legacy = json_snapshot(200, r#"{"ok":true}"#);
        legacy.headers.insert(
            "content-security-policy".to_string(),
            "default-src 'self'; connect-src 'self' ws://127.0.0.1:4100 wss://127.0.0.1:4100"
                .to_string(),
        );
        let mut leaked_candidate = json_snapshot(200, r#"{"ok":true}"#);
        leaked_candidate.headers.insert(
            "content-security-policy".to_string(),
            "default-src 'self'; connect-src 'self' ws://127.0.0.1:4100 wss://127.0.0.1:4100"
                .to_string(),
        );
        let opts = HeaderCompareOptions {
            method: Some("GET".to_string()),
            legacy_host: Some("127.0.0.1:4100".to_string()),
            candidate_host: Some("127.0.0.1:4200".to_string()),
            legacy_port: Some(4100),
            candidate_port: Some(4200),
            normalize_host_port: true,
        };
        let mismatches = compare_http_responses_with_options(
            "csp-leak",
            &legacy,
            &leaked_candidate,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, "$content-security-policy");

        let mut clean_candidate = json_snapshot(200, r#"{"ok":true}"#);
        clean_candidate.headers.insert(
            "content-security-policy".to_string(),
            "default-src 'self'; connect-src 'self' ws://127.0.0.1:4200 wss://127.0.0.1:4200"
                .to_string(),
        );
        assert!(
            compare_http_responses_with_options(
                "csp-ok",
                &legacy,
                &clean_candidate,
                &BTreeMap::new(),
                &opts
            )
            .is_empty()
        );
    }

    #[test]
    fn head_content_length_strict_even_with_volatile_and_allows_empty_body() {
        let mut volatile = BTreeMap::new();
        volatile.insert(
            "$.uptimeSec".to_string(),
            VolatileFieldRule::NumberNonNegative,
        );
        let mut legacy = HttpResponseSnapshot {
            status: 200,
            headers: BTreeMap::new(),
            body: Vec::new(),
        };
        legacy
            .headers
            .insert("content-length".to_string(), "120".to_string());
        let mut same = legacy.clone();
        same.headers
            .insert("content-length".to_string(), "120".to_string());
        let opts = HeaderCompareOptions {
            method: Some("HEAD".to_string()),
            ..Default::default()
        };
        assert!(compare_http_responses_with_options("head-ok", &legacy, &same, &volatile, &opts).is_empty());

        let mut diff_cl = legacy.clone();
        diff_cl
            .headers
            .insert("content-length".to_string(), "125".to_string());
        let mismatches =
            compare_http_responses_with_options("head-cl", &legacy, &diff_cl, &volatile, &opts);
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, "$content-length");
    }

    #[test]
    fn status_nested_diff_and_volatile_checks() {
        let legacy = json_snapshot(200, r#"{"meta":{"version":"1.2.3"},"items":[{"item":"a"}]}"#);
        let candidate = json_snapshot(404, r#"{"meta":{"version":"0.0.0"},"items":[{"item":"b"}]}"#);
        let mismatches = compare_http_responses("nested", &legacy, &candidate, &BTreeMap::new());
        assert_eq!(mismatches.len(), 3);
        assert_eq!(mismatches[0].kind, "status");
        assert_eq!(mismatches[0].fingerprint.len(), 64);

        let mut volatile = BTreeMap::new();
        volatile.insert(
            "$.uptimeSec".to_string(),
            VolatileFieldRule::NumberNonNegative,
        );
        let both_missing = json_snapshot(200, r#"{"ok":true}"#);
        let missing = compare_http_responses("vol-missing", &both_missing, &both_missing, &volatile);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].kind, "volatile_missing");
    }
}
