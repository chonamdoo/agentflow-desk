use std::fs;
use std::path::PathBuf;

use af_desk_server::decision_evidence::{
    CardEvidence, EvidenceClaim, EvidenceItem, OptionClaims, is_valid_stored_evidence_item,
    normalize_genui_block_agent_input, normalize_room_evidence_agent_input,
    normalize_stored_decision, validate_file_line_path,
};
use af_desk_server::triangulation::{
    contains_forbidden_wording, independence_display_label, outcome_display_label,
};
use af_redact::strip_untrusted_control_and_bidi_chars;
use serde_json::{Map, Value, json};

fn hostile_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../design/fixtures/decision-cards/hostile")
}

fn load_fixture(name: &str) -> Value {
    let path = hostile_dir().join(name);
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn parse_stored_option_entries(options: &[Value]) -> Vec<(String, OptionClaims)> {
    options
        .iter()
        .map(|opt| {
            let id = opt["optionId"].as_str().unwrap_or_default().to_string();
            let impact: Vec<EvidenceClaim> = opt
                .get("impact")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let pros: Vec<EvidenceClaim> = opt
                .get("pros")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let cons: Vec<EvidenceClaim> = opt
                .get("cons")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            (id, OptionClaims { impact, pros, cons })
        })
        .collect()
}

fn assert_unverified_matches(
    actual: &[af_desk_server::decision_evidence::UnverifiedItem],
    expected: &[Value],
    ctx: &str,
) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{ctx}: unverified length mismatch: actual={actual:?}"
    );
    for (idx, (act, exp)) in actual.iter().zip(expected.iter()).enumerate() {
        assert_eq!(act.text, exp["text"].as_str().unwrap(), "{ctx}[{idx}].text");
        assert_eq!(
            act.option_id.as_deref(),
            exp["optionId"].as_str(),
            "{ctx}[{idx}].optionId"
        );
        assert_eq!(
            act.field.as_deref(),
            exp["field"].as_str(),
            "{ctx}[{idx}].field"
        );
        assert_eq!(
            act.origin,
            exp["origin"].as_str().unwrap(),
            "{ctx}[{idx}].origin"
        );
        assert_eq!(
            act.code.as_deref(),
            exp["code"].as_str(),
            "{ctx}[{idx}].code"
        );
    }
}

#[test]
fn hostile_01_url_ssrf() {
    let fx = load_fixture("01-url-ssrf.json");
    let mut failures = Vec::new();
    for case in fx["urlCases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let url = case["url"].as_str().unwrap();
        let expected = case["clickable"].as_bool().unwrap();
        let item = EvidenceItem {
            kind: "link".to_string(),
            url: Some(url.to_string()),
            ..Default::default()
        };
        let actual = is_valid_stored_evidence_item(&item);
        if actual != expected {
            failures.push(format!(
                "{id}: url={url:?} expected={expected} actual={actual}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "01-url-ssrf failures:\n{}",
        failures.join("\n")
    );

    let card = &fx["cardCase"];
    let entries = parse_stored_option_entries(card["input"]["options"].as_array().unwrap());
    let raw_ev: CardEvidence = serde_json::from_value(card["input"]["evidence"].clone()).unwrap();
    let (out_opts, _, out_ev) =
        normalize_stored_decision(&entries, &OptionClaims::default(), raw_ev);
    let kept_texts: Vec<&str> = out_opts[0].1.pros.iter().map(|c| c.text.as_str()).collect();
    let exp_texts: Vec<&str> = card["expected"]["keptProsTexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(kept_texts, exp_texts);
    let kept_urls: Vec<&str> = out_opts[0]
        .1
        .pros
        .iter()
        .flat_map(|c| c.evidence.iter())
        .filter_map(|e| e.url.as_deref())
        .collect();
    let exp_urls: Vec<&str> = card["expected"]["keptLinkUrls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(kept_urls, exp_urls);
    assert_unverified_matches(
        &out_ev.unverified,
        card["expected"]["unverified"].as_array().unwrap(),
        "01 cardCase",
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
        let actual = strip_untrusted_control_and_bidi_chars(input, keep_nl)
            .trim()
            .to_string();
        assert_eq!(actual, expected, "textCase {id}");
    }

    let card = &fx["cardCase"];
    let entries = parse_stored_option_entries(card["input"]["options"].as_array().unwrap());
    let raw_ev: CardEvidence = serde_json::from_value(card["input"]["evidence"].clone()).unwrap();
    let (out_opts, _, out_ev) =
        normalize_stored_decision(&entries, &OptionClaims::default(), raw_ev);
    let impact_texts: Vec<&str> = out_opts[0]
        .1
        .impact
        .iter()
        .map(|c| c.text.as_str())
        .collect();
    let exp_impact: Vec<&str> = card["expected"]["keptImpactTexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(impact_texts, exp_impact);
    assert!(out_opts[0].1.pros.is_empty());
    assert_eq!(
        out_ev.recommendation.as_ref().map(|r| r.reason.as_str()),
        card["expected"]["recommendationReason"].as_str()
    );
    assert_unverified_matches(
        &out_ev.unverified,
        card["expected"]["unverified"].as_array().unwrap(),
        "02 cardCase",
    );
}

#[test]
fn hostile_03_triangulation_canonical() {
    let fx = load_fixture("03-triangulation-canonical.json");
    for word in fx["forbiddenWords"].as_array().unwrap() {
        let w = word.as_str().unwrap();
        assert!(
            contains_forbidden_wording(w),
            "forbiddenWord {w} must match"
        );
    }
    let mut failures = Vec::new();
    for case in fx["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let tri = &case["triangulation"];
        let mode = tri["mode"].as_str().unwrap_or_default();
        let outcome = tri["outcome"].as_str().unwrap_or_default();
        let independence = tri["independence"].as_str().unwrap_or_default();
        let exp = &case["expected"];
        let mode_allowed = exp["modeAllowed"].as_bool().unwrap();
        let exp_visible = exp["visible"].as_bool().unwrap();
        let exp_outcome = exp["outcomeLabel"].as_str();
        let exp_ind = exp["independenceLabel"].as_str();

        let actual_outcome = outcome_display_label(outcome);
        let actual_ind = independence_display_label(independence);
        let effective_outcome = if mode_allowed { actual_outcome } else { None };
        let effective_ind = if mode_allowed && actual_outcome.is_some() {
            actual_ind
        } else {
            None
        };

        if effective_outcome.is_some() != exp_visible {
            failures.push(format!("{id}: visible expected={exp_visible} actual_outcome={effective_outcome:?} (raw mode={mode:?} outcome={outcome:?})"));
        }
        if effective_outcome != exp_outcome {
            failures.push(format!(
                "{id}: outcomeLabel expected={exp_outcome:?} actual={effective_outcome:?}"
            ));
        }
        if let Some(label) = effective_outcome {
            assert!(
                !contains_forbidden_wording(label),
                "{id}: forbidden word in {label}"
            );
        }
        if effective_ind != exp_ind {
            failures.push(format!(
                "{id}: independenceLabel expected={exp_ind:?} actual={effective_ind:?}"
            ));
        }
        if let Some(label) = effective_ind {
            assert!(
                !contains_forbidden_wording(label),
                "{id}: forbidden word in {label}"
            );
        }
    }
    assert!(
        failures.is_empty(),
        "03-triangulation-canonical failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn hostile_04_duplicate_option_ids() {
    let fx = load_fixture("04-duplicate-option-ids.json");
    let room = &fx["roomCardCase"];
    let room_exp = &room["expected"];
    let raw_room_opts = room["input"]["options"].as_array().unwrap();
    let entries = parse_stored_option_entries(raw_room_opts);
    let raw_ev: CardEvidence = serde_json::from_value(room["input"]["evidence"].clone()).unwrap();
    let (out_opts, _, out_ev) =
        normalize_stored_decision(&entries, &OptionClaims::default(), raw_ev);
    assert_eq!(
        out_opts.len(),
        room_exp["optionsCount"].as_u64().unwrap() as usize
    );
    let pros_by_idx: Vec<Vec<&str>> = out_opts
        .iter()
        .map(|(_, c)| c.pros.iter().map(|p| p.text.as_str()).collect())
        .collect();
    let cons_by_idx: Vec<Vec<&str>> = out_opts
        .iter()
        .map(|(_, c)| c.cons.iter().map(|p| p.text.as_str()).collect())
        .collect();
    let exp_pros_by_idx: Vec<Vec<&str>> = room_exp["perIndexProsTexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arr| {
            arr.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect()
        })
        .collect();
    let exp_cons_by_idx: Vec<Vec<&str>> = room_exp["perIndexConsTexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arr| {
            arr.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(pros_by_idx, exp_pros_by_idx);
    assert_eq!(cons_by_idx, exp_cons_by_idx);
    let first_id = room_exp["firstWinsOptionId"].as_str().unwrap();
    let first_label = raw_room_opts
        .iter()
        .find(|o| o["optionId"].as_str() == Some(first_id))
        .and_then(|o| o["label"].as_str());
    assert_eq!(first_label, room_exp["firstWinsLabel"].as_str());
    let first_pros: Vec<&str> = out_opts
        .iter()
        .find(|(id, _)| id == first_id)
        .map(|(_, c)| c.pros.iter().map(|p| p.text.as_str()).collect())
        .unwrap_or_default();
    let exp_first_pros: Vec<&str> = room_exp["firstWinsProsTexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(first_pros, exp_first_pros);
    assert_eq!(
        out_ev.recommendation.as_ref().map(|r| r.option_id.as_str()),
        room_exp["recommendationOptionId"].as_str()
    );

    let genui_exp = &fx["genuiChoiceCase"]["expected"];
    let mut genui_block = fx["genuiChoiceCase"]["input"].clone();
    normalize_genui_block_agent_input(&mut genui_block, &|s| s.to_string());
    let opts = genui_block["options"].as_array().unwrap();
    assert_eq!(
        opts.len(),
        genui_exp["optionsCount"].as_u64().unwrap() as usize
    );
    let genui_pros_by_idx: Vec<Vec<&str>> = opts
        .iter()
        .map(|o| {
            o.get("pros")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(|p| p["text"].as_str()).collect())
                .unwrap_or_default()
        })
        .collect();
    let exp_genui_pros: Vec<Vec<&str>> = genui_exp["perIndexProsTexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arr| {
            arr.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(genui_pros_by_idx, exp_genui_pros);
    let g_first_id = genui_exp["firstWinsOptionId"].as_str().unwrap();
    let g_first_opt = opts
        .iter()
        .find(|o| o["id"].as_str() == Some(g_first_id))
        .unwrap();
    assert_eq!(
        g_first_opt["title"].as_str(),
        genui_exp["firstWinsLabel"].as_str()
    );
    let g_first_pros: Vec<&str> = g_first_opt
        .get("pros")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|p| p["text"].as_str()).collect())
        .unwrap_or_default();
    let exp_g_first_pros: Vec<&str> = genui_exp["firstWinsProsTexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(g_first_pros, exp_g_first_pros);
}

#[test]
fn hostile_05_container_precedence() {
    let fx = load_fixture("05-container-precedence.json");
    let mut failures = Vec::new();
    for case in fx["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let mut block = case["input"].clone();
        normalize_genui_block_agent_input(&mut block, &|s| s.to_string());
        let exp = &case["expected"];

        let target = block
            .get("content")
            .and_then(|c| c.get("payload"))
            .filter(|v| v.is_object())
            .or_else(|| block.get("content").filter(|v| v.is_object()))
            .or_else(|| block.get("payload").filter(|v| v.is_object()))
            .unwrap_or(&block);

        let opts = target
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let actual_ids: Vec<&str> = opts.iter().filter_map(|o| o["id"].as_str()).collect();
        let exp_ids: Vec<&str> = exp["optionIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if actual_ids != exp_ids {
            failures.push(format!(
                "{id}: optionIds expected={exp_ids:?} actual={actual_ids:?}"
            ));
        }
        let actual_titles: Vec<&str> = opts.iter().filter_map(|o| o["title"].as_str()).collect();
        let exp_titles: Vec<&str> = exp["optionTitles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if actual_titles != exp_titles {
            failures.push(format!(
                "{id}: optionTitles expected={exp_titles:?} actual={actual_titles:?}"
            ));
        }
        let first_pros: Vec<&str> = opts
            .first()
            .and_then(|o| o.get("pros"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|p| p["text"].as_str()).collect())
            .unwrap_or_default();
        let exp_first_pros: Vec<&str> = exp["firstOptionProsTexts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if first_pros != exp_first_pros {
            failures.push(format!(
                "{id}: firstOptionProsTexts expected={exp_first_pros:?} actual={first_pros:?}"
            ));
        }
        if !exp["hasTriangulation"].as_bool().unwrap()
            && (block.get("triangulation").is_some() || target.get("triangulation").is_some())
        {
            failures.push(format!(
                "{id}: triangulation leaked in normalized block={block}"
            ));
        }
        let rec = target
            .get("recommendation")
            .or_else(|| block.get("recommendation"));
        let has_rec = rec.is_some();
        if has_rec != exp["hasRecommendation"].as_bool().unwrap() {
            failures.push(format!(
                "{id}: hasRecommendation expected={} actual={has_rec}",
                exp["hasRecommendation"]
            ));
        }
        if let Some(exp_rec_id) = exp["recommendationOptionId"].as_str() {
            let actual_rec_id = rec.and_then(|r| r["optionId"].as_str());
            if actual_rec_id != Some(exp_rec_id) {
                failures.push(format!(
                    "{id}: recommendationOptionId expected={exp_rec_id} actual={actual_rec_id:?}"
                ));
            }
        }
        let actual_unv = target
            .get("unverified")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let exp_unv = exp["unverified"].as_array().unwrap();
        if actual_unv.len() != exp_unv.len() {
            failures.push(format!(
                "{id}: unverified len expected={} actual={} block={block}",
                exp_unv.len(),
                actual_unv.len()
            ));
        } else {
            for (a, e) in actual_unv.iter().zip(exp_unv.iter()) {
                if a["text"] != e["text"]
                    || a.get("optionId").unwrap_or(&Value::Null) != &e["optionId"]
                    || a.get("field").unwrap_or(&Value::Null) != &e["field"]
                    || a["origin"] != e["origin"]
                    || a.get("code").unwrap_or(&Value::Null) != &e["code"]
                {
                    failures.push(format!("{id}: unverified mismatch actual={a} expected={e}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "05-container-precedence failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn hostile_06_optionless_form() {
    let fx = load_fixture("06-optionless-form.json");
    let mut failures = Vec::new();
    for case in fx["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let mut block = case["input"].clone();
        normalize_genui_block_agent_input(&mut block, &|s| s.to_string());
        let exp = &case["expected"];
        let target = block
            .get("payload")
            .filter(|v| v.is_object())
            .unwrap_or(&block);

        let exp_opts_count = exp["optionsCount"].as_u64().unwrap() as usize;
        let block_opts_count = block
            .get("options")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let target_opts_count = target
            .get("options")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if block_opts_count != exp_opts_count || target_opts_count != exp_opts_count {
            failures.push(format!(
                "{id}: optionsCount expected={exp_opts_count} block={block_opts_count} target={target_opts_count}"
            ));
        }

        let has_rec =
            target.get("recommendation").is_some() || block.get("recommendation").is_some();
        if has_rec != exp["hasRecommendation"].as_bool().unwrap() {
            failures.push(format!(
                "{id}: hasRecommendation expected={} actual={has_rec} normalized={block}",
                exp["hasRecommendation"]
            ));
        }
        let actual_unv = target
            .get("unverified")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let exp_unv = exp["unverified"].as_array().unwrap();
        if actual_unv.len() != exp_unv.len() {
            failures.push(format!(
                "{id}: unverified len expected={} actual={} normalized={block}",
                exp_unv.len(),
                actual_unv.len()
            ));
        } else {
            for (a, e) in actual_unv.iter().zip(exp_unv.iter()) {
                if a["text"] != e["text"]
                    || a.get("optionId").unwrap_or(&Value::Null) != &e["optionId"]
                    || a.get("field").unwrap_or(&Value::Null) != &e["field"]
                    || a["origin"] != e["origin"]
                    || a.get("code").unwrap_or(&Value::Null) != &e["code"]
                {
                    failures.push(format!("{id}: unverified mismatch actual={a} expected={e}"));
                }
            }
        }
        let actual_impact: Vec<&str> = target
            .get("impact")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|c| c["text"].as_str()).collect())
            .unwrap_or_default();
        let exp_impact: Vec<&str> = exp["blockImpactTexts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        if actual_impact != exp_impact {
            failures.push(format!(
                "{id}: blockImpactTexts expected={exp_impact:?} actual={actual_impact:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "06-optionless-form failures:\n{}",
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
            "pathCase {id}: {path:?}"
        );
    }

    for case in fx["lineEndCases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let claim = &case["claim"];
        let exp_kept = case["expectedKept"].as_bool().unwrap();
        let exp_code = case["expectedUnverifiedCode"].as_str();
        let opt_val = json!({ "optionId": "opt-1", "impact": [claim] });
        let opt_map = opt_val.as_object().unwrap();
        let top = Map::new();
        let norm =
            normalize_room_evidence_agent_input(&top, &[("opt-1", opt_map)], &|s| s.to_string())
                .unwrap_or_else(|e| panic!("lineEndCase {id} unexpected err: {e}"));
        let kept = !norm.option_claims[0].impact.is_empty();
        assert_eq!(kept, exp_kept, "lineEndCase {id} kept mismatch");
        let actual_code = norm
            .evidence
            .as_ref()
            .and_then(|e| e.unverified.first())
            .and_then(|u| u.code.as_deref());
        assert_eq!(
            actual_code, exp_code,
            "lineEndCase {id} unverified code mismatch"
        );
    }
}
