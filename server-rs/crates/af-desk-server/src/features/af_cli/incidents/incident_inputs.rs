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

const FLAT_REPRODUCTION_FIELDS: [&str; 7] = [
    "reproKey",
    "minimalInput",
    "failedSha",
    "expectedEffect",
    "platform",
    "provider",
    "reproPlanId",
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
            .any(|key| body.get(*key).is_some_and(changes_track))
        || flat_fields_apply
            && FLAT_REPRODUCTION_FIELDS.iter().any(|key| {
                body.get(*key)
                    .is_some_and(|value| stores("reproduction", key, value))
            })
        || TRACKING_BLOCKS.iter().any(|block| {
            body.get(*block)
                .is_some_and(|fields| changes_block(block, fields))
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

fn changes_track(track: &Value) -> bool {
    track.is_null()
        || track.as_object().is_some_and(|fields| {
            fields.iter().any(|(key, value)| match key.as_str() {
                "issueRef" => value.is_null() || is_text(value),
                "pullRequest" | "rollout" => changes_block(key, value),
                _ => false,
            })
        })
}

fn changes_block(block: &str, fields: &Value) -> bool {
    fields
        .as_object()
        .is_some_and(|fields| fields.iter().any(|(key, value)| stores(block, key, value)))
}

fn is_text(value: &Value) -> bool {
    super::non_empty_json_str(Some(value)).is_some()
}

fn stores(block: &str, key: &str, value: &Value) -> bool {
    match block {
        "reproduction" => match key {
            "reproKey" | "repro_key" | "failedSha" | "failed_sha" | "baseSha" | "base_sha"
            | "expectedEffect" | "expected_effect" | "baseFailedTest" | "base_failed_test"
            | "platform" | "provider" | "reproPlanId" | "repro_plan_id" | "status" => {
                is_text(value)
            }
            "condition" => value.is_string(),
            "minimalInput" | "minimal_input" | "crossScreenReplay" | "cross_screen_replay" => {
                !value.is_null()
            }
            "sideEffectCount" | "side_effect_count" => value.is_u64(),
            "reproExecuted" => value.as_bool() == Some(true),
            _ => false,
        },
        "fixVerification" => match key {
            "fixSha" | "reproKey" => is_text(value),
            "sameTestPassed" | "normalControlPassed" => value.is_boolean(),
            "normalControlNote" => value.is_string(),
            _ => false,
        },
        "pullRequest" => match key {
            "url" | "author" | "headSha" | "mergeSha" => is_text(value),
            "creationApprovedByHuman" | "merged" => value.is_boolean(),
            _ => false,
        },
        "issueReference" => key == "issueRef" && is_text(value),
        "issueClosure" => key == "closed" && value.is_boolean(),
        "rollout" => match key {
            "buildVersion" | "buildSha256" | "kitVersion" | "kitSha256" | "deskVersion"
            | "deskSha256" | "sampleId" | "observedBuildRef" => is_text(value),
            "deployed"
            | "provenanceVerified"
            | "contractPremiseObserved"
            | "normalResultConfirmed" => value.is_boolean(),
            _ => false,
        },
        "independentReview" => match key {
            "reviewer" | "reviewedSha" => value.is_null() || value.is_string(),
            "verdict" => is_text(value),
            _ => false,
        },
        "postMergeReplay" => key == "mainSha" && is_text(value),
        _ => false,
    }
}
