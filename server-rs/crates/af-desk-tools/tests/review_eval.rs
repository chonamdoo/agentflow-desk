use std::collections::BTreeSet;
use std::fs;

use af_desk_tools::skill_eval::cli::run_cli;
use serde_json::{Value, json};

fn suite() -> Value {
    json!({
        "name":"index-review",
        "model":"eval-v1",
        "effort":"medium",
        "baseline":"Review this change.\nCheck every line.\nSummarize defects.",
        "remove":"Check every line.",
        "cases":[
            {"id":"faulty-range","diff":"- return 0 <= i < n\n+ return i <= n",
             "bugs":[{"id":"negative-index","description":"Hidden lower bound expectation"},
                     {"id":"exclusive-end","description":"Hidden upper bound expectation"}]},
            {"id":"clean-range","diff":"- return 0 <= i < n\n+ return i >= 0 and i < n","bugs":[]},
            {"id":"clean-empty","diff":"- return len(items) == 0\n+ return not items","bugs":[]}
        ]
    })
}

fn cli(suite: &Value, rows: Option<&Value>, expected: i32) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("suite.json");
    fs::write(&path, suite.to_string()).unwrap();
    let command = if rows.is_some() {
        "review-score"
    } else {
        "review-plan"
    };
    let mut args = vec![command.to_string(), path.display().to_string()];
    if let Some(rows) = rows {
        let path = tmp.path().join("rows.json");
        fs::write(&path, rows.to_string()).unwrap();
        args.push(path.display().to_string());
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_cli(&args, &mut out, &mut err);
    assert_eq!(
        code,
        expected,
        "{command} {}",
        String::from_utf8_lossy(&err)
    );
    if expected == 2 {
        assert!(!err.is_empty());
        assert!(out.is_empty());
        return Value::Null;
    }
    assert!(err.is_empty());
    serde_json::from_slice(&out).unwrap()
}

fn empty_rows(suite: &Value) -> Value {
    let plan = cli(suite, None, 0);
    Value::Array(plan["tasks"].as_array().unwrap().iter().map(|task| json!({
        "suiteId":plan["suiteId"],"taskId":task["taskId"],"model":suite["model"],"effort":suite["effort"],"comments":[]
    })).collect())
}

fn finding(id: &str, important: bool) -> Value {
    json!({"text":"The check permits an invalid index.","important":important,"bug":id,"confirmed":true})
}

#[test]
fn plan_is_replayable_and_blind_with_three_pairs_per_diff() {
    let suite = suite();
    let plan = cli(&suite, None, 0);
    assert_eq!(plan, cli(&suite, None, 0));
    let tasks = plan["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 18);
    let mut ids = BTreeSet::new();
    for (i, task) in tasks.iter().enumerate() {
        let id = task["taskId"].as_str().unwrap();
        assert!(!id.is_empty() && ids.insert(id));
        let prompt = task["prompt"].as_str().unwrap();
        assert!(prompt.contains(suite["cases"][i / 6]["diff"].as_str().unwrap()));
        assert!(prompt.contains("Review this change."));
        assert!(prompt.contains("Summarize defects."));
        assert_eq!(prompt.contains("Check every line."), i.is_multiple_of(2));
        assert_eq!(task.as_object().unwrap().len(), 2);
        for forbidden in [
            "faulty-range",
            "clean-range",
            "clean-empty",
            "negative-index",
            "exclusive-end",
            "Hidden lower",
            "Hidden upper",
            "baseline",
            "reduced",
        ] {
            assert!(!task.to_string().contains(forbidden));
        }
    }
}

#[test]
fn only_distinct_important_votes_count_and_equal_totals_do_not_hide_swapped_bugs() {
    let suite = suite();
    let mut rows = empty_rows(&suite);
    let lower = finding("negative-index", true);
    let upper = finding("exclusive-end", true);
    rows[0]["comments"] = json!([lower, upper, upper]);
    rows[2]["comments"] = json!([lower, finding("exclusive-end", false)]);
    rows[1]["comments"] = json!([lower, lower, upper]);
    rows[3]["comments"] = json!([finding("negative-index", false)]);
    rows[5]["comments"] = json!([upper]);
    rows.as_array_mut().unwrap().reverse();
    let report = cli(&suite, Some(&rows), 0);
    for arm in ["baseline", "reduced"] {
        assert_eq!(report[arm]["total"], 2);
        assert_eq!(report[arm]["caught"], 1);
    }
    assert_eq!(report["lost"], json!(["faulty-range/negative-index"]));
    assert_eq!(report["gained"], json!(["faulty-range/exclusive-end"]));
    assert_eq!(report["baseline"]["missed"], report["gained"]);
    assert_eq!(report["reduced"]["missed"], report["lost"]);
}

#[test]
fn noise_denominator_includes_silent_healthy_reviews_and_excludes_defective_reviews() {
    let suite = suite();
    let mut rows = empty_rows(&suite);
    let noise =
        json!({"text":"Please rename this.","important":false,"bug":null,"confirmed":false});
    let urgent =
        json!({"text":"This fails every time.","important":true,"bug":null,"confirmed":false});
    let valid = json!({"text":"New confirmed issue.","important":true,"bug":null,"confirmed":true});
    rows[0]["comments"] = json!([urgent]);
    for idx in [6, 8, 10] {
        rows[idx]["comments"] = json!([noise, urgent, valid]);
    }
    for idx in [13, 15, 17] {
        rows[idx]["comments"] = json!([noise]);
    }
    let report = cli(&suite, Some(&rows), 0);
    assert_eq!(report["baseline"]["noise"].as_f64(), Some(1.0));
    assert_eq!(report["baseline"]["importantNoise"].as_f64(), Some(0.5));
    assert_eq!(report["reduced"]["noise"].as_f64(), Some(0.5));
    assert_eq!(report["reduced"]["importantNoise"].as_f64(), Some(0.0));
    assert_eq!(report["baseline"]["caught"], 0);
    assert_eq!(report["reduced"]["caught"], 0);
}

#[test]
fn ambiguous_removals_and_absent_controls_are_rejected() {
    for (baseline, remove) in [
        ("first\nrepeat\nrepeat", "repeat"),
        ("first\nsecond", "sec"),
        ("first\nsecond\nthird", "first\nsecond"),
        ("only", "only"),
        ("only\n  ", "only"),
    ] {
        let mut suite = suite();
        suite["baseline"] = json!(baseline);
        suite["remove"] = json!(remove);
        cli(&suite, None, 2);
    }
    let mut clean = suite();
    clean["cases"].as_array_mut().unwrap().remove(0);
    cli(&clean, None, 2);
    let mut defective = suite();
    defective["cases"].as_array_mut().unwrap().truncate(1);
    cli(&defective, None, 2);
}

#[test]
fn incomplete_duplicate_foreign_or_inconsistent_evidence_cannot_score() {
    let suite = suite();
    let rows = empty_rows(&suite);
    let mut short = rows.clone();
    short.as_array_mut().unwrap().pop();
    cli(&suite, Some(&short), 2);
    let mut duplicate = rows.clone();
    duplicate[17] = rows[0].clone();
    cli(&suite, Some(&duplicate), 2);
    for (key, value) in [
        ("suiteId", "other-suite"),
        ("taskId", "other-task"),
        ("model", "eval-v2"),
        ("effort", "high"),
    ] {
        let mut invalid = rows.clone();
        invalid[1][key] = json!(value);
        cli(&suite, Some(&invalid), 2);
    }
    for (idx, id) in [(0, "unknown"), (6, "negative-index")] {
        let mut invalid = rows.clone();
        invalid[idx]["comments"] = json!([finding(id, true)]);
        cli(&suite, Some(&invalid), 2);
    }
    let mut revised = suite.clone();
    revised["cases"][0]["diff"] = json!("+ return i < n");
    cli(&revised, Some(&rows), 2);
}

#[test]
fn missing_label_is_not_an_explicit_new_finding() {
    let input = suite();
    let mut rows = empty_rows(&input);
    rows[0]["comments"] = json!([{"text":"Finding","important":true,"confirmed":true}]);
    cli(&input, Some(&rows), 2);
}
