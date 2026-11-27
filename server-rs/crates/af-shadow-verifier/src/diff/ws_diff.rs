use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::cassette::VolatileFieldRule;
use crate::diff::redact::{format_json_preview, redact_sensitive_text};
use crate::diff::{
    Mismatch, WsFrameSnapshot, check_volatile_invariants, diff_json_recursive, make_mismatch,
};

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
}
