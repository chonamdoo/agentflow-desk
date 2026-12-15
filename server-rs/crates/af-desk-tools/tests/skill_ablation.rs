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
