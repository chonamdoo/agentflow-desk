use http::StatusCode;
use serde_json::{Value, json};

use super::IncidentHttpError;

const OWNER_REPOS: [&str; 3] = ["core", "desk", "both"];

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

const STORED_WHEN_BLANK: [&str; 4] = [
    "condition",
    "normalControlNote",
    "minimalInput",
    "minimal_input",
];

pub(super) fn check_action(action: &str, body: &Value) -> Result<(), IncidentHttpError> {
    let message = match action {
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
        "reassign" => named_owner(body)
            .is_none_or(|owner| !OWNER_REPOS.contains(&owner))
            .then_some("ownerRepo must be core, desk, or both"),
        _ => None,
    };
    refuse(message)
}

pub(super) fn check_tracking(body: &Value) -> Result<(), IncidentHttpError> {
    let flat_fields_apply = body.get("reproduction").is_none();
    let changes = body.get("assigned").is_some_and(Value::is_boolean)
        || ["coreTrack", "deskTrack"]
            .iter()
            .any(|key| body.get(*key).is_some())
        || flat_fields_apply
            && TRACKING_FIELDS
                .iter()
                .any(|key| body.get(*key).is_some_and(|value| is_change(key, value)))
        || TRACKING_BLOCKS.iter().any(|name| {
            body.get(*name)
                .and_then(Value::as_object)
                .is_some_and(|fields| {
                    fields.iter().any(|(key, value)| {
                        is_change(key, value) || *name == "independentReview" && key == "reviewer"
                    })
                })
        });
    refuse((!changes).then_some("tracking needs at least one value to change"))
}

pub(super) fn with_owner_repo(action: &str, body: &Value) -> Value {
    let mut named = body.clone();
    if action == "reassign"
        && let Some(owner) = named_owner(body)
        && let Some(fields) = named.as_object_mut()
    {
        fields.insert("ownerRepo".to_string(), json!(owner));
    }
    named
}

fn refuse(message: Option<&'static str>) -> Result<(), IncidentHttpError> {
    message.map_or(Ok(()), |message| {
        Err(IncidentHttpError::with_extra(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            message,
            json!({
                "realWorkCreated": false,
                "sideEffectCount": 0,
                "external_requests_sent": 0,
            }),
        ))
    })
}

fn has_text(body: &Value, keys: &[&str]) -> bool {
    keys.iter()
        .any(|key| super::non_empty_json_str(body.get(*key)).is_some())
}

fn named_owner(body: &Value) -> Option<&str> {
    super::non_empty_json_str(body.get("ownerRepo"))
        .or_else(|| super::non_empty_json_str(body.get("owner_repo")))
}

fn is_change(key: &str, value: &Value) -> bool {
    !value.is_null()
        && (STORED_WHEN_BLANK.contains(&key)
            || value.as_str().is_none_or(|text| !text.trim().is_empty()))
}
