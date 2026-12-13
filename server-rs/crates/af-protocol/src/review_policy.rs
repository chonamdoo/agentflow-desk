pub use af_policy::review_policy::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackReviewPolicySnapshot {
    pub stack: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub policy: ReviewPolicy,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReviewShowPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<ReviewPolicy>,
    #[serde(default)]
    pub stack_policies: Vec<StackReviewPolicySnapshot>,
    pub stack_conflict: bool,
}

fn parse_policy_value(value: &Value, fallback_revision: Option<&str>) -> Option<ReviewPolicy> {
    let mut parsed = serde_json::from_value::<ReviewPolicy>(value.clone()).ok()?;
    if parsed.revision.is_none()
        && let Some(rev) = fallback_revision
    {
        parsed.revision = Some(rev.to_string());
    }
    Some(parsed)
}

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub fn parse_review_show_policy(show_val: Option<&Value>) -> ParsedReviewShowPolicy {
    let Some(root) = show_val else {
        return ParsedReviewShowPolicy::default();
    };
    let top_revision = non_empty_str(root.get("revision"));
    let policy = root
        .get("policy")
        .and_then(|v| parse_policy_value(v, top_revision.as_deref()))
        .or_else(|| {
            let has_extended_slots = root
                .get("slots")
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|item| item.get("primary").is_some()));
            if has_extended_slots {
                parse_policy_value(root, top_revision.as_deref())
            } else {
                None
            }
        });
    let revision = top_revision.or_else(|| policy.as_ref().and_then(|p| p.revision.clone()));

    let mut stack_policies = Vec::new();
    if let Some(arr) = root
        .get("stack_policies")
        .or_else(|| root.get("stackPolicies"))
        .or_else(|| root.get("stacks"))
        .and_then(Value::as_array)
    {
        for entry in arr {
            let Some(stack) = non_empty_str(entry.get("stack").or_else(|| entry.get("name")))
            else {
                continue;
            };
            let profile = non_empty_str(entry.get("profile"));
            let Some(stack_policy) = entry
                .get("policy")
                .and_then(|v| parse_policy_value(v, revision.as_deref()))
            else {
                continue;
            };
            stack_policies.push(StackReviewPolicySnapshot {
                stack,
                profile,
                policy: stack_policy,
            });
        }
    }

    let explicit_conflict = root
        .get("stack_conflict")
        .or_else(|| root.get("stackConflict"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let inferred_conflict = stack_policies.windows(2).any(|pair| {
        pair[0].policy.parallel != pair[1].policy.parallel
            || pair[0].policy.max_rounds != pair[1].policy.max_rounds
            || pair[0].policy.slots != pair[1].policy.slots
    });

    ParsedReviewShowPolicy {
        revision,
        policy,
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
