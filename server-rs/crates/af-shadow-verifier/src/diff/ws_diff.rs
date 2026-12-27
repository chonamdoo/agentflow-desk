use std::collections::{BTreeMap, BTreeSet};

use crate::cassette::VolatileFieldRule;
use crate::diff::http_diff::{compare_header_value, compare_response_headers};
use crate::diff::redact::{format_json_doc_preview, redact_sensitive_text, sha256_short_hex};
use crate::diff::{
    DiffContext, HeaderCompareOptions, Mismatch, WsFrameSnapshot, check_volatile_invariants,
    diff_json_doc_recursive, make_mismatch, parse_json_doc,
};

fn decode_even_ascii_hex(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

fn format_ws_non_text_preview(kind: &str, text: &str) -> String {
    if matches!(kind, "binary" | "ping" | "pong") {
        let decoded = decode_even_ascii_hex(text);
        let raw = decoded.as_deref().unwrap_or(text.as_bytes());
        let digest = sha256_short_hex(raw);
        return format!("<{kind}:len={},sha256={digest}>", raw.len());
    }
    redact_sensitive_text(text)
}

pub fn compare_ws_transcripts_with_options(
    case_id: &str,
    legacy_headers: &BTreeMap<String, String>,
    legacy: &[WsFrameSnapshot],
    candidate_headers: &BTreeMap<String, String>,
    candidate: &[WsFrameSnapshot],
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

    compare_response_headers(
        case_id,
        legacy_headers,
        candidate_headers,
        options,
        &mut ctx.mismatches,
    );
    for header_name in ["sec-websocket-protocol", "sec-websocket-extensions"] {
        let legacy_val = legacy_headers
            .get(header_name)
            .map(|s| s.trim().to_string());
        let candidate_val = candidate_headers
            .get(header_name)
            .map(|s| s.trim().to_string());
        compare_header_value(
            case_id,
            header_name,
            legacy_val,
            candidate_val,
            &mut ctx.mismatches,
        );
    }

    let shared = legacy.len().min(candidate.len());

    for idx in 0..shared {
        let lf = &legacy[idx];
        let cf = &candidate[idx];
        let frame_path = format!("$[{idx}]");

        if lf.kind != cf.kind {
            ctx.mismatches.push(make_mismatch(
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

        if lf.kind == "text" {
            let legacy_json = parse_json_doc(lf.text.as_bytes());
            let candidate_json = parse_json_doc(cf.text.as_bytes());
            match (legacy_json, candidate_json) {
                (Some(lv), Some(cv)) => {
                    diff_json_doc_recursive(
                        &mut ctx,
                        &frame_path,
                        &frame_path,
                        Some("$"),
                        &lv,
                        &cv,
                    );
                }
                (Some(lv), None) => {
                    ctx.mismatches.push(make_mismatch(
                        case_id,
                        "ws_frame_text",
                        &frame_path,
                        format_json_doc_preview(&frame_path, &lv),
                        redact_sensitive_text(&cf.text),
                        "json",
                        "text",
                    ));
                }
                (None, Some(cv)) => {
                    ctx.mismatches.push(make_mismatch(
                        case_id,
                        "ws_frame_text",
                        &frame_path,
                        redact_sensitive_text(&lf.text),
                        format_json_doc_preview(&frame_path, &cv),
                        "text",
                        "json",
                    ));
                }
                (None, None) => {
                    if lf.text != cf.text {
                        ctx.mismatches.push(make_mismatch(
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
        } else if lf.text != cf.text {
            ctx.mismatches.push(make_mismatch(
                case_id,
                "ws_frame_text",
                &frame_path,
                format_ws_non_text_preview(&lf.kind, &lf.text),
                format_ws_non_text_preview(&cf.kind, &cf.text),
                &lf.kind,
                &cf.kind,
            ));
        }
    }

    if legacy.len() != candidate.len() {
        ctx.mismatches.push(make_mismatch(
            case_id,
            "ws_frame_count",
            "$",
            legacy.len().to_string(),
            candidate.len().to_string(),
            "frame_count",
            "frame_count",
        ));
    }

    check_volatile_invariants(&mut ctx);

    ctx.mismatches
}

pub fn compare_ws_transcripts(
    case_id: &str,
    legacy: &[WsFrameSnapshot],
    candidate: &[WsFrameSnapshot],
    volatile: &BTreeMap<String, VolatileFieldRule>,
) -> Vec<Mismatch> {
    compare_ws_transcripts_with_options(
        case_id,
        &BTreeMap::new(),
        legacy,
        &BTreeMap::new(),
        candidate,
        volatile,
        &HeaderCompareOptions::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_frame_divergence_and_forbidden_error_volatile_checks() {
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

        let mut forbidden_vol = BTreeMap::new();
        forbidden_vol.insert(
            "$[0].error.code".to_string(),
            VolatileFieldRule::NonEmptyString,
        );
        let err_frame = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"error":{"code":"bad"}}"#.to_string(),
        }];
        let forbidden = compare_ws_transcripts("ws-err", &err_frame, &err_frame, &forbidden_vol);
        assert!(
            forbidden
                .iter()
                .any(|m| m.kind == "forbidden_volatile_rule")
        );
    }

    #[test]
    fn catches_101_csp_protocol_and_extensions_mismatches() {
        let frames = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"ok":true}"#.to_string(),
        }];
        let mut legacy_headers = BTreeMap::new();
        legacy_headers.insert("sec-websocket-protocol".to_string(), "chat".to_string());
        let mut candidate_headers = BTreeMap::new();
        candidate_headers.insert(
            "content-security-policy".to_string(),
            "default-src 'self'".to_string(),
        );
        candidate_headers.insert(
            "sec-websocket-protocol".to_string(),
            "superchat".to_string(),
        );
        candidate_headers.insert(
            "sec-websocket-extensions".to_string(),
            "permessage-deflate".to_string(),
        );
        let opts = HeaderCompareOptions {
            legacy_host: Some("127.0.0.1:4100".to_string()),
            candidate_host: Some("127.0.0.1:4200".to_string()),
            legacy_port: Some(4100),
            candidate_port: Some(4200),
            normalize_host_port: true,
            ..Default::default()
        };
        let mismatches = compare_ws_transcripts_with_options(
            "ws-101-headers",
            &legacy_headers,
            &frames,
            &candidate_headers,
            &frames,
            &BTreeMap::new(),
            &opts,
        );
        let paths: Vec<&str> = mismatches.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(mismatches.len(), 3);
        assert!(paths.contains(&"$content-security-policy"));
        assert!(paths.contains(&"$sec-websocket-protocol"));
        assert!(paths.contains(&"$sec-websocket-extensions"));
    }

    #[test]
    fn binary_frames_compare_raw_hex_without_json_number_parsing() {
        let legacy = vec![WsFrameSnapshot {
            kind: "binary".to_string(),
            text: "1e03".to_string(),
        }];
        let different = vec![WsFrameSnapshot {
            kind: "binary".to_string(),
            text: "1000".to_string(),
        }];
        let mismatches =
            compare_ws_transcripts("ws-bin-diff", &legacy, &different, &BTreeMap::new());
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].kind, "ws_frame_text");

        assert!(
            compare_ws_transcripts("ws-bin-same", &legacy, &legacy, &BTreeMap::new()).is_empty()
        );
    }

    #[test]
    fn ws_text_frame_exact_numeric_precision_catches_f64_rounding() {
        let legacy = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"x":1.0000000000000001,"big":9007199254740993}"#.to_string(),
        }];
        let candidate = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"x":1,"big":9007199254740992.0}"#.to_string(),
        }];
        let mismatches =
            compare_ws_transcripts("ws-num-prec", &legacy, &candidate, &BTreeMap::new());
        assert_eq!(mismatches.len(), 2);
        assert_eq!(mismatches[0].path, "$[0].big");
        assert_eq!(mismatches[0].legacy, "9007199254740993");
        assert_eq!(mismatches[0].candidate, "9007199254740992.0");
        assert_eq!(mismatches[1].path, "$[0].x");
        assert_eq!(mismatches[1].legacy, "1.0000000000000001");
        assert_eq!(mismatches[1].candidate, "1");

        let equiv_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"a":1.0,"b":1e2,"c":-0.0}"#.to_string(),
        }];
        let equiv_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"a":1,"b":100.0,"c":0}"#.to_string(),
        }];
        assert!(
            compare_ws_transcripts("ws-num-eq", &equiv_a, &equiv_b, &BTreeMap::new()).is_empty()
        );

        let sens_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":123456789,"secret":1.0000000000000001}"#.to_string(),
        }];
        let sens_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":987654321,"secret":1}"#.to_string(),
        }];
        let sens_mismatches =
            compare_ws_transcripts("ws-num-redact", &sens_a, &sens_b, &BTreeMap::new());
        assert_eq!(sens_mismatches.len(), 2);
        for m in &sens_mismatches {
            assert!(m.legacy.starts_with("[REDACTED sha256:"));
            assert!(m.candidate.starts_with("[REDACTED sha256:"));
            assert!(!m.legacy.contains("123456789"));
            assert!(!m.candidate.contains("987654321"));
        }

        let mut volatile = BTreeMap::new();
        volatile.insert("$.val".to_string(), VolatileFieldRule::NumberNonNegative);
        let neg_tiny = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"val":-1e-400}"#.to_string(),
        }];
        let ok_zero = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"val":-0.0}"#.to_string(),
        }];
        assert!(compare_ws_transcripts("ws-neg-zero", &ok_zero, &ok_zero, &volatile).is_empty());
        let vol_mismatches = compare_ws_transcripts("ws-neg-tiny", &neg_tiny, &ok_zero, &volatile);
        assert_eq!(vol_mismatches.len(), 1);
        assert_eq!(vol_mismatches[0].kind, "volatile_rule");
        assert_eq!(vol_mismatches[0].legacy, "-1e-400");
    }

    #[test]
    fn ws_json_doc_handles_out_of_f64_range_numbers_redaction_and_volatile_rules() {
        let tok_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":1e400}"#.to_string(),
        }];
        let tok_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":2e400}"#.to_string(),
        }];
        let tok_mismatches =
            compare_ws_transcripts("ws-1e400-tok", &tok_a, &tok_b, &BTreeMap::new());
        assert_eq!(tok_mismatches.len(), 1);
        assert_eq!(tok_mismatches[0].path, "$[0].token");
        assert!(tok_mismatches[0].legacy.starts_with("[REDACTED sha256:"));
        assert!(tok_mismatches[0].candidate.starts_with("[REDACTED sha256:"));
        assert!(!tok_mismatches[0].legacy.contains("1e400"));
        assert!(!tok_mismatches[0].candidate.contains("2e400"));

        let non_json = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: "not-json".to_string(),
        }];
        let frame_mismatches =
            compare_ws_transcripts("ws-1e400-nonjson", &tok_a, &non_json, &BTreeMap::new());
        assert_eq!(frame_mismatches.len(), 1);
        assert_eq!(frame_mismatches[0].kind, "ws_frame_text");
        assert!(!frame_mismatches[0].legacy.contains("1e400"));
        assert!(frame_mismatches[0].legacy.contains("[REDACTED sha256:"));

        let eq_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"val":1e400}"#.to_string(),
        }];
        let eq_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"val":10e399}"#.to_string(),
        }];
        assert!(compare_ws_transcripts("ws-1e400-eq", &eq_a, &eq_b, &BTreeMap::new()).is_empty());

        let mut val_vol = BTreeMap::new();
        val_vol.insert("$.val".to_string(), VolatileFieldRule::NumberNonNegative);
        assert!(compare_ws_transcripts("ws-vol-1e400", &eq_a, &eq_b, &val_vol).is_empty());

        let neg_huge = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"val":-1e400}"#.to_string(),
        }];
        let neg_tiny = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"val":-1e-400}"#.to_string(),
        }];
        let fail_huge = compare_ws_transcripts("ws-vol-neg-huge", &neg_huge, &eq_a, &val_vol);
        assert_eq!(fail_huge.len(), 1);
        assert_eq!(fail_huge[0].kind, "volatile_rule");
        let fail_tiny = compare_ws_transcripts("ws-vol-neg-tiny", &neg_tiny, &eq_a, &val_vol);
        assert_eq!(fail_tiny.len(), 1);
        assert_eq!(fail_tiny[0].kind, "volatile_rule");

        let mut sens_vol = BTreeMap::new();
        sens_vol.insert("$.value".to_string(), VolatileFieldRule::NumberNonNegative);
        sens_vol.insert("$.ticket".to_string(), VolatileFieldRule::NumberNonNegative);
        let sens_bad = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"value":-1e-400,"ticket":-1e400}"#.to_string(),
        }];
        let sens_ok = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"value":1e400,"ticket":10}"#.to_string(),
        }];
        let sens_vol_mismatches =
            compare_ws_transcripts("ws-vol-sens", &sens_bad, &sens_ok, &sens_vol);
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
        let tok_neg = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":-1e400}"#.to_string(),
        }];
        let tok_vol_mismatches = compare_ws_transcripts("ws-vol-tok", &tok_neg, &tok_a, &tok_vol);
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
    fn ws_redacts_unparseable_json_secrets_and_sensitive_boolean_mismatches() {
        let deep_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: format!(
                "{{\"token\":1e400,\"deep\":{}1{}}}",
                "[".repeat(140),
                "]".repeat(140)
            ),
        }];
        let deep_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: format!(
                "{{\"token\":2e400,\"deep\":{}1{}}}",
                "[".repeat(140),
                "]".repeat(140)
            ),
        }];
        let deep_mismatches =
            compare_ws_transcripts("ws-deep-json", &deep_a, &deep_b, &BTreeMap::new());
        assert_eq!(deep_mismatches.len(), 1);
        assert!(!deep_mismatches[0].legacy.contains("1e400"));
        assert!(!deep_mismatches[0].candidate.contains("2e400"));
        assert!(deep_mismatches[0].legacy.contains("[REDACTED sha256:"));
        assert!(deep_mismatches[0].candidate.contains("[REDACTED sha256:"));

        let surr_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":"S3CRET","s":"\ud800"}"#.to_string(),
        }];
        let surr_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":12345,"s":"\ud800"}"#.to_string(),
        }];
        let surr_mismatches =
            compare_ws_transcripts("ws-surr-json", &surr_a, &surr_b, &BTreeMap::new());
        assert_eq!(surr_mismatches.len(), 1);
        assert!(!surr_mismatches[0].legacy.contains("S3CRET"));
        assert!(!surr_mismatches[0].candidate.contains("12345"));

        let bool_tok_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":true,"ok":true}"#.to_string(),
        }];
        let bool_tok_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":false,"ok":false}"#.to_string(),
        }];
        let bool_mismatches =
            compare_ws_transcripts("ws-bool", &bool_tok_a, &bool_tok_b, &BTreeMap::new());
        assert_eq!(bool_mismatches.len(), 2);
        assert_eq!(bool_mismatches[0].path, "$[0].ok");
        assert_eq!(bool_mismatches[0].legacy, "true");
        assert_eq!(bool_mismatches[0].candidate, "false");
        assert_eq!(bool_mismatches[1].path, "$[0].token");
        assert!(bool_mismatches[1].legacy.starts_with("[REDACTED sha256:"));
        assert!(
            bool_mismatches[1]
                .candidate
                .starts_with("[REDACTED sha256:")
        );

        let nested_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"msg":"{\"token\":\"S3CRET\"}","s":"\ud800"}"#.to_string(),
        }];
        let nested_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"msg":"{\"token\":\"OTHER\"}","s":"\ud800"}"#.to_string(),
        }];
        let nested_mismatches =
            compare_ws_transcripts("ws-nested-surr", &nested_a, &nested_b, &BTreeMap::new());
        assert_eq!(nested_mismatches.len(), 1);
        assert!(!nested_mismatches[0].legacy.contains("S3CRET"));
        assert!(!nested_mismatches[0].candidate.contains("OTHER"));
        assert!(nested_mismatches[0].legacy.contains("[REDACTED sha256:"));

        let win_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"e":"open \"C:\\Users\\Éric\": x"}"#.to_string(),
        }];
        let win_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"e":"other"}"#.to_string(),
        }];
        let win_mismatches =
            compare_ws_transcripts("ws-win-eric", &win_a, &win_b, &BTreeMap::new());
        assert_eq!(win_mismatches.len(), 1);

        let code_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"pairing":{"code":"PAIR-1234"},"code":"dc_secret_xyz","statusCode":200}"#
                .to_string(),
        }];
        let code_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"pairing":{"code":"PAIR-9999"},"code":"dc_secret_other","statusCode":500}"#
                .to_string(),
        }];
        let code_mismatches =
            compare_ws_transcripts("ws-codes", &code_a, &code_b, &BTreeMap::new());
        assert_eq!(code_mismatches.len(), 3);
        let status_m = code_mismatches
            .iter()
            .find(|m| m.path == "$[0].statusCode")
            .unwrap();
        assert_eq!(status_m.legacy, "200");
        assert_eq!(status_m.candidate, "500");
        for p in ["$[0].code", "$[0].pairing.code"] {
            let m = code_mismatches.iter().find(|m| m.path == p).unwrap();
            assert!(m.legacy.starts_with("[REDACTED sha256:"));
            assert!(m.candidate.starts_with("[REDACTED sha256:"));
            assert!(!m.legacy.contains("PAIR-1234"));
            assert!(!m.legacy.contains("dc_secret_xyz"));
        }

        let unclosed_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"msg":"{\"token\":\"S3CRET\""#.to_string(),
        }];
        let unclosed_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"msg":"{\"token\":\"OTHER\""#.to_string(),
        }];
        let unclosed_mismatches =
            compare_ws_transcripts("ws-unclosed", &unclosed_a, &unclosed_b, &BTreeMap::new());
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
            let leg = vec![WsFrameSnapshot {
                kind: "text".to_string(),
                text: payload.to_string(),
            }];
            let cand = vec![WsFrameSnapshot {
                kind: "text".to_string(),
                text: "ok".to_string(),
            }];
            let mismatches = compare_ws_transcripts(
                &format!("ws-stray-peek-{idx}"),
                &leg,
                &cand,
                &BTreeMap::new(),
            );
            assert_eq!(mismatches.len(), 1);
            for leak in forbidden {
                assert!(
                    !mismatches[0].legacy.contains(leak),
                    "ws legacy leaked {leak} in {}",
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

        let rej_key_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"{\"code\":\"KEY_S3CRET\"}":1,"{\"token\":\"TOK_KEY\"}":{"secret":"INNER_S3CRET"},"s":"\ud800"}"#
                .to_string(),
        }];
        let rej_key_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: "ok".to_string(),
        }];
        let rej_key_mismatches = compare_ws_transcripts(
            "ws-rejected-json-key",
            &rej_key_a,
            &rej_key_b,
            &BTreeMap::new(),
        );
        assert_eq!(rej_key_mismatches.len(), 1);
        for leak in ["KEY_S3CRET", "TOK_KEY", "INNER_S3CRET"] {
            assert!(!rej_key_mismatches[0].legacy.contains(leak));
        }
        assert!(rej_key_mismatches[0].legacy.contains("[REDACTED sha256:"));

        let valid_key_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"{\"code\":\"KEY_S3CRET\"}":{"secret":"INNER_S3CRET"}}"#.to_string(),
        }];
        let valid_key_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: "null".to_string(),
        }];
        let valid_key_mismatches = compare_ws_transcripts(
            "ws-valid-json-key",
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

        let key_path_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"{\"code\":\"KEY_S3CRET\"}":1}"#.to_string(),
        }];
        let key_path_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"{\"code\":\"KEY_S3CRET\"}":2}"#.to_string(),
        }];
        let key_path_mismatches = compare_ws_transcripts(
            "ws-key-path-diff",
            &key_path_a,
            &key_path_b,
            &BTreeMap::new(),
        );
        assert_eq!(key_path_mismatches.len(), 1);
        assert!(!key_path_mismatches[0].path.contains("KEY_S3CRET"));
        assert!(!key_path_mismatches[0].legacy.contains("KEY_S3CRET"));
        assert!(!key_path_mismatches[0].candidate.contains("KEY_S3CRET"));
        assert!(key_path_mismatches[0].path.contains("[REDACTED sha256:"));

        let query_key_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"https://x?token=KEY_S3CRET":1}"#.to_string(),
        }];
        let query_key_empty = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{}"#.to_string(),
        }];
        for (id, leg, cand) in [
            ("ws-missing-query-key", &query_key_a, &query_key_empty),
            ("ws-extra-query-key", &query_key_empty, &query_key_a),
        ] {
            let qm = compare_ws_transcripts(id, leg, cand, &BTreeMap::new());
            assert_eq!(qm.len(), 1);
            assert!(!qm[0].path.contains("KEY_S3CRET"));
            assert!(!qm[0].legacy.contains("KEY_S3CRET"));
            assert!(!qm[0].candidate.contains("KEY_S3CRET"));
            assert!(qm[0].path.contains("[REDACTED sha256:"));
        }

        let trimmed_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"code ":"dc_secret"}"#.to_string(),
        }];
        let trimmed_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"code ":"dc_other"}"#.to_string(),
        }];
        let trimmed_mismatches =
            compare_ws_transcripts("ws-trimmed-code", &trimmed_a, &trimmed_b, &BTreeMap::new());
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

        let sub_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":{"SECRET_SUBKEY":1}}"#.to_string(),
        }];
        let sub_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":{"SECRET_SUBKEY":2}}"#.to_string(),
        }];
        let sub_empty = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"token":{}}"#.to_string(),
        }];
        for (id, leg, cand) in [
            ("ws-sens-sub-diff", &sub_a, &sub_b),
            ("ws-sens-sub-missing", &sub_a, &sub_empty),
            ("ws-sens-sub-extra", &sub_empty, &sub_a),
        ] {
            let m = compare_ws_transcripts(id, leg, cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(!m[0].path.contains("SECRET_SUBKEY"));
            assert!(!m[0].legacy.contains("SECRET_SUBKEY"));
            assert!(!m[0].candidate.contains("SECRET_SUBKEY"));
            assert!(m[0].path.contains("[REDACTED sha256:"));
        }

        let esc_key_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"https://x\u003ftoken\u003dESC_S3CRET":1,"s":"\ud800""#.to_string(),
        }];
        let esc_val_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"u":"https://x\u003ftoken\u003dVAL_S3CRET","s":"\ud800""#.to_string(),
        }];
        let ok_plain = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: "ok".to_string(),
        }];
        let esc_key_m =
            compare_ws_transcripts("ws-esc-key", &esc_key_a, &ok_plain, &BTreeMap::new());
        assert_eq!(esc_key_m.len(), 1);
        assert!(!esc_key_m[0].legacy.contains("ESC_S3CRET"));
        let esc_val_m =
            compare_ws_transcripts("ws-esc-val", &esc_val_a, &ok_plain, &BTreeMap::new());
        assert_eq!(esc_val_m.len(), 1);
        assert!(!esc_val_m[0].legacy.contains("VAL_S3CRET"));

        for colonless in [
            r#"["Bearer\u0020NO_COLON_S3CRET""#,
            r#"["/cb\u003ftoken\u003dNO_COLON_TOK""#,
            "Bearer\tTAB_S3CRET",
            "Bearer\nNL_S3CRET",
        ] {
            let frames = vec![WsFrameSnapshot {
                kind: "text".to_string(),
                text: colonless.to_string(),
            }];
            let m = compare_ws_transcripts("ws-colonless", &frames, &ok_plain, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(!m[0].legacy.contains("NO_COLON_S3CRET"));
            assert!(!m[0].legacy.contains("NO_COLON_TOK"));
            assert!(!m[0].legacy.contains("TAB_S3CRET"));
            assert!(!m[0].legacy.contains("NL_S3CRET"));
            assert!(m[0].legacy.contains("[REDACTED sha256:"));
        }

        for (id, leg_s, cand_s, leaks) in [
            (
                "ws-cred-q",
                r#"{"credential?":"S1"}"#,
                r#"{"credential?":"S2"}"#,
                &["S1", "S2"][..],
            ),
            (
                "ws-pass-q",
                r#"{"password?":"hunter2"}"#,
                r#"{"password?":"hunter3"}"#,
                &["hunter2", "hunter3"][..],
            ),
            (
                "ws-url-direct",
                r#"{"https://x?token=S":"DIRECT_VAL1"}"#,
                r#"{"https://x?token=S":"DIRECT_VAL2"}"#,
                &["DIRECT_VAL1", "DIRECT_VAL2"][..],
            ),
        ] {
            let leg = vec![WsFrameSnapshot {
                kind: "text".to_string(),
                text: leg_s.to_string(),
            }];
            let cand = vec![WsFrameSnapshot {
                kind: "text".to_string(),
                text: cand_s.to_string(),
            }];
            let m = compare_ws_transcripts(id, &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            for leak in leaks {
                assert!(!m[0].legacy.contains(leak));
                assert!(!m[0].candidate.contains(leak));
            }
            assert!(m[0].legacy.starts_with("[REDACTED sha256:"));
            assert!(m[0].candidate.starts_with("[REDACTED sha256:"));
        }

        let grant_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"id":"grant_secret_1","instanceId":"inst-1","expiresAt":"2026-01-01T00:00:00Z"}"#.to_string(),
        }];
        let grant_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"id":"grant_secret_2","instanceId":"inst-2","expiresAt":"2026-01-01T00:00:00Z"}"#.to_string(),
        }];
        let grant_m = compare_ws_transcripts("ws-grant-id", &grant_a, &grant_b, &BTreeMap::new());
        assert_eq!(grant_m.len(), 2);
        let id_m = grant_m.iter().find(|m| m.path == "$[0].id").unwrap();
        assert!(!id_m.legacy.contains("grant_secret_1"));
        assert!(!id_m.candidate.contains("grant_secret_2"));
        assert!(id_m.legacy.starts_with("[REDACTED sha256:"));
        assert!(id_m.candidate.starts_with("[REDACTED sha256:"));
        let inst_m = grant_m
            .iter()
            .find(|m| m.path == "$[0].instanceId")
            .unwrap();
        assert_eq!(inst_m.legacy, "\"inst-1\"");
        assert_eq!(inst_m.candidate, "\"inst-2\"");

        let url_ts_a = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"https://x?token=SECRET":{"ts":1}}"#.to_string(),
        }];
        let url_ts_b = vec![WsFrameSnapshot {
            kind: "text".to_string(),
            text: r#"{"https://x?token=SECRET":{"ts":2}}"#.to_string(),
        }];
        let url_ts_m = compare_ws_transcripts("ws-url-ts", &url_ts_a, &url_ts_b, &BTreeMap::new());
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
            let leg = vec![WsFrameSnapshot {
                kind: "text".to_string(),
                text: ws_payload.to_string(),
            }];
            let cand = vec![WsFrameSnapshot {
                kind: "text".to_string(),
                text: "ok".to_string(),
            }];
            let m = compare_ws_transcripts("ws-unicode-ws", &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(
                !m[0].legacy.contains(secret),
                "leaked {secret} in {}",
                m[0].legacy
            );
            assert!(m[0].legacy.contains("[REDACTED sha256:"));
        }

        let bin_secret_hex: String =
            br#"{"token":"SUPER_SECRET_BIN"}"#.iter().map(|b| format!("{b:02x}")).collect();
        let other_hex: String = b"ok".iter().map(|b| format!("{b:02x}")).collect();
        for kind in ["binary", "ping", "pong"] {
            let leg = vec![WsFrameSnapshot {
                kind: kind.to_string(),
                text: bin_secret_hex.clone(),
            }];
            let cand = vec![WsFrameSnapshot {
                kind: kind.to_string(),
                text: other_hex.clone(),
            }];
            let m = compare_ws_transcripts("ws-bin-no-hex-leak", &leg, &cand, &BTreeMap::new());
            assert_eq!(m.len(), 1);
            assert!(m[0].legacy.starts_with(&format!("<{kind}:len=28,sha256=")));
            assert!(
                m[0].candidate
                    .starts_with(&format!("<{kind}:len=2,sha256="))
            );
            assert!(!m[0].legacy.contains(&bin_secret_hex));
            assert!(!m[0].legacy.contains("SUPER_SECRET_BIN"));
        }
    }
}
