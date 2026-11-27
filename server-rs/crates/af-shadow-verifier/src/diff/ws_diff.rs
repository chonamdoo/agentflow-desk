use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::cassette::VolatileFieldRule;
use crate::diff::http_diff::{compare_header_value, compare_response_headers};
use crate::diff::redact::{format_json_preview, redact_sensitive_text};
use crate::diff::{
    DiffContext, HeaderCompareOptions, Mismatch, WsFrameSnapshot, check_volatile_invariants,
    collect_raw_json_numbers, diff_json_recursive, make_mismatch,
};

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
        raw_legacy_numbers: None,
        raw_candidate_numbers: None,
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
        let legacy_val = legacy_headers.get(header_name).map(|s| s.trim().to_string());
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
            let legacy_json = serde_json::from_str::<Value>(&lf.text);
            let candidate_json = serde_json::from_str::<Value>(&cf.text);
            match (legacy_json, candidate_json) {
                (Ok(lv), Ok(cv)) => {
                    ctx.raw_legacy_numbers =
                        collect_raw_json_numbers(lf.text.as_bytes(), &frame_path);
                    ctx.raw_candidate_numbers =
                        collect_raw_json_numbers(cf.text.as_bytes(), &frame_path);
                    diff_json_recursive(&mut ctx, &frame_path, Some("$"), &lv, &cv);
                }
                (Ok(lv), Err(_)) => {
                    ctx.mismatches.push(make_mismatch(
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
                    ctx.mismatches.push(make_mismatch(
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
                redact_sensitive_text(&lf.text),
                redact_sensitive_text(&cf.text),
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
        assert!(forbidden.iter().any(|m| m.kind == "forbidden_volatile_rule"));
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
        candidate_headers.insert("sec-websocket-protocol".to_string(), "superchat".to_string());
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
        let mismatches = compare_ws_transcripts("ws-bin-diff", &legacy, &different, &BTreeMap::new());
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].kind, "ws_frame_text");

        assert!(compare_ws_transcripts("ws-bin-same", &legacy, &legacy, &BTreeMap::new()).is_empty());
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
        assert!(compare_ws_transcripts("ws-num-eq", &equiv_a, &equiv_b, &BTreeMap::new()).is_empty());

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
        assert!(
            compare_ws_transcripts("ws-neg-zero", &ok_zero, &ok_zero, &volatile).is_empty()
        );
        let vol_mismatches =
            compare_ws_transcripts("ws-neg-tiny", &neg_tiny, &ok_zero, &volatile);
        assert_eq!(vol_mismatches.len(), 1);
        assert_eq!(vol_mismatches[0].kind, "volatile_rule");
        assert_eq!(vol_mismatches[0].legacy, "-1e-400");
    }
}
