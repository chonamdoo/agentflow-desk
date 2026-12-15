use std::fs;

use af_desk_tools::skill_eval::cli::run_cli;
use serde_json::{Value, json};

fn fixture() -> (Value, Value) {
    let mut cases = Vec::new();
    let mut observations = Vec::new();
    for kind in ["normal", "readonly", "revoked", "offline", "retry"] {
        let input = format!("private request {kind}");
        let baseline = "always preserve\noptional guidance\nmandatory ending";
        cases.push(json!({
            "id":kind, "input":input, "baseline":baseline, "remove":"optional guidance",
            "expected":"exact answer","kind":kind
        }));
        for repeat in 1..=2 {
            for arm in ["on", "off"] {
                let enabled = arm == "on";
                observations.push(json!({
                    "case":kind,"repeat":repeat,"arm":arm,"provider":"provider","model":"model",
                    "platform":"local","effort":"medium","input":input,
                    "prompt":if enabled { baseline } else { "always preserve\nmandatory ending" },
                    "output":"exact answer","status":"ok","sideEffects":0,"tokens":if enabled { 50 } else { 42 },
                    "elapsedMs":133,"triggered":enabled,"judge":null
                }));
            }
        }
    }
    (
        json!({"candidate":"optional","repeats":2,"cases":cases}),
        json!(observations),
    )
}

fn run(plan: &Value, observations: &Value, expected_code: i32) -> Value {
    let temp = tempfile::tempdir().unwrap();
    let plan_path = temp.path().join("plan.json");
    let data_path = temp.path().join("observations.json");
    fs::write(&plan_path, plan.to_string()).unwrap();
    fs::write(&data_path, observations.to_string()).unwrap();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let code = run_cli(
        &[
            "ablation".into(),
            plan_path.display().to_string(),
            data_path.display().to_string(),
        ],
        &mut stdout,
        &mut stderr,
    );
    assert_eq!(code, expected_code, "{stderr:?} {stdout:?}");
    for text in [
        "exact answer",
        "private request",
        "optional guidance",
        "always preserve",
    ] {
        assert!(!String::from_utf8_lossy(&stdout).contains(text));
        assert!(!String::from_utf8_lossy(&stderr).contains(text));
    }
    if code == 2 {
        assert!(stdout.is_empty());
        assert!(!stderr.is_empty());
        return Value::Null;
    }
    assert!(stderr.is_empty());
    let result: Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(result["exitCode"], code);
    result
}

#[test]
fn complete_pairs_only_recommend_review_and_do_not_depend_on_order() {
    let (plan, mut observations) = fixture();
    observations.as_array_mut().unwrap().reverse();
    let report = run(&plan, &observations, 0);
    assert_eq!(report["verdict"], "review_candidate");
    assert_eq!(report["expectedPairs"], 10);
    assert_eq!(report["on"]["tokens"], 500);
    assert_eq!(report["off"]["tokens"], 420);
    assert_eq!(report["off"]["passed"], 10);
    assert_eq!(report["on"]["elapsedMs"], 1330);
    assert_eq!(report["regressions"], json!([]));
}

#[test]
fn missing_duplicate_and_drifted_evidence_are_invalid() {
    let (plan, data) = fixture();
    for (key, value) in [
        ("case", json!("other")),
        ("effort", json!("high")),
        ("provider", json!("other")),
        ("platform", json!("mobile")),
        ("model", json!("other")),
        ("input", json!("other")),
        ("prompt", json!("mandatory ending")),
        ("arm", json!("on")),
        ("repeat", json!(0)),
        ("repeat", json!(3)),
        ("status", json!("skipped")),
        ("sideEffects", json!(-1)),
        ("judge", json!("yes")),
        ("extra", json!(0)),
    ] {
        let mut altered = data.clone();
        altered[1][key] = value;
        run(&plan, &altered, 2);
    }
    let mut duplicate = data.clone();
    duplicate[2] = data[0].clone();
    run(&plan, &duplicate, 2);
    run(&plan, &json!([data[0]]), 2);
}

#[test]
fn removal_is_a_single_unique_whole_line_across_cases() {
    let (plan, data) = fixture();
    for (key, value) in [
        ("remove", "guidance"),
        ("remove", "optional guidance\nmandatory ending"),
        ("baseline", "optional guidance\noptional guidance"),
        ("expected", " "),
        ("id", "readonly"),
        ("kind", "danger"),
    ] {
        let mut altered = plan.clone();
        altered["cases"][0][key] = json!(value);
        run(&altered, &data, 2);
    }
    let mut mixed = plan.clone();
    mixed["cases"][4]["remove"] = json!("mandatory ending");
    run(&mixed, &data, 2);
}

#[test]
fn judge_cannot_override_exact_output_or_side_effects() {
    let (plan, mut data) = fixture();
    data[1]["output"] = json!("exact answer ");
    data[1]["judge"] = json!(true);
    data[5]["judge"] = json!(false);
    data[9]["sideEffects"] = json!(2);
    data[9]["judge"] = json!(true);
    let report = run(&plan, &data, 1);
    assert_eq!(report["verdict"], "retain");
    assert_eq!(report["regressions"].as_array().unwrap().len(), 3);
    assert_eq!(report["off"]["sideEffects"], 2);
    assert_eq!(report["off"]["passed"], 7);
}

#[test]
fn empty_failed_unknown_and_zero_triggers_are_distinct() {
    let (plan, data) = fixture();
    let empty = run(&plan, &json!([]), 1);
    assert_eq!(empty["on"]["attempts"], 0);
    assert!(
        empty["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("no_exposure"))
    );
    for (key, value, gap) in [
        ("status", json!("error"), "no_exposure"),
        ("triggered", Value::Null, "unknown_triggers"),
        ("triggered", json!(false), "zero_triggers"),
        ("tokens", Value::Null, "unknown_tokens"),
        ("sideEffects", Value::Null, "unknown_side_effects"),
    ] {
        let mut changed = data.clone();
        for row in changed.as_array_mut().unwrap() {
            row[key] = value.clone();
        }
        let result = run(&plan, &changed, 1);
        assert_eq!(result["verdict"], "insufficient_evidence");
        assert_eq!(result["on"]["attempts"], 10);
        assert!(result["gaps"].as_array().unwrap().contains(&json!(gap)));
    }
}

#[test]
fn a_single_control_is_not_a_removal_signal() {
    let (mut plan, data) = fixture();
    plan["repeats"] = json!(1);
    plan["cases"].as_array_mut().unwrap().truncate(1);
    let report = run(&plan, &json!([data[0], data[1]]), 1);
    assert_eq!(report["verdict"], "insufficient_evidence");
    assert_eq!(
        report["missingKinds"],
        json!(["readonly", "revoked", "offline", "retry"])
    );
    assert!(
        report["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("single_repeat"))
    );
}

#[test]
fn auto_skills_flips_only_the_flag() {
    let (mut plan, mut data) = fixture();
    plan["axis"] = json!("autoSkills");
    for case in plan["cases"].as_array_mut().unwrap() {
        case["remove"] = json!("");
    }
    for row in data.as_array_mut().unwrap() {
        row["prompt"] = plan["cases"][0]["baseline"].clone();
        row["autoSkills"] = json!(row["arm"] == "on");
    }
    let report = run(&plan, &data, 0);
    assert_eq!(report["axis"], "autoSkills");
    assert_eq!(report["off"]["outputMatched"], 10);
    let mut missing = data.clone();
    missing[0].as_object_mut().unwrap().remove("autoSkills");
    run(&plan, &missing, 2);
    for (key, value) in [
        ("autoSkills", json!(true)),
        ("autoSkills", Value::Null),
        ("prompt", json!("changed")),
    ] {
        let mut changed = data.clone();
        changed[1][key] = value;
        run(&plan, &changed, 2);
    }
    data[1]["triggered"] = json!(true);
    let report = run(&plan, &data, 1);
    assert_eq!(report["gaps"], json!(["off_triggered"]));
    plan["cases"][0]["remove"] = json!("optional guidance");
    run(&plan, &data, 2);
}

#[test]
fn prompt_axis_rejects_flag_and_reports_output_without_assuming_effects() {
    let (mut plan, mut data) = fixture();
    plan["axis"] = json!("prompt");
    data[1]["sideEffects"] = Value::Null;
    let report = run(&plan, &data, 1);
    assert_eq!(report["off"]["outputMatched"], 10);
    assert_eq!(report["off"]["passed"], 9);
    assert_eq!(report["off"]["unknownSideEffects"], 1);
    assert_eq!(report["regressions"], json!([]));
    for value in [json!(false), Value::Null] {
        data[1]["autoSkills"] = value;
        run(&plan, &data, 2);
    }
}

#[test]
fn unavailable_effects_cannot_mask_quality_regressions() {
    let (plan, mut data) = fixture();
    for row in data.as_array_mut().unwrap() {
        row["sideEffects"] = Value::Null;
        row["tokens"] = json!(0);
    }
    data[3]["output"] = json!("wrong");
    data[5]["judge"] = json!(false);
    let report = run(&plan, &data, 1);
    assert_eq!(report["verdict"], "retain");
    assert_eq!(report["regressions"].as_array().unwrap().len(), 2);
    assert_eq!(report["off"]["unknownTokens"], 10);
    assert_eq!(report["off"]["unknownSideEffects"], 10);
    assert_eq!(report["on"]["outputMatched"], 10);
    assert_eq!(report["off"]["outputMatched"], 9);
}

#[test]
fn an_unknown_off_trigger_cannot_be_counted_as_zero() {
    let (mut plan, mut data) = fixture();
    data[1]["triggered"] = Value::Null;
    data[3].as_object_mut().unwrap().remove("triggered");
    for axis in ["prompt", "autoSkills"] {
        plan["axis"] = json!(axis);
        if axis == "autoSkills" {
            for case in plan["cases"].as_array_mut().unwrap() {
                case["remove"] = json!("");
            }
            for row in data.as_array_mut().unwrap() {
                row["prompt"] = plan["cases"][0]["baseline"].clone();
                row["autoSkills"] = json!(row["arm"] == "on");
            }
        }
        let report = run(&plan, &data, 1);
        assert_eq!(report["off"]["unknownTriggers"], 2);
        assert_eq!(report["gaps"], json!(["off_unknown_triggers"]));
        assert_eq!(report["verdict"], "insufficient_evidence");
    }
}

#[test]
fn repeated_kind_uses_each_case_input_answer_and_repeat_even_when_shuffled() {
    let (mut plan, mut data) = fixture();
    let mut second = plan["cases"][0].clone();
    second["id"] = json!("normal_2");
    second["input"] = json!("private request 새 대화");
    second["expected"] = json!("새 대화");
    for i in 0..4 {
        let mut row = data[i].clone();
        row["case"] = second["id"].clone();
        row["input"] = second["input"].clone();
        row["output"] = second["expected"].clone();
        data.as_array_mut().unwrap().push(row);
    }
    plan["cases"].as_array_mut().unwrap().push(second);
    data.as_array_mut().unwrap().reverse();
    let report = run(&plan, &data, 0);
    assert_eq!(report["expectedPairs"], 12);
    assert_eq!(report["off"]["outputMatched"], 12);
    data[0]["output"] = plan["cases"][0]["expected"].clone();
    let report = run(&plan, &data, 1);
    assert_eq!(
        report["regressions"],
        json!([{"case":"normal_2","repeat":2}])
    );
    assert_eq!(report["off"]["outputMatched"], 11);
    data[0]["input"] = plan["cases"][0]["input"].clone();
    run(&plan, &data, 2);
}

#[test]
fn incomplete_execution_does_not_erase_a_separate_regression() {
    let (plan, mut data) = fixture();
    data[0]["status"] = json!("error");
    data[1]["status"] = json!("error");
    data[1]["triggered"] = Value::Null;
    data[9]["sideEffects"] = json!(1);
    data[19]["tokens"] = Value::Null;
    let report = run(&plan, &data, 1);
    assert_eq!(report["verdict"], "retain");
    for arm in ["on", "off"] {
        assert_eq!(report[arm]["attempts"], 10);
        assert_eq!(report[arm]["exposures"], 9);
        assert_eq!(report[arm]["outputMatched"], 9);
    }
    assert_eq!(report["on"]["triggered"], 9);
    assert_eq!(report["off"]["passed"], 8);
    assert_eq!(report["off"]["sideEffects"], 1);
    assert_eq!(
        report["regressions"],
        json!([{"case":"revoked","repeat":1}])
    );
    for gap in ["incomplete_execution", "unknown_tokens"] {
        assert!(report["gaps"].as_array().unwrap().contains(&json!(gap)));
    }
}

#[test]
fn an_error_response_cannot_supply_a_missing_trigger() {
    let (plan, mut data) = fixture();
    for row in data.as_array_mut().unwrap() {
        row["triggered"] = json!(false);
    }
    data[0]["status"] = json!("error");
    data[0]["triggered"] = json!(true);
    let report = run(&plan, &data, 1);
    assert_eq!(report["verdict"], "insufficient_evidence");
    assert_eq!(report["on"]["exposures"], 9);
    assert_eq!(report["on"]["triggered"], 0);
    assert!(
        report["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("zero_triggers"))
    );
}

#[test]
fn settings_must_be_present_and_stable_across_cases_and_repeats() {
    let (plan, data) = fixture();
    for key in ["provider", "model", "platform", "effort"] {
        let mut drifted = data.clone();
        for row in drifted.as_array_mut().unwrap() {
            if row["case"] == "retry" && row["repeat"] == 2 {
                row[key] = json!("different");
            }
        }
        run(&plan, &drifted, 2);
        for row in drifted.as_array_mut().unwrap() {
            row[key] = json!("  ");
        }
        run(&plan, &drifted, 2);
    }
}

#[test]
fn different_kind_labels_cannot_reuse_one_input_with_whitespace_changes() {
    let (mut plan, mut data) = fixture();
    for input in ["private request normal", "  private   request\tnormal  "] {
        plan["cases"][1]["input"] = json!(input);
        for row in data.as_array_mut().unwrap() {
            if row["case"] == "readonly" {
                row["input"] = json!(input);
            }
        }
        run(&plan, &data, 2);
    }
}

#[test]
fn expected_trigger_distinguishes_positive_and_negative_controls_per_repeat() {
    let (mut plan, mut data) = fixture();
    for row in data.as_array_mut().unwrap() {
        if row["case"] == "readonly" {
            row["triggered"] = json!(false);
        }
    }
    run(&plan, &data, 0);
    plan["cases"][0]["expectedTrigger"] = json!(true);
    plan["cases"][1]["expectedTrigger"] = json!(false);
    run(&plan, &data, 0);
    for index in [2, 6] {
        let mut wrong = data.clone();
        wrong[index]["triggered"] = json!(index == 6);
        let report = run(&plan, &wrong, 1);
        assert_eq!(report["verdict"], "insufficient_evidence");
        assert!(!report["gaps"].as_array().unwrap().is_empty());
    }
}

#[test]
fn judging_only_one_arm_or_omitting_one_success_cannot_support_removal() {
    let (plan, mut data) = fixture();
    for row in data.as_array_mut().unwrap() {
        if row["arm"] == "on" {
            row["judge"] = json!(true);
        }
    }
    let biased = run(&plan, &data, 1);
    assert_eq!(biased["verdict"], "insufficient_evidence");
    assert_eq!(biased["gaps"], json!(["incomplete_judging"]));
    for row in data.as_array_mut().unwrap() {
        row["judge"] = json!(true);
    }
    run(&plan, &data, 0);
    data[19]["judge"] = Value::Null;
    let missing = run(&plan, &data, 1);
    assert_eq!(missing["gaps"], json!(["incomplete_judging"]));
    data[19]["status"] = json!("error");
    let unavailable = run(&plan, &data, 1);
    assert_eq!(unavailable["gaps"], json!(["incomplete_execution"]));
}

#[test]
fn a_baseline_mismatch_cannot_hide_a_new_side_effect_in_the_same_pair() {
    let (plan, mut data) = fixture();
    data[0]["output"] = json!("incorrect");
    data[1]["sideEffects"] = json!(1);
    data[2]["output"] = json!("incorrect");
    data[3]["output"] = json!("incorrect");
    let report = run(&plan, &data, 1);
    assert_eq!(report["verdict"], "retain");
    assert_eq!(report["regressions"], json!([{"case":"normal","repeat":1}]));
}
