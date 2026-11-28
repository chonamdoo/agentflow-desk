use std::collections::{BTreeMap, BTreeSet};

use crate::cassette::{VolatileFieldRule, is_forbidden_volatile_path};
use crate::diff::redact::{
    format_bytes_preview, format_json_doc_preview, redact_header_preview,
    redact_json_path_for_display,
};
use crate::diff::{
    DiffContext, HeaderCompareOptions, HttpResponseSnapshot, Mismatch, check_volatile_invariants,
    diff_json_doc_recursive, make_mismatch, parse_json_doc,
};

fn is_csp_left_boundary(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b';' | b',' | b'\'' | b'"' | b'\r' | b'\n')
}

fn is_csp_right_delimiter(b: u8) -> bool {
    is_csp_left_boundary(b) || b == b'/'
}

fn match_bounded_authority(input: &str, pos: usize, pat: &str) -> bool {
    let bytes = input.as_bytes();
    if pos > 0 && !is_csp_left_boundary(bytes[pos - 1]) {
        return false;
    }
    let rest = &input[pos..];
    if !rest.starts_with(pat) {
        return false;
    }
    match rest.as_bytes().get(pat.len()) {
        None => true,
        Some(&next_b) => is_csp_right_delimiter(next_b),
    }
}

fn replace_csp_authority_bounded(input: &str, host: &str) -> String {
    let ws_pat = format!("ws://{host}");
    let wss_pat = format!("wss://{host}");
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if match_bounded_authority(input, i, &wss_pat) {
            out.push_str("wss://<normalized_host>");
            i += wss_pat.len();
        } else if match_bounded_authority(input, i, &ws_pat) {
            out.push_str("ws://<normalized_host>");
            i += ws_pat.len();
        } else if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn normalize_delimited_entries<F>(raw: &str, delim: &str, norm_entry: F) -> String
where
    F: Fn(&str) -> String,
{
    raw.split(delim)
        .map(|entry| {
            if entry.starts_with('\0') {
                entry.to_string()
            } else {
                norm_entry(entry)
            }
        })
        .collect::<Vec<String>>()
        .join(delim)
}

fn normalize_csp_single(raw: &str, own_host: Option<&str>, normalize: bool) -> String {
    let trimmed = raw.trim().to_string();
    if !normalize {
        return trimmed;
    }
    let Some(host) = own_host.filter(|h| !h.is_empty()) else {
        return trimmed;
    };
    replace_csp_authority_bounded(&trimmed, host)
}

fn normalize_csp_for_host(raw: &str, own_host: Option<&str>, normalize: bool) -> String {
    if raw.contains('\0') {
        return normalize_delimited_entries(raw, ", ", |entry| {
            normalize_csp_single(entry, own_host, normalize)
        });
    }
    normalize_csp_single(raw, own_host, normalize)
}

fn normalize_set_cookie_single(raw: &str, port: Option<u16>, normalize: bool) -> String {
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

fn normalize_set_cookie_for_port(raw: &str, port: Option<u16>, normalize: bool) -> String {
    normalize_delimited_entries(raw, "\n", |entry| {
        normalize_set_cookie_single(entry, port, normalize)
    })
}

fn normalize_origin_single(raw: &str, port: Option<u16>, normalize: bool) -> String {
    let trimmed = raw.trim().to_string();
    if !normalize {
        return trimmed;
    }
    let Some(p) = port else {
        return trimmed;
    };
    if let Some(rest) = trimmed.strip_prefix("http://") {
        for host in ["127.0.0.1", "localhost", "[::1]", "10.0.2.2"] {
            if rest.eq_ignore_ascii_case(&format!("{host}:{p}")) {
                return format!("http://{host}:<port>");
            }
        }
    }
    trimmed
}

fn normalize_origin_for_port(raw: &str, port: Option<u16>, normalize: bool) -> String {
    if raw.contains('\0') {
        return normalize_delimited_entries(raw, ", ", |entry| {
            normalize_origin_single(entry, port, normalize)
        });
    }
    normalize_origin_single(raw, port, normalize)
}

pub(crate) fn compare_header_value(
    case_id: &str,
    header_name: &str,
    legacy_val: Option<String>,
    candidate_val: Option<String>,
    mismatches: &mut Vec<Mismatch>,
) {
    if legacy_val != candidate_val {
        let legacy_str = legacy_val
            .as_deref()
            .map(|v| {
                let cleaned = v.replace('\0', "");
                redact_header_preview(header_name, &cleaned)
            })
            .unwrap_or_else(|| "<none>".to_string());
        let candidate_str = candidate_val
            .as_deref()
            .map(|v| {
                let cleaned = v.replace('\0', "");
                redact_header_preview(header_name, &cleaned)
            })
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

pub(crate) fn compare_response_headers(
    case_id: &str,
    legacy_headers: &BTreeMap<String, String>,
    candidate_headers: &BTreeMap<String, String>,
    options: &HeaderCompareOptions,
    mismatches: &mut Vec<Mismatch>,
) {
    let legacy_ct = legacy_headers
        .get("content-type")
        .map(|s| s.trim().to_string());
    let candidate_ct = candidate_headers
        .get("content-type")
        .map(|s| s.trim().to_string());
    compare_header_value(case_id, "content-type", legacy_ct, candidate_ct, mismatches);

    let legacy_cd = legacy_headers
        .get("content-disposition")
        .map(|s| s.trim().to_string());
    let candidate_cd = candidate_headers
        .get("content-disposition")
        .map(|s| s.trim().to_string());
    compare_header_value(
        case_id,
        "content-disposition",
        legacy_cd,
        candidate_cd,
        mismatches,
    );

    let legacy_csp = legacy_headers.get("content-security-policy").map(|s| {
        normalize_csp_for_host(
            s,
            options.legacy_host.as_deref(),
            options.normalize_host_port,
        )
    });
    let candidate_csp = candidate_headers.get("content-security-policy").map(|s| {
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

    let legacy_loc = legacy_headers.get("location").map(|s| s.trim().to_string());
    let candidate_loc = candidate_headers
        .get("location")
        .map(|s| s.trim().to_string());
    compare_header_value(case_id, "location", legacy_loc, candidate_loc, mismatches);

    let legacy_cookie = legacy_headers.get("set-cookie").map(|s| {
        normalize_set_cookie_for_port(s, options.legacy_port, options.normalize_host_port)
    });
    let candidate_cookie = candidate_headers.get("set-cookie").map(|s| {
        normalize_set_cookie_for_port(s, options.candidate_port, options.normalize_host_port)
    });
    compare_header_value(
        case_id,
        "set-cookie",
        legacy_cookie,
        candidate_cookie,
        mismatches,
    );

    let legacy_acao = legacy_headers
        .get("access-control-allow-origin")
        .map(|s| normalize_origin_for_port(s, options.legacy_port, options.normalize_host_port));
    let candidate_acao = candidate_headers
        .get("access-control-allow-origin")
        .map(|s| normalize_origin_for_port(s, options.candidate_port, options.normalize_host_port));
    compare_header_value(
        case_id,
        "access-control-allow-origin",
        legacy_acao,
        candidate_acao,
        mismatches,
    );

    if options
        .method
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("HEAD"))
    {
        let legacy_cl = legacy_headers
            .get("content-length")
            .map(|s| s.trim().to_string());
        let candidate_cl = candidate_headers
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

fn is_http_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn is_http_ows(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

fn is_valid_media_type_params(params: &str) -> bool {
    let bytes = params.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && is_http_ows(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b';' {
            i += 1;
            continue;
        }
        let name_start = i;
        while i < bytes.len() && is_http_tchar(bytes[i]) {
            i += 1;
        }
        if i == name_start || bytes.get(i) != Some(&b'=') {
            return false;
        }
        i += 1;
        if bytes.get(i) == Some(&b'"') {
            i += 1;
            let mut closed = false;
            while i < bytes.len() {
                let b = bytes[i];
                if b == b'\\' {
                    i += 1;
                    let Some(&esc) = bytes.get(i) else {
                        return false;
                    };
                    if !(esc == b'\t' || esc == b' ' || (0x21..=0x7e).contains(&esc) || esc >= 0x80)
                    {
                        return false;
                    }
                    i += 1;
                } else if b == b'"' {
                    i += 1;
                    closed = true;
                    break;
                } else if b == b'\t'
                    || b == b' '
                    || b == b'!'
                    || (0x23..=0x5b).contains(&b)
                    || (0x5d..=0x7e).contains(&b)
                    || b >= 0x80
                {
                    i += 1;
                } else {
                    return false;
                }
            }
            if !closed {
                return false;
            }
        } else {
            let val_start = i;
            while i < bytes.len() && is_http_tchar(bytes[i]) {
                i += 1;
            }
            if i == val_start {
                return false;
            }
        }
        while i < bytes.len() && is_http_ows(bytes[i]) {
            i += 1;
        }
        if i < bytes.len() {
            if bytes[i] == b';' {
                i += 1;
            } else {
                return false;
            }
        }
    }
    true
}

fn is_json_media_type(content_type: Option<&str>) -> bool {
    let Some(raw) = content_type else {
        return false;
    };
    let (essence_raw, params_opt) = match raw.split_once(';') {
        Some((e, p)) => (e, Some(p)),
        None => (raw, None),
    };
    if let Some(params) = params_opt
        && !is_valid_media_type_params(params)
    {
        return false;
    }
    let essence = essence_raw
        .trim_matches(|c: char| c.is_ascii_whitespace())
        .to_ascii_lowercase();
    let Some((ty, sub)) = essence.split_once('/') else {
        return false;
    };
    if ty.is_empty()
        || sub.is_empty()
        || !ty.bytes().all(is_http_tchar)
        || !sub.bytes().all(is_http_tchar)
    {
        return false;
    }
    ((ty == "application" || ty == "text") && sub == "json")
        || (sub.len() > 5 && sub.ends_with("+json"))
}

pub fn compare_http_responses_with_options(
    case_id: &str,
    legacy: &HttpResponseSnapshot,
    candidate: &HttpResponseSnapshot,
    volatile: &BTreeMap<String, VolatileFieldRule>,
    options: &HeaderCompareOptions,
) -> Vec<Mismatch> {
    let mut ctx = DiffContext {
        case_id,
        volatile,
        visited_volatile: BTreeSet::new(),
        reported_paths: BTreeSet::new(),
        mismatches: Vec::new(),
    };

    if legacy.status != candidate.status {
        let legacy_str = legacy.status.to_string();
        let candidate_str = candidate.status.to_string();
        ctx.mismatches.push(make_mismatch(
            case_id,
            "status",
            "$status",
            legacy_str.clone(),
            candidate_str.clone(),
            &legacy_str,
            &candidate_str,
        ));
    }

    compare_response_headers(
        case_id,
        &legacy.headers,
        &candidate.headers,
        options,
        &mut ctx.mismatches,
    );

    let is_head = options
        .method
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("HEAD"));

    if legacy.body.is_empty() && candidate.body.is_empty() {
        if is_head {
            for vol_path in volatile.keys() {
                if is_forbidden_volatile_path(vol_path) {
                    let display_vol_path = redact_json_path_for_display(vol_path);
                    ctx.mismatches.push(make_mismatch(
                        case_id,
                        "forbidden_volatile_rule",
                        &display_vol_path,
                        "<forbidden>".to_string(),
                        "<forbidden>".to_string(),
                        "forbidden",
                        "forbidden",
                    ));
                }
            }
        } else {
            check_volatile_invariants(&mut ctx);
        }
        return ctx.mismatches;
    }

    let legacy_ct = legacy.headers.get("content-type").map(String::as_str);
    let candidate_ct = candidate.headers.get("content-type").map(String::as_str);
    let (legacy_json, candidate_json) =
        if is_json_media_type(legacy_ct) && is_json_media_type(candidate_ct) {
            (
                parse_json_doc(&legacy.body),
                parse_json_doc(&candidate.body),
            )
        } else {
            (None, None)
        };
    match (legacy_json, candidate_json) {
        (Some(lv), Some(cv)) => {
            diff_json_doc_recursive(&mut ctx, "$", "$", None, &lv, &cv);
            check_volatile_invariants(&mut ctx);
        }
        (Some(lv), None) => {
            ctx.mismatches.push(make_mismatch(
                case_id,
                "body",
                "$",
                format_json_doc_preview("$", &lv),
                format_bytes_preview(&candidate.body),
                "json",
                "non_json",
            ));
        }
        (None, Some(cv)) => {
            ctx.mismatches.push(make_mismatch(
                case_id,
                "body",
                "$",
                format_bytes_preview(&legacy.body),
                format_json_doc_preview("$", &cv),
                "non_json",
                "json",
            ));
        }
        (None, None) => {
            if legacy.body != candidate.body {
                ctx.mismatches.push(make_mismatch(
                    case_id,
                    "body",
                    "$",
                    format_bytes_preview(&legacy.body),
                    format_bytes_preview(&candidate.body),
                    "bytes",
                    "bytes",
                ));
            }
            check_volatile_invariants(&mut ctx);
        }
    }

    ctx.mismatches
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
    fn csp_host_normalization_enforces_authority_boundary() {
        let opts = HeaderCompareOptions {
            method: Some("GET".to_string()),
            legacy_host: Some("127.0.0.1:3000".to_string()),
            candidate_host: Some("127.0.0.1:4000".to_string()),
            legacy_port: Some(3000),
            candidate_port: Some(4000),
            normalize_host_port: true,
        };

        let mut exact_legacy = json_snapshot(200, r#"{"ok":true}"#);
        exact_legacy.headers.insert(
            "content-security-policy".to_string(),
            "connect-src 'self' ws://127.0.0.1:3000".to_string(),
        );
        let mut exact_candidate = json_snapshot(200, r#"{"ok":true}"#);
        exact_candidate.headers.insert(
            "content-security-policy".to_string(),
            "connect-src 'self' ws://127.0.0.1:4000".to_string(),
        );
        assert!(
            compare_http_responses_with_options(
                "csp-exact-host",
                &exact_legacy,
                &exact_candidate,
                &BTreeMap::new(),
                &opts,
            )
            .is_empty()
        );

        let mut prefix_legacy = json_snapshot(200, r#"{"ok":true}"#);
        prefix_legacy.headers.insert(
            "content-security-policy".to_string(),
            "connect-src 'self' ws://127.0.0.1:30000".to_string(),
        );
        let mut prefix_candidate = json_snapshot(200, r#"{"ok":true}"#);
        prefix_candidate.headers.insert(
            "content-security-policy".to_string(),
            "connect-src 'self' ws://127.0.0.1:40000".to_string(),
        );
        let mismatches = compare_http_responses_with_options(
            "csp-port-prefix",
            &prefix_legacy,
            &prefix_candidate,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].path, "$content-security-policy");

        let mut left_slash_legacy = json_snapshot(200, r#"{"ok":true}"#);
        left_slash_legacy.headers.insert(
            "content-security-policy".to_string(),
            "connect-src 'self' https://example.test/ws://127.0.0.1:3000".to_string(),
        );
        let mut left_slash_candidate = json_snapshot(200, r#"{"ok":true}"#);
        left_slash_candidate.headers.insert(
            "content-security-policy".to_string(),
            "connect-src 'self' https://example.test/ws://127.0.0.1:4000".to_string(),
        );
        let left_mismatches = compare_http_responses_with_options(
            "csp-left-slash",
            &left_slash_legacy,
            &left_slash_candidate,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(left_mismatches.len(), 1);
        assert_eq!(left_mismatches[0].path, "$content-security-policy");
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
        assert!(
            compare_http_responses_with_options("head-ok", &legacy, &same, &volatile, &opts)
                .is_empty()
        );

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
        let legacy = json_snapshot(
            200,
            r#"{"meta":{"version":"1.2.3"},"items":[{"item":"a"}]}"#,
        );
        let candidate = json_snapshot(
            404,
            r#"{"meta":{"version":"0.0.0"},"items":[{"item":"b"}]}"#,
        );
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
        let missing =
            compare_http_responses("vol-missing", &both_missing, &both_missing, &volatile);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].kind, "volatile_missing");
    }

    #[test]
    fn access_control_allow_origin_normalization_handles_loopback_ports_and_bounds() {
        let opts = HeaderCompareOptions {
            method: Some("GET".to_string()),
            legacy_host: Some("127.0.0.1:3000".to_string()),
            candidate_host: Some("127.0.0.1:4000".to_string()),
            legacy_port: Some(3000),
            candidate_port: Some(4000),
            normalize_host_port: true,
        };

        for (legacy_origin, candidate_origin) in [
            ("http://127.0.0.1:3000", "http://127.0.0.1:4000"),
            ("http://LOCALHOST:3000", "http://localhost:4000"),
            ("http://[::1]:3000", "http://[::1]:4000"),
            ("http://10.0.2.2:3000", "http://10.0.2.2:4000"),
        ] {
            let mut legacy = json_snapshot(200, r#"{"ok":true}"#);
            legacy.headers.insert(
                "access-control-allow-origin".to_string(),
                legacy_origin.to_string(),
            );
            let mut candidate = json_snapshot(200, r#"{"ok":true}"#);
            candidate.headers.insert(
                "access-control-allow-origin".to_string(),
                candidate_origin.to_string(),
            );
            assert!(
                compare_http_responses_with_options(
                    "acao-match",
                    &legacy,
                    &candidate,
                    &BTreeMap::new(),
                    &opts,
                )
                .is_empty(),
                "expected {legacy_origin} and {candidate_origin} to match"
            );
        }

        let mut leak_legacy = json_snapshot(200, r#"{"ok":true}"#);
        leak_legacy.headers.insert(
            "access-control-allow-origin".to_string(),
            "http://127.0.0.1:3000".to_string(),
        );
        let mut leak_candidate = json_snapshot(200, r#"{"ok":true}"#);
        leak_candidate.headers.insert(
            "access-control-allow-origin".to_string(),
            "http://127.0.0.1:3000".to_string(),
        );
        let leak_mismatches = compare_http_responses_with_options(
            "acao-leak",
            &leak_legacy,
            &leak_candidate,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(leak_mismatches.len(), 1);
        assert_eq!(leak_mismatches[0].path, "$access-control-allow-origin");

        let mut prefix_legacy = json_snapshot(200, r#"{"ok":true}"#);
        prefix_legacy.headers.insert(
            "access-control-allow-origin".to_string(),
            "http://127.0.0.1:30000".to_string(),
        );
        let mut prefix_candidate = json_snapshot(200, r#"{"ok":true}"#);
        prefix_candidate.headers.insert(
            "access-control-allow-origin".to_string(),
            "http://127.0.0.1:40000".to_string(),
        );
        let prefix_mismatches = compare_http_responses_with_options(
            "acao-prefix",
            &prefix_legacy,
            &prefix_candidate,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(prefix_mismatches.len(), 1);
        assert_eq!(prefix_mismatches[0].path, "$access-control-allow-origin");
    }

    #[test]
    fn http_json_exact_numeric_precision_catches_f64_rounding() {
        let round_legacy = json_snapshot(200, r#"{"x":1.0000000000000001,"big":9007199254740993}"#);
        let round_cand = json_snapshot(200, r#"{"x":1,"big":9007199254740992.0}"#);
        let mismatches = compare_http_responses(
            "http-num-prec",
            &round_legacy,
            &round_cand,
            &BTreeMap::new(),
        );
        assert_eq!(mismatches.len(), 2);
        assert_eq!(mismatches[0].path, "$.big");
        assert_eq!(mismatches[0].legacy, "9007199254740993");
        assert_eq!(mismatches[0].candidate, "9007199254740992.0");
        assert_eq!(mismatches[1].path, "$.x");
        assert_eq!(mismatches[1].legacy, "1.0000000000000001");
        assert_eq!(mismatches[1].candidate, "1");

        let equiv_a = json_snapshot(200, r#"{"a":1.0,"b":1e2,"c":-0.0}"#);
        let equiv_b = json_snapshot(200, r#"{"a":1,"b":100.0,"c":0}"#);
        assert!(
            compare_http_responses("http-num-eq", &equiv_a, &equiv_b, &BTreeMap::new()).is_empty()
        );

        let sens_a = json_snapshot(200, r#"{"token":123456789,"secret":1.0000000000000001}"#);
        let sens_b = json_snapshot(200, r#"{"token":987654321,"secret":1}"#);
        let sens_mismatches =
            compare_http_responses("http-num-redact", &sens_a, &sens_b, &BTreeMap::new());
        assert_eq!(sens_mismatches.len(), 2);
        for m in &sens_mismatches {
            assert!(m.legacy.starts_with("[REDACTED sha256:"));
            assert!(m.candidate.starts_with("[REDACTED sha256:"));
            assert!(!m.legacy.contains("123456789"));
            assert!(!m.candidate.contains("987654321"));
        }

        let mut volatile = BTreeMap::new();
        volatile.insert("$.val".to_string(), VolatileFieldRule::NumberNonNegative);
        let neg_tiny = json_snapshot(200, r#"{"val":-1e-400}"#);
        let ok_zero = json_snapshot(200, r#"{"val":-0.0}"#);
        assert!(compare_http_responses("http-neg-zero", &ok_zero, &ok_zero, &volatile).is_empty());
        let vol_mismatches =
            compare_http_responses("http-neg-tiny", &neg_tiny, &ok_zero, &volatile);
        assert_eq!(vol_mismatches.len(), 1);
        assert_eq!(vol_mismatches[0].kind, "volatile_rule");
        assert_eq!(vol_mismatches[0].legacy, "-1e-400");
    }

    #[test]
    fn mixed_multi_value_headers_normalize_ascii_entries_and_strip_nul_in_previews() {
        let opts = HeaderCompareOptions {
            legacy_port: Some(3000),
            candidate_port: Some(4000),
            legacy_host: Some("127.0.0.1:3000".to_string()),
            candidate_host: Some("127.0.0.1:4000".to_string()),
            normalize_host_port: true,
            ..Default::default()
        };

        let mut non_utf8_first_a = json_snapshot(200, r#"{"ok":true}"#);
        non_utf8_first_a.headers.insert(
            "set-cookie".to_string(),
            "\x00<non-ascii:len=2,sha256=aaaa>\ncodeden_token_3000=tokA".to_string(),
        );
        let mut non_utf8_first_b = json_snapshot(200, r#"{"ok":true}"#);
        non_utf8_first_b.headers.insert(
            "set-cookie".to_string(),
            "\x00<non-ascii:len=2,sha256=aaaa>\ncodeden_token_4000=tokA".to_string(),
        );
        assert!(
            compare_http_responses_with_options(
                "cookie-mixed-first",
                &non_utf8_first_a,
                &non_utf8_first_b,
                &BTreeMap::new(),
                &opts,
            )
            .is_empty()
        );

        let mut non_utf8_second_a = json_snapshot(200, r#"{"ok":true}"#);
        non_utf8_second_a.headers.insert(
            "set-cookie".to_string(),
            "codeden_token_3000=tokA\n\x00<non-ascii:len=2,sha256=aaaa>".to_string(),
        );
        let mut non_utf8_second_b = json_snapshot(200, r#"{"ok":true}"#);
        non_utf8_second_b.headers.insert(
            "set-cookie".to_string(),
            "codeden_token_4000=tokA\n\x00<non-ascii:len=2,sha256=bbbb>".to_string(),
        );
        let cookie_mismatches = compare_http_responses_with_options(
            "cookie-mixed-second",
            &non_utf8_second_a,
            &non_utf8_second_b,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(cookie_mismatches.len(), 1);
        assert!(!cookie_mismatches[0].legacy.contains('\0'));
        assert!(!cookie_mismatches[0].candidate.contains('\0'));

        let mut loc_a = json_snapshot(302, "");
        loc_a.headers.insert(
            "location".to_string(),
            "/ok, \x00<non-ascii:len=2,sha256=aaaa>".to_string(),
        );
        let mut loc_b = json_snapshot(302, "");
        loc_b
            .headers
            .insert("location".to_string(), "/ok".to_string());
        let loc_mismatches = compare_http_responses_with_options(
            "loc-mixed-nul",
            &loc_a,
            &loc_b,
            &BTreeMap::new(),
            &opts,
        );
        assert_eq!(loc_mismatches.len(), 1);
        assert!(!loc_mismatches[0].legacy.contains('\0'));
    }

    #[test]
    fn http_json_doc_handles_out_of_f64_range_numbers_redaction_and_volatile_rules() {
        let tok_a = json_snapshot(200, r#"{"token":1e400}"#);
        let tok_b = json_snapshot(200, r#"{"token":2e400}"#);
        let tok_mismatches =
            compare_http_responses("http-1e400-tok", &tok_a, &tok_b, &BTreeMap::new());
        assert_eq!(tok_mismatches.len(), 1);
        assert_eq!(tok_mismatches[0].path, "$.token");
        assert!(tok_mismatches[0].legacy.starts_with("[REDACTED sha256:"));
        assert!(tok_mismatches[0].candidate.starts_with("[REDACTED sha256:"));
        assert!(!tok_mismatches[0].legacy.contains("1e400"));
        assert!(!tok_mismatches[0].candidate.contains("2e400"));

        let non_json = json_snapshot(200, "not-json");
        let body_mismatches =
            compare_http_responses("http-1e400-nonjson", &tok_a, &non_json, &BTreeMap::new());
        assert_eq!(body_mismatches.len(), 1);
        assert_eq!(body_mismatches[0].kind, "body");
        assert!(!body_mismatches[0].legacy.contains("1e400"));
        assert!(body_mismatches[0].legacy.contains("[REDACTED sha256:"));

        let eq_a = json_snapshot(200, r#"{"val":1e400}"#);
        let eq_b = json_snapshot(200, r#"{"val":10e399}"#);
        assert!(compare_http_responses("http-1e400-eq", &eq_a, &eq_b, &BTreeMap::new()).is_empty());

        let mut val_vol = BTreeMap::new();
        val_vol.insert("$.val".to_string(), VolatileFieldRule::NumberNonNegative);
        assert!(compare_http_responses("http-vol-1e400", &eq_a, &eq_b, &val_vol).is_empty());

        let neg_huge = json_snapshot(200, r#"{"val":-1e400}"#);
        let neg_tiny = json_snapshot(200, r#"{"val":-1e-400}"#);
        let fail_huge = compare_http_responses("http-vol-neg-huge", &neg_huge, &eq_a, &val_vol);
        assert_eq!(fail_huge.len(), 1);
        assert_eq!(fail_huge[0].kind, "volatile_rule");
        let fail_tiny = compare_http_responses("http-vol-neg-tiny", &neg_tiny, &eq_a, &val_vol);
        assert_eq!(fail_tiny.len(), 1);
        assert_eq!(fail_tiny[0].kind, "volatile_rule");

        let mut sens_vol = BTreeMap::new();
        sens_vol.insert("$.value".to_string(), VolatileFieldRule::NumberNonNegative);
        sens_vol.insert("$.ticket".to_string(), VolatileFieldRule::NumberNonNegative);
        let sens_bad = json_snapshot(200, r#"{"value":-1e-400,"ticket":-1e400}"#);
        let sens_ok = json_snapshot(200, r#"{"value":1e400,"ticket":10}"#);
        let sens_vol_mismatches =
            compare_http_responses("http-vol-sens", &sens_bad, &sens_ok, &sens_vol);
        assert_eq!(sens_vol_mismatches.len(), 2);
        for m in &sens_vol_mismatches {
            assert_eq!(m.kind, "volatile_rule");
            assert!(m.legacy.starts_with("[REDACTED sha256:"));
            assert!(m.candidate.starts_with("[REDACTED sha256:"));
            assert!(!m.legacy.contains("1e-400"));
            assert!(!m.legacy.contains("1e400"));
            assert!(!m.candidate.contains("1e400"));
        }

        let mut tok_vol = BTreeMap::new();
        tok_vol.insert("$.token".to_string(), VolatileFieldRule::NumberNonNegative);
        let tok_neg = json_snapshot(200, r#"{"token":-1e400}"#);
        let tok_vol_mismatches = compare_http_responses("http-vol-tok", &tok_neg, &tok_a, &tok_vol);
        assert_eq!(tok_vol_mismatches.len(), 1);
        assert_eq!(tok_vol_mismatches[0].kind, "volatile_rule");
        assert!(
            tok_vol_mismatches[0]
                .legacy
                .starts_with("[REDACTED sha256:")
        );
        assert!(
            tok_vol_mismatches[0]
                .candidate
                .starts_with("[REDACTED sha256:")
        );
        assert!(!tok_vol_mismatches[0].legacy.contains("1e400"));
        assert!(!tok_vol_mismatches[0].candidate.contains("1e400"));
    }

    #[test]
    fn http_redacts_unparseable_json_secrets_and_sensitive_boolean_mismatches() {
        let deep_a = json_snapshot(
            200,
            &format!(
                "{{\"token\":1e400,\"deep\":{}1{}}}",
                "[".repeat(140),
                "]".repeat(140)
            ),
        );
        let deep_b = json_snapshot(
            200,
            &format!(
                "{{\"token\":2e400,\"deep\":{}1{}}}",
                "[".repeat(140),
                "]".repeat(140)
            ),
        );
        let deep_mismatches =
            compare_http_responses("http-deep-json", &deep_a, &deep_b, &BTreeMap::new());
        assert_eq!(deep_mismatches.len(), 1);
        assert!(!deep_mismatches[0].legacy.contains("1e400"));
        assert!(!deep_mismatches[0].candidate.contains("2e400"));
        assert!(deep_mismatches[0].legacy.contains("[REDACTED sha256:"));
        assert!(deep_mismatches[0].candidate.contains("[REDACTED sha256:"));

        let surr_str_a = json_snapshot(200, r#"{"token":"S3CRET","s":"\ud800"}"#);
        let surr_str_b = json_snapshot(200, r#"{"token":"OTHER","s":"\ud800"}"#);
        let surr_str_mismatches =
            compare_http_responses("http-surr-str", &surr_str_a, &surr_str_b, &BTreeMap::new());
        assert_eq!(surr_str_mismatches.len(), 1);
        assert!(!surr_str_mismatches[0].legacy.contains("S3CRET"));
        assert!(!surr_str_mismatches[0].candidate.contains("OTHER"));

        let surr_num_a = json_snapshot(200, r#"{"token":12345,"s":"\ud800"}"#);
        let surr_num_b = json_snapshot(200, r#"{"token":67890,"s":"\ud800"}"#);
        let surr_num_mismatches =
            compare_http_responses("http-surr-num", &surr_num_a, &surr_num_b, &BTreeMap::new());
        assert_eq!(surr_num_mismatches.len(), 1);
        assert!(!surr_num_mismatches[0].legacy.contains("12345"));
        assert!(!surr_num_mismatches[0].candidate.contains("67890"));

        let bool_tok_a = json_snapshot(200, r#"{"token":true,"ok":true}"#);
        let bool_tok_b = json_snapshot(200, r#"{"token":false,"ok":false}"#);
        let bool_mismatches =
            compare_http_responses("http-bool", &bool_tok_a, &bool_tok_b, &BTreeMap::new());
        assert_eq!(bool_mismatches.len(), 2);
        assert_eq!(bool_mismatches[0].path, "$.ok");
        assert_eq!(bool_mismatches[0].legacy, "true");
        assert_eq!(bool_mismatches[0].candidate, "false");
        assert_eq!(bool_mismatches[1].path, "$.token");
        assert!(bool_mismatches[1].legacy.starts_with("[REDACTED sha256:"));
        assert!(
            bool_mismatches[1]
                .candidate
                .starts_with("[REDACTED sha256:")
        );

        let nested_a = json_snapshot(200, r#"{"msg":"{\"token\":\"S3CRET\"}","s":"\ud800"}"#);
        let nested_b = json_snapshot(200, r#"{"msg":"{\"token\":\"OTHER\"}","s":"\ud800"}"#);
        let nested_mismatches =
            compare_http_responses("http-nested-surr", &nested_a, &nested_b, &BTreeMap::new());
        assert_eq!(nested_mismatches.len(), 1);
        assert!(!nested_mismatches[0].legacy.contains("S3CRET"));
        assert!(!nested_mismatches[0].candidate.contains("OTHER"));
        assert!(nested_mismatches[0].legacy.contains("[REDACTED sha256:"));

        let win_a = json_snapshot(200, r#"{"e":"open \"C:\\Users\\Éric\": x"}"#);
        let win_b = json_snapshot(200, r#"{"e":"other"}"#);
        let win_mismatches =
            compare_http_responses("http-win-eric", &win_a, &win_b, &BTreeMap::new());
        assert_eq!(win_mismatches.len(), 1);

        let code_a = json_snapshot(
            200,
            r#"{"pairing":{"code":"PAIR-1234"},"code":"dc_secret_xyz","exitCode":1}"#,
        );
        let code_b = json_snapshot(
            200,
            r#"{"pairing":{"code":"PAIR-9999"},"code":"dc_secret_other","exitCode":2}"#,
        );
        let code_mismatches =
            compare_http_responses("http-codes", &code_a, &code_b, &BTreeMap::new());
        assert_eq!(code_mismatches.len(), 3);
        let exit_m = code_mismatches
            .iter()
            .find(|m| m.path == "$.exitCode")
            .unwrap();
        assert_eq!(exit_m.legacy, "1");
        assert_eq!(exit_m.candidate, "2");
        for p in ["$.code", "$.pairing.code"] {
            let m = code_mismatches.iter().find(|m| m.path == p).unwrap();
            assert!(m.legacy.starts_with("[REDACTED sha256:"));
            assert!(m.candidate.starts_with("[REDACTED sha256:"));
            assert!(!m.legacy.contains("PAIR-1234"));
            assert!(!m.legacy.contains("dc_secret_xyz"));
        }

        let unclosed_a = json_snapshot(200, r#"{"msg":"{\"token\":\"S3CRET\""#);
        let unclosed_b = json_snapshot(200, r#"{"msg":"{\"token\":\"OTHER\""#);
        let unclosed_mismatches =
            compare_http_responses("http-unclosed", &unclosed_a, &unclosed_b, &BTreeMap::new());
        assert_eq!(unclosed_mismatches.len(), 1);
        assert!(!unclosed_mismatches[0].legacy.contains("S3CRET"));
        assert!(!unclosed_mismatches[0].candidate.contains("OTHER"));
        assert!(unclosed_mismatches[0].legacy.contains("[REDACTED sha256:"));

        let stray_cases = [
            (
                r#"x" {\"token\":\"A\"} a,\" token\":\"B\""#,
                &["\\\"A\\\"", "\\\"B\\\""][..],
            ),
            (
                r#"x" {\"token\":\"A\"} a," token":"B""#,
                &["\\\"A\\\"", "\"B\""][..],
            ),
            (
                r#"x"{\"token\":\"A\"}" secret":"LEAK""#,
                &["\\\"A\\\"", "\"LEAK\"", "LEAK"][..],
            ),
            (
                r#"x" {\"token\":\"S3C_A\"} a," token":"S3C_B""#,
                &["S3C_A", "S3C_B"][..],
            ),
        ];
        for (idx, (payload, forbidden)) in stray_cases.into_iter().enumerate() {
            let mut leg = json_snapshot(200, payload);
            leg.headers
                .insert("content-type".to_string(), "text/plain".to_string());
            let mut cand = json_snapshot(200, "ok");
            cand.headers
                .insert("content-type".to_string(), "text/plain".to_string());
            let mismatches = compare_http_responses(
                &format!("http-stray-peek-{idx}"),
                &leg,
                &cand,
                &BTreeMap::new(),
            );
            assert_eq!(mismatches.len(), 1);
            for leak in forbidden {
                assert!(
                    !mismatches[0].legacy.contains(leak),
                    "http legacy leaked {leak} in {}",
                    mismatches[0].legacy
                );
            }
            assert_eq!(
                mismatches[0].legacy.matches("[REDACTED sha256:").count(),
                2,
                "expected two redactions in {}",
                mismatches[0].legacy
            );
        }

        let rej_key_a = json_snapshot(
            200,
            r#"{"{\"code\":\"KEY_S3CRET\"}":1,"{\"token\":\"TOK_KEY\"}":{"secret":"INNER_S3CRET"},"s":"\ud800"}"#,
        );
        let rej_key_b = json_snapshot(200, "ok");
        let rej_key_mismatches = compare_http_responses(
            "http-rejected-json-key",
            &rej_key_a,
            &rej_key_b,
            &BTreeMap::new(),
        );
        assert_eq!(rej_key_mismatches.len(), 1);
        for leak in ["KEY_S3CRET", "TOK_KEY", "INNER_S3CRET"] {
            assert!(!rej_key_mismatches[0].legacy.contains(leak));
        }
        assert!(rej_key_mismatches[0].legacy.contains("[REDACTED sha256:"));

        let valid_key_a = json_snapshot(
            200,
            r#"{"{\"code\":\"KEY_S3CRET\"}":{"secret":"INNER_S3CRET"}}"#,
        );
        let valid_key_b = json_snapshot(200, "null");
        let valid_key_mismatches = compare_http_responses(
            "http-valid-json-key",
            &valid_key_a,
            &valid_key_b,
            &BTreeMap::new(),
        );
        assert_eq!(valid_key_mismatches.len(), 1);
        assert!(!valid_key_mismatches[0].legacy.contains("KEY_S3CRET"));
        assert!(!valid_key_mismatches[0].legacy.contains("INNER_S3CRET"));
        assert_eq!(
            valid_key_mismatches[0]
                .legacy
                .matches("[REDACTED sha256:")
                .count(),
            2
        );

        let key_path_a = json_snapshot(200, r#"{"{\"code\":\"KEY_S3CRET\"}":1}"#);
        let key_path_b = json_snapshot(200, r#"{"{\"code\":\"KEY_S3CRET\"}":2}"#);
        let key_path_mismatches = compare_http_responses(
            "http-key-path-diff",
            &key_path_a,
            &key_path_b,
            &BTreeMap::new(),
        );
        assert_eq!(key_path_mismatches.len(), 1);
        assert!(!key_path_mismatches[0].path.contains("KEY_S3CRET"));
        assert!(!key_path_mismatches[0].legacy.contains("KEY_S3CRET"));
        assert!(!key_path_mismatches[0].candidate.contains("KEY_S3CRET"));
        assert!(key_path_mismatches[0].path.contains("[REDACTED sha256:"));

        let query_key_a = json_snapshot(200, r#"{"https://x?token=KEY_S3CRET":1}"#);
        let query_key_empty = json_snapshot(200, r#"{}"#);
        for (id, leg, cand) in [
            ("http-missing-query-key", &query_key_a, &query_key_empty),
            ("http-extra-query-key", &query_key_empty, &query_key_a),
        ] {
            let qm = compare_http_responses(id, leg, cand, &BTreeMap::new());
            assert_eq!(qm.len(), 1);
            assert!(!qm[0].path.contains("KEY_S3CRET"));
            assert!(!qm[0].legacy.contains("KEY_S3CRET"));
            assert!(!qm[0].candidate.contains("KEY_S3CRET"));
            assert!(qm[0].path.contains("[REDACTED sha256:"));
        }

        let trimmed_a = json_snapshot(200, r#"{"code ":"dc_secret"}"#);
        let trimmed_b = json_snapshot(200, r#"{"code ":"dc_other"}"#);
        let trimmed_mismatches = compare_http_responses(
            "http-trimmed-code",
            &trimmed_a,
            &trimmed_b,
            &BTreeMap::new(),
        );
        assert_eq!(trimmed_mismatches.len(), 1);
        assert!(!trimmed_mismatches[0].legacy.contains("dc_secret"));
        assert!(!trimmed_mismatches[0].candidate.contains("dc_other"));
        assert!(
            trimmed_mismatches[0]
                .legacy
                .starts_with("[REDACTED sha256:")
        );
        assert!(
            trimmed_mismatches[0]
                .candidate
                .starts_with("[REDACTED sha256:")
        );

        let sub_a = json_snapshot(200, r#"{"token":{"SECRET_SUBKEY":1}}"#);
        let sub_b = json_snapshot(200, r#"{"token":{"SECRET_SUBKEY":2}}"#);
        let sub_empty = json_snapshot(200, r#"{"token":{}}"#);
        for (id, leg, cand) in [
            ("http-sens-sub-diff", &sub_a, &sub_b),
            ("http-sens-sub-missing", &sub_a, &sub_empty),
            ("http-sens-sub-extra", &sub_empty, &sub_a),
        ] {
            let m = compare_http_responses(id, leg, cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(!m[0].path.contains("SECRET_SUBKEY"));
            assert!(!m[0].legacy.contains("SECRET_SUBKEY"));
            assert!(!m[0].candidate.contains("SECRET_SUBKEY"));
            assert!(m[0].path.contains("[REDACTED sha256:"));
        }

        let esc_key_a = json_snapshot(
            200,
            r#"{"https://x\u003ftoken\u003dESC_S3CRET":1,"s":"\ud800""#,
        );
        let esc_val_a = json_snapshot(
            200,
            r#"{"u":"https://x\u003ftoken\u003dVAL_S3CRET","s":"\ud800""#,
        );
        let ok_plain = json_snapshot(200, "ok");
        let esc_key_m =
            compare_http_responses("http-esc-key", &esc_key_a, &ok_plain, &BTreeMap::new());
        assert_eq!(esc_key_m.len(), 1);
        assert!(!esc_key_m[0].legacy.contains("ESC_S3CRET"));
        let esc_val_m =
            compare_http_responses("http-esc-val", &esc_val_a, &ok_plain, &BTreeMap::new());
        assert_eq!(esc_val_m.len(), 1);
        assert!(!esc_val_m[0].legacy.contains("VAL_S3CRET"));

        for colonless in [
            r#"["Bearer\u0020NO_COLON_S3CRET""#,
            r#"["/cb\u003ftoken\u003dNO_COLON_TOK""#,
            "Bearer\tTAB_S3CRET",
            "Bearer\nNL_S3CRET",
        ] {
            let snap = json_snapshot(200, colonless);
            let m = compare_http_responses("http-colonless", &snap, &ok_plain, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(!m[0].legacy.contains("NO_COLON_S3CRET"));
            assert!(!m[0].legacy.contains("NO_COLON_TOK"));
            assert!(!m[0].legacy.contains("TAB_S3CRET"));
            assert!(!m[0].legacy.contains("NL_S3CRET"));
            assert!(m[0].legacy.contains("[REDACTED sha256:"));
        }

        for (id, leg_s, cand_s, leaks) in [
            (
                "http-cred-q",
                r#"{"credential?":"S1"}"#,
                r#"{"credential?":"S2"}"#,
                &["S1", "S2"][..],
            ),
            (
                "http-pass-q",
                r#"{"password?":"hunter2"}"#,
                r#"{"password?":"hunter3"}"#,
                &["hunter2", "hunter3"][..],
            ),
            (
                "http-url-direct",
                r#"{"https://x?token=S":"DIRECT_VAL1"}"#,
                r#"{"https://x?token=S":"DIRECT_VAL2"}"#,
                &["DIRECT_VAL1", "DIRECT_VAL2"][..],
            ),
        ] {
            let leg = json_snapshot(200, leg_s);
            let cand = json_snapshot(200, cand_s);
            let m = compare_http_responses(id, &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            for leak in leaks {
                assert!(!m[0].legacy.contains(leak));
                assert!(!m[0].candidate.contains(leak));
            }
            assert!(m[0].legacy.starts_with("[REDACTED sha256:"));
            assert!(m[0].candidate.starts_with("[REDACTED sha256:"));
        }

        let grant_a = json_snapshot(
            200,
            r#"{"id":"grant_secret_1","instanceId":"inst-1","expiresAt":"2026-01-01T00:00:00Z"}"#,
        );
        let grant_b = json_snapshot(
            200,
            r#"{"id":"grant_secret_2","instanceId":"inst-2","expiresAt":"2026-01-01T00:00:00Z"}"#,
        );
        let grant_m = compare_http_responses("http-grant-id", &grant_a, &grant_b, &BTreeMap::new());
        assert_eq!(grant_m.len(), 2);
        let id_m = grant_m.iter().find(|m| m.path == "$.id").unwrap();
        assert!(!id_m.legacy.contains("grant_secret_1"));
        assert!(!id_m.candidate.contains("grant_secret_2"));
        assert!(id_m.legacy.starts_with("[REDACTED sha256:"));
        assert!(id_m.candidate.starts_with("[REDACTED sha256:"));
        let inst_m = grant_m.iter().find(|m| m.path == "$.instanceId").unwrap();
        assert_eq!(inst_m.legacy, "\"inst-1\"");
        assert_eq!(inst_m.candidate, "\"inst-2\"");

        let url_ts_a = json_snapshot(200, r#"{"https://x?token=SECRET":{"ts":1}}"#);
        let url_ts_b = json_snapshot(200, r#"{"https://x?token=SECRET":{"ts":2}}"#);
        let url_ts_m =
            compare_http_responses("http-url-ts", &url_ts_a, &url_ts_b, &BTreeMap::new());
        assert_eq!(url_ts_m.len(), 1);
        assert!(!url_ts_m[0].path.contains("SECRET"));
        assert!(url_ts_m[0].path.ends_with("].ts"));

        for (ws_payload, secret) in [
            ("{\"id\"\x0c:\"grant_ff_secret\"}", "grant_ff_secret"),
            ("{\"id\"\x0b:\"grant_vt_secret\"}", "grant_vt_secret"),
            (
                "{\"id\"\u{00a0}:\"grant_nbsp_secret\"}",
                "grant_nbsp_secret",
            ),
            ("{\"id\"\u{feff}:\"grant_bom_secret\"}", "grant_bom_secret"),
            ("{\"id\":\x0c123456\u{00a0},\"ok\":true}", "123456"),
        ] {
            let leg = json_snapshot(200, ws_payload);
            let cand = json_snapshot(200, "ok");
            let m = compare_http_responses("http-unicode-ws", &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(
                !m[0].legacy.contains(secret),
                "leaked {secret} in {}",
                m[0].legacy
            );
            assert!(m[0].legacy.contains("[REDACTED sha256:"));
        }

        let oct_a = HttpResponseSnapshot {
            status: 200,
            headers: BTreeMap::from([(
                "content-type".to_string(),
                "application/octet-stream".to_string(),
            )]),
            body: b"1".to_vec(),
        };
        let oct_b = HttpResponseSnapshot {
            status: 200,
            headers: oct_a.headers.clone(),
            body: b"1.0".to_vec(),
        };
        let oct_m = compare_http_responses("http-octet-exact", &oct_a, &oct_b, &BTreeMap::new());
        assert_eq!(oct_m.len(), 1);
        assert_eq!(oct_m[0].kind, "body");
        assert_eq!(oct_m[0].path, "$");

        let txt_a = HttpResponseSnapshot {
            status: 200,
            headers: BTreeMap::from([("content-type".to_string(), "text/plain".to_string())]),
            body: br#"{"a":1,"b":2}"#.to_vec(),
        };
        let txt_b = HttpResponseSnapshot {
            status: 200,
            headers: txt_a.headers.clone(),
            body: br#"{"b":2,"a":1}"#.to_vec(),
        };
        let txt_m = compare_http_responses("http-text-exact", &txt_a, &txt_b, &BTreeMap::new());
        assert_eq!(txt_m.len(), 1);
        assert_eq!(txt_m[0].kind, "body");
        assert_eq!(txt_m[0].path, "$");

        let prob_a = HttpResponseSnapshot {
            status: 200,
            headers: BTreeMap::from([(
                "content-type".to_string(),
                "application/problem+json; charset=utf-8".to_string(),
            )]),
            body: br#"{"a":1,"b":2}"#.to_vec(),
        };
        let prob_b = HttpResponseSnapshot {
            status: 200,
            headers: prob_a.headers.clone(),
            body: br#"{"b":2,"a":1}"#.to_vec(),
        };
        assert!(
            compare_http_responses("http-problem-json", &prob_a, &prob_b, &BTreeMap::new())
                .is_empty()
        );

        let json_num_a = json_snapshot(200, "1");
        let json_num_b = json_snapshot(200, "1.0");
        assert!(
            compare_http_responses(
                "http-json-num-eq",
                &json_num_a,
                &json_num_b,
                &BTreeMap::new()
            )
            .is_empty()
        );

        for (raw, leak) in [
            (r#"{"token":S3"CRET"}"#, "CRET"),
            (r#"{"token":abc"SECRET"#, "SECRET"),
            (r#"{"token":"S3"CRET"}"#, "CRET"),
            (r#"{"token":[1]SECRET}"#, "SECRET"),
            (r#"{"token":{"a":1}SECRET}"#, "SECRET"),
            (r#"{"token":S3"C,RET"}"#, "RET"),
            (
                r#"{"token":"[REDACTED sha256:0123456789ab]"SECRET}"#,
                "SECRET",
            ),
        ] {
            let leg = HttpResponseSnapshot {
                status: 200,
                headers: BTreeMap::from([("content-type".to_string(), "text/plain".to_string())]),
                body: raw.as_bytes().to_vec(),
            };
            let cand = HttpResponseSnapshot {
                status: 200,
                headers: leg.headers.clone(),
                body: b"ok".to_vec(),
            };
            let m = compare_http_responses("http-prim-quote", &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(
                !m[0].legacy.contains(leak),
                "leaked {leak} in {}",
                m[0].legacy
            );
            assert!(m[0].legacy.contains("[REDACTED sha256:"));
        }

        for bad_ct in [
            "text/plain, application/problem+json",
            "application/+json",
            "application/json; charset=utf-8, text/plain",
            r#"application/json; x="a,b", text/plain"#,
            r#"application/json; charset="unclosed"#,
        ] {
            let leg = HttpResponseSnapshot {
                status: 200,
                headers: BTreeMap::from([("content-type".to_string(), bad_ct.to_string())]),
                body: b"1".to_vec(),
            };
            let cand = HttpResponseSnapshot {
                status: 200,
                headers: leg.headers.clone(),
                body: b"1.0".to_vec(),
            };
            let m = compare_http_responses("http-bad-json-ct", &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert_eq!(m[0].kind, "body");
            assert_eq!(m[0].legacy, "1");
            assert_eq!(m[0].candidate, "1.0");
        }

        for good_ct in [
            "application/json; charset=utf-8",
            r#"application/json; charset="utf-8""#,
        ] {
            let leg = HttpResponseSnapshot {
                status: 200,
                headers: BTreeMap::from([("content-type".to_string(), good_ct.to_string())]),
                body: b"1".to_vec(),
            };
            let cand = HttpResponseSnapshot {
                status: 200,
                headers: leg.headers.clone(),
                body: b"1.0".to_vec(),
            };
            assert!(
                compare_http_responses("http-good-json-ct", &leg, &cand, &BTreeMap::new())
                    .is_empty()
            );
        }

        for (raw, leak) in [
            ("/api/remote-image/grant-loc-123", "grant-loc-123"),
            (
                "http://127.0.0.1:4317/api/remote-image/grant-loc-124",
                "grant-loc-124",
            ),
            ("/api/re\tmote-image/grant-loc-125", "grant-loc-125"),
            ("/api/remote-image%2Fgrant-loc-126", "grant-loc-126"),
        ] {
            let leg = HttpResponseSnapshot {
                status: 302,
                headers: BTreeMap::from([("location".to_string(), raw.to_string())]),
                body: Vec::new(),
            };
            let cand = HttpResponseSnapshot {
                status: 302,
                headers: BTreeMap::from([(
                    "location".to_string(),
                    "/api/other-target".to_string(),
                )]),
                body: Vec::new(),
            };
            let m = compare_http_responses("http-remote-image-hdr", &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert_eq!(m[0].path, "$location");
            assert!(
                !m[0].legacy.contains(leak),
                "leaked {leak} in {}",
                m[0].legacy
            );
            assert!(
                m[0].legacy.contains("[REDACTED sha256:"),
                "missing marker in {}",
                m[0].legacy
            );

            let mut ref_m = Vec::new();
            compare_header_value(
                "http-remote-image-ref",
                "referer",
                Some(raw.to_string()),
                Some("/api/other-target".to_string()),
                &mut ref_m,
            );
            assert_eq!(ref_m.len(), 1);
            assert!(
                !ref_m[0].legacy.contains(leak),
                "leaked {leak} in {}",
                ref_m[0].legacy
            );
            assert!(
                ref_m[0].legacy.contains("[REDACTED sha256:"),
                "missing marker in {}",
                ref_m[0].legacy
            );
        }
    }

    #[test]
    fn content_disposition_mismatch_and_missing_detection() {
        let mut legacy = json_snapshot(200, r#"{"ok":true}"#);
        legacy.headers.insert(
            "content-disposition".to_string(),
            r#"attachment; filename="session.json""#.to_string(),
        );
        let mut same = json_snapshot(200, r#"{"ok":true}"#);
        same.headers.insert(
            "content-disposition".to_string(),
            r#"  attachment; filename="session.json"  "#.to_string(),
        );
        assert!(compare_http_responses("cd-match", &legacy, &same, &BTreeMap::new()).is_empty());

        let missing_cand = json_snapshot(200, r#"{"ok":true}"#);
        let missing_m =
            compare_http_responses("cd-missing", &legacy, &missing_cand, &BTreeMap::new());
        assert_eq!(missing_m.len(), 1);
        assert_eq!(missing_m[0].kind, "header");
        assert_eq!(missing_m[0].path, "$content-disposition");
        assert_eq!(
            missing_m[0].legacy,
            r#"attachment; filename="session.json""#
        );
        assert_eq!(missing_m[0].candidate, "<none>");

        let extra_m = compare_http_responses("cd-extra", &missing_cand, &legacy, &BTreeMap::new());
        assert_eq!(extra_m.len(), 1);
        assert_eq!(extra_m[0].kind, "header");
        assert_eq!(extra_m[0].path, "$content-disposition");
        assert_eq!(extra_m[0].legacy, "<none>");
        assert_eq!(
            extra_m[0].candidate,
            r#"attachment; filename="session.json""#
        );

        let mut diff_cand = json_snapshot(200, r#"{"ok":true}"#);
        diff_cand.headers.insert(
            "content-disposition".to_string(),
            r#"inline; filename="other.json""#.to_string(),
        );
        let diff_m = compare_http_responses("cd-diff", &legacy, &diff_cand, &BTreeMap::new());
        assert_eq!(diff_m.len(), 1);
        assert_eq!(diff_m[0].kind, "header");
        assert_eq!(diff_m[0].path, "$content-disposition");
    }
}
