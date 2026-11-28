use std::collections::{BTreeMap, HashMap};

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
            let mut next_suffix: HashMap<String, usize> = HashMap::new();
            for (k, v) in map {
                let mut safe_key = redact_json_key_for_display(k);
                if out.contains_key(&safe_key) {
                    let base = safe_key;
                    let counter = next_suffix.entry(base.clone()).or_insert(2);
                    loop {
                        let candidate = format!("{base}#{}", *counter);
                        *counter += 1;
                        if !out.contains_key(&candidate) {
                            safe_key = candidate;
                            break;
                        }
                    }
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

    use crate::diff::parse_json_doc;

    use super::*;

    fn single_field_doc_preview(value: &str) -> String {
        let doc = JsonDoc::Object(BTreeMap::from([(
            "v".to_string(),
            JsonDoc::String(value.to_string()),
        )]));
        format_json_doc_preview("$", &doc)
    }

    #[test]
    fn fail_closed_json_and_json_doc_redaction_cover_all_vectors() {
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
            "\u{feff}{\"token\":\"BOM_S3CRET\"",
            &deep,
        ] {
            let out = redact_sensitive_text(malformed);
            assert_eq!(out, redacted_marker(malformed), "failed for {malformed}");
        }

        let valid_key_doc = parse_json_doc(
            br#"{"{\"code\":\"KEY_S3CRET\"}":1,"{\"token\":\"TOK_KEY\"}":{"secret":"INNER_S3CRET"}}"#,
        )
        .unwrap();
        let valid_key_preview = format_json_doc_preview("$", &valid_key_doc);
        assert!(!valid_key_preview.contains("KEY_S3CRET"));
        assert!(!valid_key_preview.contains("TOK_KEY"));
        assert!(!valid_key_preview.contains("INNER_S3CRET"));
        assert_eq!(valid_key_preview.matches("[REDACTED sha256:").count(), 3);

        let trimmed_doc = parse_json_doc(br#"{"code ":"dc_secret"}"#).unwrap();
        let trimmed_preview = format_json_doc_preview("$", &trimmed_doc);
        assert!(!trimmed_preview.contains("dc_secret"));
        assert!(trimmed_preview.contains("[REDACTED sha256:"));

        let colliding_doc =
            parse_json_doc(br#"{"x?token=A":"first","x?token=%41":"second"}"#).unwrap();
        let JsonDoc::Object(colliding_map) = redact_json_doc(&colliding_doc) else {
            panic!("expected redacted object");
        };
        assert_eq!(colliding_map.len(), 2);
        assert!(colliding_map.keys().any(|k| k.ends_with("#2")));

        let mut many_colliding = BTreeMap::new();
        for idx in 0..5000 {
            let spaces = " ".repeat((idx % 20) + 1);
            many_colliding.insert(
                format!("x?token={spaces}S{idx}"),
                JsonDoc::Number(idx.to_string()),
            );
        }
        let col_start = Instant::now();
        let JsonDoc::Object(many_out) = redact_json_doc(&JsonDoc::Object(many_colliding)) else {
            panic!("expected redacted object");
        };
        assert!(col_start.elapsed() < Duration::from_millis(500));
        assert_eq!(many_out.len(), 5000);

        let existing_marker_json = r#"{"token":"[REDACTED sha256:0123456789ab]"}"#;
        let existing_doc = parse_json_doc(existing_marker_json.as_bytes()).unwrap();
        assert_eq!(
            serialize_json_doc(&redact_json_doc(&existing_doc)),
            existing_marker_json
        );
        assert_eq!(
            format_json_doc_preview("$", &existing_doc),
            existing_marker_json
        );
        assert_eq!(
            format_json_doc_preview(
                "$.token",
                &JsonDoc::String("[REDACTED sha256:0123456789ab]".to_string())
            ),
            "[REDACTED sha256:0123456789ab]"
        );

        assert!(path_has_sensitive_segment(r#"$["credential?"]"#));
        assert!(path_has_sensitive_segment(r#"$["password?"]"#));
        assert!(path_has_sensitive_segment(r#"$["https://x?token=S"]"#));
        assert!(!path_has_sensitive_segment(r#"$["https://x?token=S"].ts"#));
        assert!(!path_taints_children(r#"$["https://x?token=S"]"#));
        assert!(path_taints_children(r#"$["credential?"]"#));

        let json_url_preview =
            single_field_doc_preview("https://alice:s3cret,1@h/api/remote-image/grant-a%3Ffoo");
        assert!(!json_url_preview.contains("alice"));
        assert!(!json_url_preview.contains("s3cret,1"));
        assert!(!json_url_preview.contains("grant-a"));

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
        assert!(start.elapsed() < Duration::from_millis(200));
        assert!(out_zero.contains("[REDACTED sha256:"));

        let adversarial_no_at = "http:".repeat(40_000);
        let start_no_at = Instant::now();
        let out_no_at = redact_sensitive_text(&adversarial_no_at);
        assert!(start_no_at.elapsed() < Duration::from_millis(200));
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
            ("https://alice:p[1]{2} w@h/a", &["alice", "p[1]{2} w"][..]),
            (
                "https%3A%2F%2Falice%3As3cret%40example.com%2Fp",
                &["alice", "s3cret"][..],
            ),
            (
                "https://proxy/https://alice:s3cret,1@h/api/remote-image/grant-a%3Ffoo/other/grant-a%23bar",
                &["alice", "s3cret,1", "grant-a"][..],
            ),
        ] {
            let txt = redact_sensitive_text(raw);
            let hdr_ref = redact_header_preview("referer", raw);
            let hdr_refresh = redact_header_preview("refresh", raw);
            for out in [&txt, &hdr_ref, &hdr_refresh] {
                for leak in leaks {
                    assert!(!out.contains(leak), "leaked {leak} in {out} from {raw}");
                }
                assert!(out.contains("[REDACTED"), "missing marker in {out}");
            }
            if raw.is_ascii() {
                let mut hmap = HeaderMap::new();
                hmap.insert("refresh", HeaderValue::from_str(raw).expect("hdr val"));
                let hmap_out = redact_headers(&hmap);
                let hmap_val = hmap_out.get("refresh").expect("refresh hdr");
                for leak in leaks {
                    assert!(!hmap_val.contains(leak), "leaked {leak} in {hmap_val}");
                }
                assert!(hmap_val.contains("[REDACTED"));
            }
        }
    }
}
