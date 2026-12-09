use std::fs;
use std::path::PathBuf;

use desk_protocol::decision_evidence::{
    EvidenceItem, UnverifiedItem, contains_forbidden_triangulation_wording,
    is_valid_stored_evidence_item, normalize_genui_block_agent_input,
    normalize_room_evidence_agent_input, validate_file_line_path, validate_readonly_web_url,
};
use desk_protocol::{
    CHOICE_SELECTED_POINTER, CHOICE_SUBMIT_ACTION, GenUiBlock, InlineGenUiBlock, Item,
    RoomCardEvidenceState, RoomOwnerCard, set_json_pointer,
};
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

fn assert_unverified_matches(actual: &[UnverifiedItem], expected: &[Value], ctx: &str) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{ctx}: len mismatch {actual:?}"
    );
    for (idx, (a, e)) in actual.iter().zip(expected.iter()).enumerate() {
        assert_eq!(a.text, e["text"].as_str().unwrap(), "{ctx}[{idx}].text");
        assert_eq!(
            a.option_id.as_deref(),
            e["optionId"].as_str(),
            "{ctx}[{idx}].optionId"
        );
        assert_eq!(
            a.field.as_deref(),
            e["field"].as_str(),
            "{ctx}[{idx}].field"
        );
        assert_eq!(
            a.origin,
            e["origin"].as_str().unwrap(),
            "{ctx}[{idx}].origin"
        );
        assert_eq!(a.code.as_deref(), e["code"].as_str(), "{ctx}[{idx}].code");
    }
}

fn str_vec(val: &Value) -> Vec<&str> {
    val.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

fn str_matrix(val: &Value) -> Vec<Vec<&str>> {
    val.as_array().unwrap().iter().map(str_vec).collect()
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
    let card_exp = &card_fx["expected"];
    let card = build_room_card(
        &card_fx["input"]["options"],
        Value::String(serde_json::to_string(&card_fx["input"]["evidence"]).unwrap()),
    );
    assert_eq!(card.evidence_state(), RoomCardEvidenceState::Present);
    let opts = card.parsed_action_options_with_claims();
    let kept_texts: Vec<&str> = opts[0].pros.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(kept_texts, str_vec(&card_exp["keptProsTexts"]));
    let kept_urls: Vec<&str> = opts[0]
        .pros
        .iter()
        .flat_map(|c| c.evidence.iter())
        .filter_map(|e| e.url.as_deref())
        .collect();
    assert_eq!(kept_urls, str_vec(&card_exp["keptLinkUrls"]));
    let ev = card.parsed_evidence();
    assert_unverified_matches(
        &ev.unverified,
        card_exp["unverified"].as_array().unwrap(),
        "desk-protocol 01 cardCase",
    );
}

#[test]
fn hostile_02_bidi_control_tag() {
    let fx = load_fixture("02-bidi-control-tag.json");
    for case in fx["textCases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let input = case["input"].as_str().unwrap();
        let keep_nl = case["preserveNewlines"].as_bool().unwrap();
        let expected = case["expected"].as_str().unwrap();
        let opt_val = if keep_nl {
            json!({
                "optionId": "opt-1",
                "impact": [{
                    "text": "명령 출력",
                    "evidence": [{ "kind": "command_output", "command": "cmd", "output": input }]
                }]
            })
        } else {
            json!({
                "optionId": "opt-1",
                "impact": [{
                    "text": input,
                    "evidence": [{ "kind": "file_line", "path": "src/a.rs", "line": 1 }]
                }]
            })
        };
        let norm = normalize_room_evidence_agent_input(
            &Map::new(),
            &[("opt-1", opt_val.as_object().unwrap())],
        )
        .unwrap();
        if keep_nl {
            let actual = norm.option_claims[0].impact[0].evidence[0]
                .output
                .as_deref()
                .unwrap_or_default();
            assert_eq!(actual, expected, "textCase {id}");
        } else if expected.is_empty() {
            assert!(
                norm.option_claims[0].impact.is_empty(),
                "textCase {id}: hidden-only claim must drop"
            );
        } else {
            assert_eq!(
                norm.option_claims[0].impact[0].text, expected,
                "textCase {id}"
            );
        }
    }

    let card_fx = &fx["cardCase"];
    let card_exp = &card_fx["expected"];
    let card = build_room_card(
        &card_fx["input"]["options"],
        Value::String(serde_json::to_string(&card_fx["input"]["evidence"]).unwrap()),
    );
    assert_eq!(card.evidence_state(), RoomCardEvidenceState::Present);
    let opts = card.parsed_action_options_with_claims();
    let impact_texts: Vec<&str> = opts[0].impact.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(impact_texts, str_vec(&card_exp["keptImpactTexts"]));
    let pros_texts: Vec<&str> = opts[0].pros.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(pros_texts, str_vec(&card_exp["keptProsTexts"]));
    let ev = card.parsed_evidence();
    assert_eq!(
        ev.recommendation.as_ref().map(|r| r.reason.as_str()),
        card_exp["recommendationReason"].as_str()
    );
    assert_unverified_matches(
        &ev.unverified,
        card_exp["unverified"].as_array().unwrap(),
        "desk-protocol 02 cardCase",
    );
}

#[test]
fn hostile_03_triangulation_canonical() {
    let fx = load_fixture("03-triangulation-canonical.json");
    for word in fx["forbiddenWords"].as_array().unwrap() {
        let w = word.as_str().unwrap();
        assert!(
            contains_forbidden_triangulation_wording(w),
            "forbiddenWord {w} must match"
        );
    }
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
        let exp_ind = exp["independenceLabel"].as_str();
        let exp_state = exp["roomEvidenceStateWhenOnlyTriangulation"]
            .as_str()
            .unwrap();

        let card = build_room_card(
            &base_opts,
            Value::String(serde_json::to_string(&json!({ "triangulation": tri_val })).unwrap()),
        );
        let ev = card.parsed_evidence();
        let parsed_tri = ev.triangulation.as_ref();
        let parsed_outcome = parsed_tri.and_then(|t| t.outcome_label());
        let parsed_ind = parsed_tri.and_then(|t| t.independence_label());
        let visible = parsed_tri.is_some_and(|t| t.is_renderable());

        if visible != exp_visible {
            failures.push(format!(
                "{id}: visible expected={exp_visible} actual={visible} tri={parsed_tri:?}"
            ));
        }
        if parsed_outcome != exp_outcome {
            failures.push(format!(
                "{id}: outcomeLabel expected={exp_outcome:?} actual={parsed_outcome:?}"
            ));
        }
        if let Some(lbl) = parsed_outcome
            && contains_forbidden_triangulation_wording(lbl)
        {
            failures.push(format!("{id}: forbidden wording in outcomeLabel={lbl}"));
        }
        if parsed_ind != exp_ind {
            failures.push(format!(
                "{id}: independenceLabel expected={exp_ind:?} actual={parsed_ind:?}"
            ));
        }
        if let Some(lbl) = parsed_ind
            && contains_forbidden_triangulation_wording(lbl)
        {
            failures.push(format!(
                "{id}: forbidden wording in independenceLabel={lbl}"
            ));
        }
        if exp["forbidCanonicalProposerMatch"].as_bool() == Some(true)
            && parsed_tri.is_some_and(|t| t.votes.iter().any(|v| v.source == "proposer"))
        {
            failures.push(format!(
                "{id}: spoofed proposer matched canonical \"proposer\""
            ));
        }
        if exp["forbidCanonicalProviderPrefixMatch"].as_bool() == Some(true)
            && parsed_tri.is_some_and(|t| t.votes.iter().any(|v| v.source.starts_with("provider:")))
        {
            failures.push(format!(
                "{id}: spoofed provider matched canonical \"provider:\""
            ));
        }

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
    let room_exp = &room["expected"];
    let card = build_room_card(
        &room["input"]["options"],
        Value::String(serde_json::to_string(&room["input"]["evidence"]).unwrap()),
    );
    let opts = card.parsed_action_options_with_claims();
    assert_eq!(
        opts.len(),
        room_exp["optionsCount"].as_u64().unwrap() as usize
    );
    let pros_by_idx: Vec<Vec<&str>> = opts
        .iter()
        .map(|o| o.pros.iter().map(|c| c.text.as_str()).collect())
        .collect();
    let cons_by_idx: Vec<Vec<&str>> = opts
        .iter()
        .map(|o| o.cons.iter().map(|c| c.text.as_str()).collect())
        .collect();
    assert_eq!(pros_by_idx, str_matrix(&room_exp["perIndexProsTexts"]));
    assert_eq!(cons_by_idx, str_matrix(&room_exp["perIndexConsTexts"]));
    let first_id = room_exp["firstWinsOptionId"].as_str().unwrap();
    let first_opt = opts
        .iter()
        .find(|o| o.option.option_id == first_id)
        .unwrap();
    assert_eq!(
        first_opt.option.label,
        room_exp["firstWinsLabel"].as_str().unwrap()
    );
    let map = card.parsed_option_claims();
    let first_pros: Vec<&str> = map[first_id].pros.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(
        first_pros,
        str_vec(&room_exp["firstWinsProsTexts"]),
        "parsed_option_claims must preserve first-wins on duplicate optionId"
    );
    assert_eq!(
        card.parsed_evidence()
            .recommendation
            .as_ref()
            .map(|r| r.option_id.as_str()),
        room_exp["recommendationOptionId"].as_str()
    );

    let genui = &fx["genuiChoiceCase"];
    let genui_exp = &genui["expected"];
    let genui_block: GenUiBlock = serde_json::from_value(genui["input"].clone()).unwrap();
    let g_opts = genui_block.options();
    assert_eq!(
        g_opts.len(),
        genui_exp["optionsCount"].as_u64().unwrap() as usize
    );
    let g_pros_by_idx: Vec<Vec<&str>> = g_opts
        .iter()
        .map(|o| o.pros.iter().map(|c| c.text.as_str()).collect())
        .collect();
    assert_eq!(g_pros_by_idx, str_matrix(&genui_exp["perIndexProsTexts"]));
    let g_first_id = genui_exp["firstWinsOptionId"].as_str().unwrap();
    let g_first_opt = g_opts.iter().find(|o| o.id == g_first_id).unwrap();
    assert_eq!(
        g_first_opt.title,
        genui_exp["firstWinsLabel"].as_str().unwrap()
    );
    let g_first_pros: Vec<&str> = g_first_opt.pros.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(g_first_pros, str_vec(&genui_exp["firstWinsProsTexts"]));

    let mut g_agent = genui["input"].clone();
    normalize_genui_block_agent_input(&mut g_agent);
    assert_eq!(
        g_agent["options"].as_array().unwrap().len(),
        genui_exp["optionsCount"].as_u64().unwrap() as usize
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
        let exp_ids = str_vec(&exp["optionIds"]);
        if opt_ids != exp_ids {
            failures.push(format!(
                "{id}: optionIds expected={exp_ids:?} actual={opt_ids:?}"
            ));
        }
        let opt_titles: Vec<&str> = opts.iter().map(|o| o.title.as_str()).collect();
        let exp_titles = str_vec(&exp["optionTitles"]);
        if opt_titles != exp_titles {
            failures.push(format!(
                "{id}: optionTitles expected={exp_titles:?} actual={opt_titles:?}"
            ));
        }
        let first_pros: Vec<&str> = opts
            .first()
            .map(|o| o.pros.iter().map(|c| c.text.as_str()).collect())
            .unwrap_or_default();
        let exp_first_pros = str_vec(&exp["firstOptionProsTexts"]);
        if first_pros != exp_first_pros {
            failures.push(format!(
                "{id}: firstOptionProsTexts expected={exp_first_pros:?} actual={first_pros:?}"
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
        if let Some(exp_rec_id) = exp["recommendationOptionId"].as_str()
            && ev.recommendation.as_ref().map(|r| r.option_id.as_str()) != Some(exp_rec_id)
        {
            failures.push(format!(
                "{id}: recommendationOptionId expected={exp_rec_id} actual={:?}",
                ev.recommendation.as_ref().map(|r| r.option_id.as_str())
            ));
        }
        let exp_unv = exp["unverified"].as_array().unwrap();
        assert_unverified_matches(&ev.unverified, exp_unv, &format!("desk-protocol 05 {id}"));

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
        let exp_opts_count = exp["optionsCount"].as_u64().unwrap() as usize;
        if block.options().len() != exp_opts_count {
            failures.push(format!(
                "{id}: optionsCount expected={exp_opts_count} actual={}",
                block.options().len()
            ));
        }
        let ev = block.decision_evidence();
        let bc = block.block_claims();
        if ev.recommendation.is_some() != exp["hasRecommendation"].as_bool().unwrap() {
            failures.push(format!(
                "{id}: hasRecommendation expected={} actual={:?}",
                exp["hasRecommendation"], ev.recommendation
            ));
        }
        let exp_unv = exp["unverified"].as_array().unwrap();
        assert_unverified_matches(&ev.unverified, exp_unv, &format!("desk-protocol 06 {id}"));
        let impact_texts: Vec<&str> = bc.impact.iter().map(|c| c.text.as_str()).collect();
        let exp_impact = str_vec(&exp["blockImpactTexts"]);
        if impact_texts != exp_impact {
            failures.push(format!(
                "{id}: blockImpactTexts expected={exp_impact:?} actual={impact_texts:?}"
            ));
        }

        let mut agent_val = case["input"].clone();
        normalize_genui_block_agent_input(&mut agent_val);
        let target = agent_val
            .get("payload")
            .filter(|v| v.is_object())
            .unwrap_or(&agent_val);
        let agent_opts = target
            .get("options")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if agent_opts != exp_opts_count || agent_val.get("options").is_some() {
            failures.push(format!(
                "{id}: normalize_genui_block_agent_input leaked options in {agent_val}"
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

fn load_core_a2ui_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json");
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn fixture_entry() -> InlineGenUiBlock {
    let fixture = load_core_a2ui_fixture();
    let item = json!({ "genuiBlocks": fixture["expected"]["genuiBlocks"] });
    InlineGenUiBlock::list_from_item(&item)
        .into_iter()
        .next()
        .expect("fixture genuiBlocks[0]")
}

#[test]
fn fixture_surface_gates_confirm_on_selection_and_heading_on_unverified() {
    let entry = fixture_entry();
    let surface = entry
        .choice_surface("item-1:0")
        .expect("fixture surface validates");
    let confirm = surface.node("confirm").expect("confirm");
    let heading = surface.node("unv_head").expect("unv_head");

    let before = surface.data_model(None);
    assert!(!surface.button_enabled(confirm, &before));
    assert_eq!(surface.text(heading, &before), "[미확인]");
    assert_eq!(surface.button_action(confirm), Some(CHOICE_SUBMIT_ACTION));

    let after = surface.data_model(Some("a"));
    assert_eq!(after.pointer(CHOICE_SELECTED_POINTER), Some(&json!("a")));
    assert!(surface.button_enabled(confirm, &after));

    let cleared = set_json_pointer(&before, "/unverified", json!([]));
    assert_eq!(surface.text(heading, &cleared), "");
}

#[test]
fn fixture_surface_text_expressions_resolve_against_data_model() {
    let entry = fixture_entry();
    let surface = entry.choice_surface("item-1:0").expect("surface");
    let model = surface.data_model(None);
    let text = |id: &str| surface.text(surface.node(id).expect(id), &model);
    assert_eq!(text("title"), "적용 방식");
    assert_eq!(text("unv_list"), "없는 파일 근거\n줄 초과 근거");
    assert_eq!(text("rec"), "추천: 안 A — 범위가 작다");
    assert_eq!(text("cl_a_impact_0"), "영향 범위: lib.rs 한 곳");
}

#[test]
fn fixture_block_renders_core_unverified_codes() {
    let entry = fixture_entry();
    let block = entry.to_genui_block("item-1:0").expect("block");
    assert_eq!(block.options().len(), 2);
    let codes: Vec<_> = block
        .decision_evidence()
        .unverified
        .iter()
        .map(|u| u.code.clone().unwrap_or_default())
        .collect();
    assert_eq!(codes, ["file_not_found", "line_out_of_range"]);
}

#[test]
fn assistant_item_carries_genui_blocks_and_drops_malformed_entries() {
    let fixture = load_core_a2ui_fixture();
    let mut blocks = fixture["expected"]["genuiBlocks"].clone();
    blocks
        .as_array_mut()
        .unwrap()
        .push(json!({ "fenceIndex": "x" }));
    let item: Item = serde_json::from_value(json!({
        "kind": "assistant_message",
        "id": "a-1",
        "status": "completed",
        "text": "본문",
        "genuiBlocks": blocks,
    }))
    .unwrap();
    let Item::AssistantMessage(fields) = item else {
        panic!("assistant item");
    };
    assert_eq!(fields.genui_blocks.len(), 1);
    assert_eq!(fields.genui_blocks[0].fence_index, 0);

    let legacy: Item = serde_json::from_value(json!({
        "kind": "assistant_message", "id": "a-2", "status": "completed", "text": "본문"
    }))
    .unwrap();
    let Item::AssistantMessage(legacy_fields) = legacy else {
        panic!("assistant item");
    };
    assert!(legacy_fields.genui_blocks.is_empty());
}
