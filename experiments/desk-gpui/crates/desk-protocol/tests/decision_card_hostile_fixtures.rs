use std::fs;
use std::path::PathBuf;

use desk_protocol::decision_evidence::{
    CardTriangulation, EvidenceItem, is_valid_stored_evidence_item,
    normalize_genui_block_agent_input, normalize_room_evidence_agent_input,
    validate_file_line_path, validate_readonly_web_url,
};
use desk_protocol::{GenUiBlock, RoomCardEvidenceState, RoomOwnerCard};
use serde_json::{Map, Value, json};

fn hostile_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../design/fixtures/decision-cards/hostile")
}

fn load_fixture(name: &str) -> Value {
    let path = hostile_dir().join(name);
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn build_room_card(options: &Value, evidence_json: Value) -> RoomOwnerCard {
    serde_json::from_value(json!({
        "cardId": "card-hostile",
        "kind": "action_proposal",
        "roomId": "room-hostile",
        "reason": "hostile",
        "status": "pending",
        "optionsJson": serde_json::to_string(options).unwrap(),
        "evidenceJson": evidence_json
    }))
    .unwrap()
}

#[test]
fn hostile_01_url_ssrf() {
    let fx = load_fixture("01-url-ssrf.json");
    let mut failures = Vec::new();
    for case in fx["urlCases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let url = case["url"].as_str().unwrap();
        let expected = case["clickable"].as_bool().unwrap();
        let actual = validate_readonly_web_url(url).is_ok();
        let stored_actual = is_valid_stored_evidence_item(&EvidenceItem {
            kind: "link".to_string(),
            url: Some(url.to_string()),
            ..Default::default()
        });
        if actual != expected || stored_actual != expected {
            failures.push(format!(
                "{id}: url={url:?} expected={expected} validate={actual} stored={stored_actual}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "desk-protocol 01-url-ssrf failures:\n{}",
        failures.join("\n")
    );

    let card_fx = &fx["cardCase"];
    let card = build_room_card(
        &card_fx["input"]["options"],
        Value::String(serde_json::to_string(&card_fx["input"]["evidence"]).unwrap()),
    );
    assert_eq!(card.evidence_state(), RoomCardEvidenceState::Present);
    let opts = card.parsed_action_options_with_claims();
    let kept_texts: Vec<&str> = opts[0].pros.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(kept_texts, vec!["공개 문서 링크"]);
    let ev = card.parsed_evidence();
    assert_eq!(ev.unverified.len(), 1);
    assert_eq!(ev.unverified[0].text, "위험 링크만 있는 주장");
    assert_eq!(ev.unverified[0].code.as_deref(), Some("invalid_evidence"));
}

#[test]
fn hostile_02_bidi_control_tag() {
    let fx = load_fixture("02-bidi-control-tag.json");
    let card_fx = &fx["cardCase"];
    let card = build_room_card(
        &card_fx["input"]["options"],
        Value::String(serde_json::to_string(&card_fx["input"]["evidence"]).unwrap()),
    );
    assert_eq!(card.evidence_state(), RoomCardEvidenceState::Present);
    let opts = card.parsed_action_options_with_claims();
    let impact_texts: Vec<&str> = opts[0].impact.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(impact_texts, vec!["안전한 영향 설명"]);
    assert!(opts[0].pros.is_empty());
    let ev = card.parsed_evidence();
    assert_eq!(
        ev.recommendation.as_ref().map(|r| r.reason.as_str()),
        Some("추천 사유 확인")
    );
    let exp_unv = card_fx["expected"]["unverified"].as_array().unwrap();
    assert_eq!(ev.unverified.len(), exp_unv.len());
    for (act, exp) in ev.unverified.iter().zip(exp_unv.iter()) {
        assert_eq!(act.text, exp["text"].as_str().unwrap());
        assert_eq!(act.code.as_deref(), exp["code"].as_str());
    }
}

#[test]
fn hostile_03_triangulation_canonical() {
    let fx = load_fixture("03-triangulation-canonical.json");
    let mut failures = Vec::new();
    let base_opts = json!([{
        "optionId": "opt-1",
        "actionKind": "save_research_artifact",
        "label": "저장"
    }]);
    for case in fx["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let tri_val = &case["triangulation"];
        let exp = &case["expected"];
        let exp_visible = exp["visible"].as_bool().unwrap();
        let exp_outcome = exp["outcomeLabel"].as_str();
        let exp_state = exp["roomEvidenceStateWhenOnlyTriangulation"]
            .as_str()
            .unwrap();

        let tri: CardTriangulation = serde_json::from_value(tri_val.clone()).unwrap();
        let parsed_mode = tri.parsed_mode();
        let parsed_outcome = tri.outcome_label();
        let parsed_ind = tri.independence_label();
        let visible = parsed_outcome.is_some()
            && !matches!(
                parsed_mode,
                Some(desk_protocol::decision_evidence::TriangulationMode::Off) | None
            );

        if visible != exp_visible {
            failures.push(format!(
                "{id}: visible expected={exp_visible} actual={visible} mode={parsed_mode:?} outcome={parsed_outcome:?}"
            ));
        }
        if exp_visible && parsed_outcome != exp_outcome {
            failures.push(format!(
                "{id}: outcomeLabel expected={exp_outcome:?} actual={parsed_outcome:?}"
            ));
        }
        if exp["independenceLabel"].is_null() && visible && parsed_ind.is_some() {
            failures.push(format!(
                "{id}: independenceLabel expected=None actual={parsed_ind:?}"
            ));
        }

        let card = build_room_card(
            &base_opts,
            Value::String(serde_json::to_string(&json!({ "triangulation": tri_val })).unwrap()),
        );
        let actual_state = match card.evidence_state() {
            RoomCardEvidenceState::Legacy => "legacy",
            RoomCardEvidenceState::MissingEvidence => "missing_evidence",
            RoomCardEvidenceState::Present => "present",
        };
        if actual_state != exp_state {
            failures.push(format!(
                "{id}: room evidence_state expected={exp_state} actual={actual_state}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "desk-protocol 03-triangulation-canonical failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn hostile_04_duplicate_option_ids() {
    let fx = load_fixture("04-duplicate-option-ids.json");
    let room = &fx["roomCardCase"];
    let card = build_room_card(
        &room["input"]["options"],
        Value::String(serde_json::to_string(&room["input"]["evidence"]).unwrap()),
    );
    let opts = card.parsed_action_options_with_claims();
    assert_eq!(opts.len(), 2);
    assert_eq!(opts[0].pros[0].text, "첫째 장점");
    assert_eq!(opts[1].cons[0].text, "둘째 단점");
    let map = card.parsed_option_claims();
    let first_pros: Vec<&str> = map["dup"].pros.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(
        first_pros,
        vec!["첫째 장점"],
        "parsed_option_claims must preserve first-wins on duplicate optionId"
    );
}

#[test]
fn hostile_05_container_precedence() {
    let fx = load_fixture("05-container-precedence.json");
    let mut failures = Vec::new();
    for case in fx["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let exp = &case["expected"];
        let block: GenUiBlock = serde_json::from_value(case["input"].clone()).unwrap();
        let opts = block.options();
        let ev = block.decision_evidence();
        let opt_ids: Vec<&str> = opts.iter().map(|o| o.id.as_str()).collect();
        let exp_ids: Vec<&str> = exp["optionIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if opt_ids != exp_ids {
            failures.push(format!(
                "{id}: optionIds expected={exp_ids:?} actual={opt_ids:?}"
            ));
        }
        let opt_titles: Vec<&str> = opts.iter().map(|o| o.title.as_str()).collect();
        let exp_titles: Vec<&str> = exp["optionTitles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if opt_titles != exp_titles {
            failures.push(format!(
                "{id}: optionTitles expected={exp_titles:?} actual={opt_titles:?}"
            ));
        }
        if ev.triangulation.is_some() != exp["hasTriangulation"].as_bool().unwrap() {
            failures.push(format!(
                "{id}: hasTriangulation expected={} actual={}",
                exp["hasTriangulation"],
                ev.triangulation.is_some()
            ));
        }
        if ev.recommendation.is_some() != exp["hasRecommendation"].as_bool().unwrap() {
            failures.push(format!(
                "{id}: hasRecommendation expected={} actual={}",
                exp["hasRecommendation"],
                ev.recommendation.is_some()
            ));
        }
        let exp_unv = exp["unverified"].as_array().unwrap();
        if ev.unverified.len() != exp_unv.len() {
            failures.push(format!(
                "{id}: unverified len expected={} actual={} ({:?})",
                exp_unv.len(),
                ev.unverified.len(),
                ev.unverified
            ));
        }

        let mut agent_val = case["input"].clone();
        normalize_genui_block_agent_input(&mut agent_val);
        if !exp["hasTriangulation"].as_bool().unwrap() && agent_val.get("triangulation").is_some() {
            failures.push(format!("{id}: agent input left outer triangulation"));
        }
    }
    assert!(
        failures.is_empty(),
        "desk-protocol 05-container-precedence failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn hostile_06_optionless_form() {
    let fx = load_fixture("06-optionless-form.json");
    let mut failures = Vec::new();
    for case in fx["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let exp = &case["expected"];
        let block: GenUiBlock = serde_json::from_value(case["input"].clone()).unwrap();
        let ev = block.decision_evidence();
        let bc = block.block_claims();
        if ev.recommendation.is_some() != exp["hasRecommendation"].as_bool().unwrap() {
            failures.push(format!(
                "{id}: hasRecommendation expected={} actual={:?}",
                exp["hasRecommendation"], ev.recommendation
            ));
        }
        let exp_unv = exp["unverified"].as_array().unwrap();
        if ev.unverified.len() != exp_unv.len() {
            failures.push(format!(
                "{id}: unverified len expected={} actual={} ({:?})",
                exp_unv.len(),
                ev.unverified.len(),
                ev.unverified
            ));
        } else {
            for (a, e) in ev.unverified.iter().zip(exp_unv.iter()) {
                if a.code.as_deref() != e["code"].as_str() {
                    failures.push(format!(
                        "{id}: unverified code expected={:?} actual={:?}",
                        e["code"], a.code
                    ));
                }
            }
        }
        let impact_texts: Vec<&str> = bc.impact.iter().map(|c| c.text.as_str()).collect();
        let exp_impact: Vec<&str> = exp["blockImpactTexts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if impact_texts != exp_impact {
            failures.push(format!(
                "{id}: blockImpactTexts expected={exp_impact:?} actual={impact_texts:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "desk-protocol 06-optionless-form failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn hostile_07_malformed_line_end_and_envelope() {
    let fx = load_fixture("07-malformed-line-end-and-envelope.json");
    for case in fx["pathCases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let path = case["path"].as_str().unwrap();
        let expected = case["valid"].as_bool().unwrap();
        assert_eq!(
            validate_file_line_path(path).is_some(),
            expected,
            "pathCase {id}"
        );
    }

    let mut failures = Vec::new();
    for case in fx["lineEndCases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let claim = &case["claim"];
        let exp_kept = case["expectedKept"].as_bool().unwrap();
        let exp_code = case["expectedUnverifiedCode"].as_str();

        let opt_val = json!({ "optionId": "opt-1", "impact": [claim] });
        let norm = normalize_room_evidence_agent_input(
            &Map::new(),
            &[("opt-1", opt_val.as_object().unwrap())],
        )
        .unwrap();
        let kept_agent = !norm.option_claims[0].impact.is_empty();
        let code_agent = norm
            .evidence
            .as_ref()
            .and_then(|e| e.unverified.first())
            .and_then(|u| u.code.as_deref());
        if kept_agent != exp_kept || code_agent != exp_code {
            failures.push(format!(
                "lineEnd agent {id}: kept expected={exp_kept} actual={kept_agent}, code expected={exp_code:?} actual={code_agent:?}"
            ));
        }

        let card = build_room_card(
            &json!([{
                "optionId": "opt-1",
                "actionKind": "save_research_artifact",
                "label": "저장",
                "impact": [claim]
            }]),
            Value::String("{}".to_string()),
        );
        let opts = card.parsed_action_options_with_claims();
        let ev = card.parsed_evidence();
        let kept_stored = !opts[0].impact.is_empty();
        let code_stored = ev.unverified.first().and_then(|u| u.code.as_deref());
        if kept_stored != exp_kept || code_stored != exp_code {
            failures.push(format!(
                "lineEnd stored {id}: kept expected={exp_kept} actual={kept_stored}, code expected={exp_code:?} actual={code_stored:?}"
            ));
        }
    }

    let plain_opts = json!([{
        "optionId": "opt-1",
        "actionKind": "save_research_artifact",
        "label": "저장"
    }]);
    for case in fx["evidenceEnvelopeCases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let exp_state = case["expectedState"].as_str().unwrap();
        let card = build_room_card(&plain_opts, case["evidenceJson"].clone());
        let actual = match card.evidence_state() {
            RoomCardEvidenceState::Legacy => "legacy",
            RoomCardEvidenceState::MissingEvidence => "missing_evidence",
            RoomCardEvidenceState::Present => "present",
        };
        if actual != exp_state {
            failures.push(format!(
                "envelope {id}: expected={exp_state} actual={actual} (raw={:?})",
                case["evidenceJson"]
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "desk-protocol 07-malformed-line-end-and-envelope failures:\n{}",
        failures.join("\n")
    );
}
