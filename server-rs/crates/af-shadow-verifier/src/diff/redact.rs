use std::collections::BTreeMap;

pub use af_redact::*;

use crate::diff::JsonDoc;

fn write_json_doc(doc: &JsonDoc, out: &mut String) {
    match doc {
        JsonDoc::Null => out.push_str("null"),
        JsonDoc::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonDoc::Number(raw) => out.push_str(raw),
        JsonDoc::String(s) => push_json_escaped_str(s, out),
        JsonDoc::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_json_doc(item, out);
            }
            out.push(']');
        }
        JsonDoc::Object(map) => {
            out.push('{');
            for (idx, (k, v)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                push_json_escaped_str(k, out);
                out.push(':');
                write_json_doc(v, out);
            }
            out.push('}');
        }
    }
}

pub(crate) fn serialize_json_doc(doc: &JsonDoc) -> String {
    let mut out = String::new();
    write_json_doc(doc, &mut out);
    out
}

pub(crate) fn redact_json_doc(doc: &JsonDoc) -> JsonDoc {
    match doc {
        JsonDoc::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                let mut safe_key = redact_json_key_for_display(k);
                if out.contains_key(&safe_key) {
                    let base = safe_key;
                    let mut suffix = 2usize;
                    while out.contains_key(&format!("{base}#{suffix}")) {
                        suffix += 1;
                    }
                    safe_key = format!("{base}#{suffix}");
                }
                if is_sensitive_json_key(k) {
                    if let JsonDoc::String(s) = v
                        && is_exact_redacted_marker(s)
                    {
                        out.insert(safe_key, v.clone());
                    } else {
                        let serialized = serialize_json_doc(v);
                        out.insert(safe_key, JsonDoc::String(redacted_marker(&serialized)));
                    }
                } else {
                    out.insert(safe_key, redact_json_doc(v));
                }
            }
            JsonDoc::Object(out)
        }
        JsonDoc::Array(items) => JsonDoc::Array(items.iter().map(redact_json_doc).collect()),
        JsonDoc::String(s) => JsonDoc::String(redact_text_secrets_untruncated_json(s)),
        other => other.clone(),
    }
}

pub(crate) fn format_json_doc_preview(path: &str, doc: &JsonDoc) -> String {
    if path_has_sensitive_segment(path) {
        if let JsonDoc::String(s) = doc
            && is_exact_redacted_marker(s)
        {
            return s.clone();
        }
        let serialized = serialize_json_doc(doc);
        return redacted_marker(&serialized);
    }
    let redacted = redact_json_doc(doc);
    let serialized = serialize_json_doc(&redacted);
    truncate_preview(&serialized, 200)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use http::header::{HeaderMap, HeaderValue};

    use super::*;

    #[test]
    fn fail_closed_json_redacts_malformed_truncated_surrogate_and_deep_payloads() {
        let deep = format!(
            "{{\"token\":\"DEEP_S\",\"deep\":{}1{}}}",
            "[".repeat(140),
            "]".repeat(140)
        );
        for malformed in [
            r#"{"token":"S3CRET","s":"\ud800"}"#,
            r#"{"token":"S3CRET","nested":{"k":"v""#,
            r#"[{"token":"S3CRET"}, {"bad": "#,
            r#"{"token":S3CRET}"#,
            r#"{"a":{"token":"x"},"b":"SYNTHETIC_TAIL""#,
            &deep,
        ] {
            let out = redact_sensitive_text(malformed);
            assert_eq!(out, redacted_marker(malformed), "failed for {malformed}");
            assert!(!out.contains("S3CRET"));
            assert!(!out.contains("DEEP_S"));
            assert!(!out.contains("SYNTHETIC_TAIL"));
        }
    }

    #[test]
    fn valid_json_redacts_sensitive_keys_and_embedded_urls_without_slicing_markers() {
        let valid = r#"{"token":"S3CRET","ok":1,"url":"https://alice:pw@example.com/api/remote-image/grant-1?access_token=TOK"}"#;
        let out = redact_sensitive_text(valid);
        for leak in ["S3CRET", "alice", "pw", "grant-1", "TOK"] {
            assert!(!out.contains(leak), "leaked {leak} in {out}");
        }
        assert!(out.contains("\"ok\":1"));
        assert!(out.contains("[REDACTED sha256:"));

        let prefix = "x".repeat(190);
        let marker = redacted_marker("secret");
        let combined = format!("{prefix}{marker}tail");
        let truncated = truncate_preview(&combined, 200);
        assert!(!truncated.contains("tail"));
        assert!(!truncated.contains("[REDACTED sha256:"));
        assert_eq!(truncated, format!("{prefix}..."));
    }

    #[test]
    fn linear_url_scanner_handles_adversarial_inputs_and_edge_schemes() {
        let adversarial_zero_slash = format!("{}@host", "http:".repeat(40_000));
        let start = Instant::now();
        let out_zero = redact_sensitive_text(&adversarial_zero_slash);
        assert!(
            start.elapsed() < Duration::from_millis(200),
            "quadratic slowdown on zero-slash repeat"
        );
        assert!(out_zero.contains("[REDACTED sha256:"));

        let adversarial_no_at = "http:".repeat(40_000);
        let start_no_at = Instant::now();
        let out_no_at = redact_sensitive_text(&adversarial_no_at);
        assert!(
            start_no_at.elapsed() < Duration::from_millis(200),
            "quadratic slowdown on zero-slash without @"
        );
        assert_eq!(out_no_at.len(), 203);

        for (raw, leaks) in [
            ("x/https://alice:s3cret@h/a", &["alice", "s3cret"][..]),
            (
                "https://proxy/https://alice:s3cret@h/a",
                &["alice", "s3cret"][..],
            ),
            ("**https://alice:s3cret@h**", &["alice", "s3cret"][..]),
            ("_https://alice:s3cret@h", &["alice", "s3cret"][..]),
            ("링크https://alice:s3cret@h", &["alice", "s3cret"][..]),
            (
                "Refresh: 0; url=http:/alice:s3cret@h",
                &["alice", "s3cret"][..],
            ),
            ("http:alice:s3cret@h", &["alice", "s3cret"][..]),
            ("https://alice:s3cret,1@h/a", &["alice", "s3cret,1"][..]),
            ("https://alice:s3cret'1@h/a", &["alice", "s3cret'1"][..]),
            ("https://alice:s3cret%40h/a", &["alice", "s3cret"][..]),
            (
                "https://proxy/https://alice:s3cret,1@h/api/remote-image/grant-a%3Ffoo/other/grant-a%23bar",
                &["alice", "s3cret,1", "grant-a"][..],
            ),
        ] {
            let txt = redact_sensitive_text(raw);
            let hdr_ref = redact_header_preview("referer", raw);
            let hdr_refresh = redact_header_preview("refresh", raw);
            let mut hmap = HeaderMap::new();
            hmap.insert("refresh", HeaderValue::from_str(raw).expect("hdr val"));
            let hmap_out = redact_headers(&hmap);
            let hmap_val = hmap_out.get("refresh").expect("refresh hdr");
            for out in [&txt, &hdr_ref, &hdr_refresh, hmap_val] {
                for leak in leaks {
                    assert!(!out.contains(leak), "leaked {leak} in {out} from {raw}");
                }
                assert!(out.contains("[REDACTED"), "missing marker in {out}");
            }
        }
    }
}
