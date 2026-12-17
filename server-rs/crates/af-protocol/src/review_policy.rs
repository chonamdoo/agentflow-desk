pub use af_policy::review_policy::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackReviewPolicySnapshot {
    pub stack: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub policy: ReviewPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewShowPolicyState<'a> {
    Absent,
    Present(&'a ReviewPolicy),
    Invalid(&'a str),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReviewShowPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<ReviewPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_parse_error: Option<String>,
    #[serde(default)]
    pub has_extended_policy: bool,
    #[serde(default)]
    pub stack_policies: Vec<StackReviewPolicySnapshot>,
    pub stack_conflict: bool,
}

impl ParsedReviewShowPolicy {
    pub fn state(&self) -> ReviewShowPolicyState<'_> {
        if let Some(ref err) = self.policy_parse_error {
            ReviewShowPolicyState::Invalid(err.as_str())
        } else if let Some(ref policy) = self.policy {
            ReviewShowPolicyState::Present(policy)
        } else {
            ReviewShowPolicyState::Absent
        }
    }
}

fn has_non_null_key(root: &Map<String, Value>, key: &str) -> bool {
    root.get(key).is_some_and(|v| !v.is_null())
}

fn parse_policy_value(
    value: &Value,
    fallback_revision: Option<&str>,
) -> Result<ReviewPolicy, String> {
    let mut parsed = serde_json::from_value::<ReviewPolicy>(value.clone())
        .map_err(|err| format!("invalid review policy JSON: {err}"))?;
    if parsed.revision.is_none()
        && let Some(rev) = fallback_revision
    {
        parsed.revision = Some(rev.to_string());
    }
    if let Some(ref rev) = parsed.revision
        && rev.trim().is_empty()
    {
        return Err("invalid review policy JSON: revision must not be empty".to_string());
    }
    if parsed.slots.is_empty() {
        return Err("invalid review policy JSON: slots must not be empty".to_string());
    }
    if validate_review_max_rounds(parsed.max_rounds).is_err() {
        return Err(format!(
            "invalid review policy JSON: max_rounds {} out of range {MIN_REVIEW_ROUNDS}..={MAX_REVIEW_ROUNDS}",
            parsed.max_rounds
        ));
    }
    Ok(parsed)
}

fn extract_flat_policy_object(root: &Map<String, Value>) -> Option<Value> {
    let invalid_revision =
        has_non_null_key(root, "revision") && non_empty_str(root.get("revision")).is_none();
    let has_flat_policy_keys = invalid_revision
        || has_non_null_key(root, "parallel")
        || has_non_null_key(root, "max_rounds")
        || has_non_null_key(root, "maxRounds")
        || has_non_null_key(root, "slots");
    if !has_flat_policy_keys {
        return None;
    }
    let mut projected = Map::new();
    for key in ["revision", "parallel", "max_rounds", "maxRounds", "slots"] {
        if let Some(val) = root.get(key) {
            projected.insert(key.to_string(), val.clone());
        }
    }
    Some(Value::Object(projected))
}

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub fn parse_review_show_policy(show_val: Option<&Value>) -> ParsedReviewShowPolicy {
    let Some(root_val) = show_val else {
        return ParsedReviewShowPolicy::default();
    };
    let Some(root) = root_val.as_object() else {
        return ParsedReviewShowPolicy::default();
    };
    let top_revision = non_empty_str(root.get("revision"));

    let mut policy: Option<ReviewPolicy> = None;
    let mut policy_parse_error: Option<String> = None;
    let mut has_extended_policy = false;

    if let Some(nested) = root.get("policy")
        && !nested.is_null()
    {
        has_extended_policy = true;
        match parse_policy_value(nested, top_revision.as_deref()) {
            Ok(parsed) => policy = Some(parsed),
            Err(err) => policy_parse_error = Some(err),
        }
    } else if let Some(flat_obj) = extract_flat_policy_object(root) {
        has_extended_policy = true;
        match parse_policy_value(&flat_obj, top_revision.as_deref()) {
            Ok(parsed) => policy = Some(parsed),
            Err(err) => policy_parse_error = Some(err),
        }
    }

    let revision = top_revision.or_else(|| policy.as_ref().and_then(|p| p.revision.clone()));

    let mut stack_policies = Vec::new();
    if let Some(raw_stacks) = root
        .get("stack_policies")
        .or_else(|| root.get("stackPolicies"))
        .or_else(|| root.get("stacks"))
        .filter(|v| !v.is_null())
    {
        match raw_stacks.as_array() {
            Some(arr) => {
                for entry in arr {
                    let Some(stack) =
                        non_empty_str(entry.get("stack").or_else(|| entry.get("name")))
                    else {
                        has_extended_policy = true;
                        if policy_parse_error.is_none() {
                            policy_parse_error = Some(
                                "invalid stack_policies JSON: entry missing stack name".to_string(),
                            );
                        }
                        continue;
                    };
                    let profile = non_empty_str(entry.get("profile"));
                    let Some(stack_policy_val) = entry.get("policy").filter(|v| !v.is_null())
                    else {
                        has_extended_policy = true;
                        if policy_parse_error.is_none() {
                            policy_parse_error =
                                Some(format!("stack '{stack}': missing review policy object"));
                        }
                        continue;
                    };
                    has_extended_policy = true;
                    match parse_policy_value(stack_policy_val, revision.as_deref()) {
                        Ok(stack_policy) => {
                            stack_policies.push(StackReviewPolicySnapshot {
                                stack,
                                profile,
                                policy: stack_policy,
                            });
                        }
                        Err(err) => {
                            if policy_parse_error.is_none() {
                                policy_parse_error = Some(format!("stack '{stack}': {err}"));
                            }
                        }
                    }
                }
            }
            None => {
                has_extended_policy = true;
                if policy_parse_error.is_none() {
                    policy_parse_error =
                        Some("invalid stack_policies JSON: expected array".to_string());
                }
            }
        }
    }

    let explicit_conflict = root
        .get("stack_conflict")
        .or_else(|| root.get("stackConflict"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if explicit_conflict {
        has_extended_policy = true;
        if policy.is_none() && policy_parse_error.is_none() {
            policy_parse_error = Some(
                "extended review policy reports stack_conflict without valid policy".to_string(),
            );
        }
    }
    let inferred_conflict = stack_policies.windows(2).any(|pair| {
        pair[0].policy.parallel != pair[1].policy.parallel
            || pair[0].policy.max_rounds != pair[1].policy.max_rounds
            || pair[0].policy.slots != pair[1].policy.slots
    });

    ParsedReviewShowPolicy {
        revision,
        policy,
        policy_parse_error,
        has_extended_policy,
        stack_policies,
        stack_conflict: explicit_conflict || inferred_conflict,
    }
}

pub fn serialize_review_policy_stdin(policy: &ReviewPolicy) -> Result<String, serde_json::Error> {
    serde_json::to_string(policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_extended_policy_and_detects_stack_conflict() {
        let show = json!({
            "revision": "rev-7",
            "policy": {
                "revision": "rev-7",
                "parallel": true,
                "max_rounds": 2,
                "slots": [
                    {
                        "id": "primary-claude",
                        "primary": {
                            "provider": "claude",
                            "account_id": "acc-c1",
                            "model": "claude-opus-5-5",
                            "effort": "high"
                        },
                        "backups": []
                    }
                ]
            },
            "stack_policies": [
                {
                    "stack": "rust",
                    "profile": "default",
                    "policy": {
                        "parallel": true,
                        "max_rounds": 2,
                        "slots": [
                            {
                                "id": "primary-claude",
                                "primary": { "provider": "claude", "account_id": "acc-c1" },
                                "backups": []
                            }
                        ]
                    }
                },
                {
                    "stack": "web",
                    "profile": "web",
                    "policy": {
                        "parallel": false,
                        "max_rounds": 3,
                        "slots": [
                            {
                                "id": "primary-claude",
                                "primary": { "provider": "claude", "account_id": "acc-c1" },
                                "backups": []
                            }
                        ]
                    }
                }
            ]
        });

        let parsed = parse_review_show_policy(Some(&show));
        assert_eq!(parsed.revision.as_deref(), Some("rev-7"));
        assert!(parsed.has_extended_policy);
        assert!(parsed.policy_parse_error.is_none());
        assert!(parsed.stack_conflict);
        assert_eq!(parsed.stack_policies.len(), 2);
        let policy = parsed.policy.expect("policy");
        assert!(policy.parallel);
        assert_eq!(policy.max_rounds, 2);
        assert_eq!(policy.slots.len(), 1);
        assert_eq!(policy.slots[0].primary.account_id, "acc-c1");

        let encoded = serialize_review_policy_stdin(&policy).expect("serialize");
        let roundtrip: ReviewPolicy = serde_json::from_str(&encoded).expect("roundtrip");
        assert_eq!(roundtrip, policy);
    }

    #[test]
    fn parses_flat_show_with_units_and_floor_and_distinguishes_invalid_from_absent() {
        let flat_show = json!({
            "units": [{ "provider": "claude", "pinned": true }],
            "floor": "cross_provider",
            "required": 2,
            "backend": "sandbox",
            "revision": "rev-flat-1",
            "parallel": true,
            "max_rounds": 2,
            "slots": [
                {
                    "id": "slot-1",
                    "primary": { "provider": "claude", "account_id": "acc-c1" },
                    "backups": []
                }
            ]
        });
        let parsed_flat = parse_review_show_policy(Some(&flat_show));
        assert!(parsed_flat.has_extended_policy);
        assert!(parsed_flat.policy_parse_error.is_none());
        assert!(matches!(
            parsed_flat.state(),
            ReviewShowPolicyState::Present(_)
        ));
        let policy = parsed_flat.policy.expect("flat policy");
        assert_eq!(policy.revision.as_deref(), Some("rev-flat-1"));
        assert_eq!(policy.max_rounds, 2);
        assert_eq!(policy.slots[0].id, "slot-1");

        let missing_slots_extended = json!({
            "units": [{ "provider": "claude", "pinned": true }],
            "floor": "cross_provider",
            "revision": "rev-1",
            "parallel": true,
            "max_rounds": 2
        });
        let parsed_missing_slots = parse_review_show_policy(Some(&missing_slots_extended));
        assert!(parsed_missing_slots.has_extended_policy);
        assert!(parsed_missing_slots.policy.is_none());
        assert!(matches!(
            parsed_missing_slots.state(),
            ReviewShowPolicyState::Invalid(_)
        ));
        let serialized_invalid =
            serde_json::to_value(&parsed_missing_slots).expect("serialize invalid");
        assert!(serialized_invalid["policyParseError"].is_string());
        assert!(serialized_invalid.get("policyError").is_none());

        let empty_slots = json!({
            "revision": "rev-empty",
            "parallel": true,
            "max_rounds": 2,
            "slots": []
        });
        let parsed_empty_slots = parse_review_show_policy(Some(&empty_slots));
        assert!(parsed_empty_slots.has_extended_policy);
        assert!(matches!(
            parsed_empty_slots.state(),
            ReviewShowPolicyState::Invalid(_)
        ));

        let corrupt_stacks = json!({
            "units": [{ "provider": "claude", "pinned": true }],
            "floor": "cross_provider",
            "stack_policies": "corrupt"
        });
        let parsed_corrupt_stacks = parse_review_show_policy(Some(&corrupt_stacks));
        assert!(parsed_corrupt_stacks.has_extended_policy);
        assert!(matches!(
            parsed_corrupt_stacks.state(),
            ReviewShowPolicyState::Invalid(_)
        ));

        let corrupt_flat = json!({
            "units": [{ "provider": "claude", "pinned": true }],
            "floor": "cross_provider",
            "revision": "rev-bad",
            "parallel": true,
            "max_rounds": 2,
            "slots": [
                {
                    "id": "slot-1",
                    "primary": { "provider": "claude", "unknown_extra": true },
                    "backups": []
                }
            ]
        });
        let parsed_corrupt = parse_review_show_policy(Some(&corrupt_flat));
        assert!(parsed_corrupt.has_extended_policy);
        assert!(parsed_corrupt.policy.is_none());
        assert!(matches!(
            parsed_corrupt.state(),
            ReviewShowPolicyState::Invalid(_)
        ));

        let legacy_only = json!({
            "units": [{ "provider": "claude", "pinned": true }],
            "floor": "cross_provider",
            "required": 2,
            "backend": "sandbox",
            "profile": "default",
            "declared": { "slots": [{ "provider": "claude" }], "max_parallel": 1 }
        });
        let parsed_legacy = parse_review_show_policy(Some(&legacy_only));
        assert!(!parsed_legacy.has_extended_policy);
        assert!(parsed_legacy.policy_parse_error.is_none());
        assert!(matches!(
            parsed_legacy.state(),
            ReviewShowPolicyState::Absent
        ));

        let null_extended = json!({
            "units": [{ "provider": "claude", "pinned": true }],
            "floor": "cross_provider",
            "policy": null,
            "revision": null,
            "stack_policies": []
        });
        let parsed_null_extended = parse_review_show_policy(Some(&null_extended));
        assert!(!parsed_null_extended.has_extended_policy);
        assert!(matches!(
            parsed_null_extended.state(),
            ReviewShowPolicyState::Absent
        ));
    }

    #[test]
    fn revision_without_policy_preserves_concurrency_token_and_is_absent() {
        for show in [
            json!({"revision": "rev-only"}),
            json!({"revision": "rev-only", "policy": null}),
            json!({
                "units": [{ "provider": "claude", "pinned": true }],
                "floor": "cross_provider",
                "revision": "rev-only"
            }),
        ] {
            let parsed = parse_review_show_policy(Some(&show));
            assert_eq!(parsed.revision.as_deref(), Some("rev-only"));
            assert!(!parsed.has_extended_policy);
            assert!(matches!(parsed.state(), ReviewShowPolicyState::Absent));
        }
        for show in [
            json!({"revision": " "}),
            json!({"revision": 3}),
            json!({"revision": "rev-only", "policy": {}}),
            json!({"revision": "rev-only", "slots": []}),
        ] {
            let parsed = parse_review_show_policy(Some(&show));
            assert!(matches!(parsed.state(), ReviewShowPolicyState::Invalid(_)));
        }
    }

    #[test]
    fn camel_case_client_payload_deserializes_into_same_canonical_policy() {
        let client_json = json!({
            "revision": "rev-9",
            "parallel": false,
            "maxRounds": 1,
            "slots": [
                {
                    "id": "s1",
                    "primary": {
                        "provider": "codex",
                        "accountId": "acc-x1",
                        "model": "gpt-6-3-astra",
                        "effort": "high"
                    },
                    "backups": []
                }
            ]
        });
        let policy: ReviewPolicy = serde_json::from_value(client_json).expect("parse");
        assert_eq!(policy.max_rounds, 1);
        assert_eq!(policy.slots[0].primary.account_id, "acc-x1");
        let wire: Value =
            serde_json::from_str(&serialize_review_policy_stdin(&policy).expect("encode"))
                .expect("decode");
        assert_eq!(wire["max_rounds"], json!(1));
        assert_eq!(wire["slots"][0]["primary"]["account_id"], json!("acc-x1"));
    }
}
