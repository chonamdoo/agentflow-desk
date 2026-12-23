use serde_json::Value;

const OWNER_REPOS: [&str; 3] = ["desk", "core", "both"];

const TRACKING_BLOCKS: [&str; 8] = [
    "reproduction",
    "fixVerification",
    "pullRequest",
    "issueReference",
    "issueClosure",
    "rollout",
    "independentReview",
    "postMergeReplay",
];

const TRACKING_FIELDS: [&str; 7] = [
    "reproKey",
    "minimalInput",
    "failedSha",
    "expectedEffect",
    "platform",
    "provider",
    "reproPlanId",
];

pub(super) fn needs_existing_draft(action: &str) -> bool {
    matches!(
        action,
        "link" | "tracking" | "reassign" | "merge" | "split" | "evaluate-reopen"
    )
}

pub(super) fn rejected_input(action: &str, body: &Value) -> Option<&'static str> {
    match action {
        "link" => (!has_text(
            body,
            &[
                "issueRef",
                "linkedIssue",
                "linked_issue",
                "prUrl",
                "pullRequestUrl",
            ],
        ))
        .then_some("issueRef or prUrl is required"),
        "merge" => (!has_text(body, &["sourceId", "source_id", "mergedWith"]))
            .then_some("sourceId is required"),
        "reassign" => rejected_owner(body),
        "tracking" => rejected_tracking(body),
        _ => None,
    }
}

pub(super) fn with_owner_repo(action: &str, body: &Value) -> Value {
    let mut named = body.clone();
    if action == "reassign"
        && !has_text(body, &["ownerRepo"])
        && let Some(owner) = body.get("owner_repo").filter(|value| value.is_string())
        && let Some(fields) = named.as_object_mut()
    {
        fields.insert("ownerRepo".to_string(), owner.clone());
    }
    named
}

fn has_text(body: &Value, keys: &[&str]) -> bool {
    keys.iter()
        .any(|key| super::non_empty_json_str(body.get(*key)).is_some())
}

fn rejected_owner(body: &Value) -> Option<&'static str> {
    let owner = super::non_empty_json_str(body.get("ownerRepo"))
        .or_else(|| super::non_empty_json_str(body.get("owner_repo")));
    match owner {
        Some(owner) if OWNER_REPOS.contains(&owner) => None,
        Some(_) => Some("ownerRepo must be desk, core, or both"),
        None => (!has_text(body, &["target"])).then_some("ownerRepo is required"),
    }
}

fn rejected_tracking(body: &Value) -> Option<&'static str> {
    let assigned = body.get("assigned").filter(|value| !value.is_null());
    if assigned.is_some_and(|value| !value.is_boolean()) {
        return Some("assigned must be true or false");
    }
    let supplied = assigned.is_some()
        || ["coreTrack", "deskTrack"]
            .iter()
            .any(|key| body.get(*key).is_some())
        || TRACKING_FIELDS
            .iter()
            .any(|key| body.get(*key).is_some_and(is_value))
        || TRACKING_BLOCKS.iter().any(|key| {
            body.get(*key).is_some_and(|block| {
                block
                    .as_object()
                    .map_or_else(|| is_value(block), |fields| fields.values().any(is_value))
            })
        });
    (!supplied).then_some("a tracking value such as assigned or reproduction is required")
}

fn is_value(value: &Value) -> bool {
    !value.is_null() && value.as_str().is_none_or(|text| !text.trim().is_empty())
}
