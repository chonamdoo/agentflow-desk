use af_evidence::judge::{
    self, GrammarCtx, JUDGE_RULES, evaluate_golden, rules_digest, rules_digest_for,
};
use serde_json::Value;

#[test]
fn golden_vectors_match_expectations_and_pinned_judge_rules_digest() {
    let raw: Value = serde_json::from_str(include_str!("../src/judge/golden.json")).unwrap();
    let computed = evaluate_golden();

    let expect_casefold: Vec<String> = raw["casefold"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["expect"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(computed["casefold"], serde_json::json!(expect_casefold));

    for group in [
        "target_changed",
        "in_link_scope",
        "grammar",
        "uv_lock",
        "pub_lock",
        "judged",
    ] {
        let expected: Vec<&Value> = raw[group]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| &c["expect"])
            .collect();
        let actual: Vec<&Value> = computed[group].as_array().unwrap().iter().collect();
        assert_eq!(actual, expected, "golden mismatch in {group}");
    }

    assert_eq!(
        JUDGE_RULES.digest,
        rules_digest(),
        "JUDGE_RULES.digest is stale; update to {}",
        rules_digest()
    );
}

#[test]
fn s4_mutated_algorithm_changes_rules_digest() {
    let raw: Value = serde_json::from_str(include_str!("../src/judge/golden.json")).unwrap();
    let mut mutated = evaluate_golden();
    let mutated_casefold: Vec<String> = raw["casefold"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["input"].as_str().unwrap().to_lowercase())
        .collect();
    assert_ne!(serde_json::json!(mutated_casefold), mutated["casefold"]);
    mutated["casefold"] = serde_json::json!(mutated_casefold);
    assert_ne!(rules_digest_for(&mutated), rules_digest());

    let _ = judge::grammar(
        &["pytest".to_owned(), "-q".to_owned()],
        &GrammarCtx::default(),
    );
}
