use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::sessions::SendMessageModelSelection;
use crate::transcript::WhenBusy;

#[path = "swarm_batches.rs"]
pub mod swarm_batches;
pub use swarm_batches::{
    MAX_SWARM_BATCH_LIMIT, MAX_SWARM_SLICE_REF_LEN, SwarmBatchDecisionAction,
    SwarmBatchDecisionResponse, SwarmBatchDetail, SwarmBatchDispatchError, SwarmBatchIntegration,
    SwarmBatchListResponse, SwarmBatchRealtimeEvent, SwarmBatchRetryResponse,
    SwarmBatchReviseRequest, SwarmBatchReviseResponse, SwarmBatchReviseSliceRequest,
    SwarmBatchScope, SwarmBatchSliceDetail, SwarmBatchSliceOutcome, SwarmBatchSliceStatus,
    SwarmBatchState, SwarmBatchStateFilter, SwarmBatchWarning, SwarmDecision,
    normalize_retry_slice_refs,
};

/// Request payload for `POST /api/orchestration/home/project-request`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeProjectRequestBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_epoch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_busy: Option<WhenBusy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<SendMessageModelSelection>,
}

/// Request payload for `POST /api/orchestration/home/project-request/{binding_id}/confirm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmHomeProjectRequestBody {
    pub content: String,
    pub target_project_id: String,
    pub target_epoch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<SendMessageModelSelection>,
}

/// Candidate project option returned when a Home project request target is ambiguous.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeProjectCandidate {
    pub project_id: String,
    #[serde(alias = "name")]
    pub project_name: String,
    pub target_epoch: String,
}

/// Typed response returned by `POST /api/orchestration/home/project-request` and its confirm route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum HomeProjectRequestResponse {
    #[serde(rename = "delivered", alias = "direct_routed")]
    DirectRouted {
        #[serde(default, rename = "bindingId")]
        binding_id: String,
        #[serde(default, rename = "homeMessageId")]
        home_message_id: String,
        #[serde(rename = "projectId")]
        project_id: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        wake: Option<Value>,
        #[serde(default)]
        turn: Option<Value>,
    },
    #[serde(rename = "ambiguous_project_target")]
    AmbiguousProjectTarget {
        #[serde(rename = "bindingId")]
        binding_id: String,
        #[serde(default, rename = "homeMessageId")]
        home_message_id: String,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        candidates: Vec<HomeProjectCandidate>,
        #[serde(default)]
        wakes: u32,
        #[serde(default)]
        a2ui: Option<Value>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deserializes_direct_routed_response() {
        let raw = json!({
            "kind": "delivered",
            "bindingId": "hb-1",
            "homeMessageId": "hm-1",
            "projectId": "proj-alpha",
            "sessionId": "sess-pm-1",
            "wake": { "provenance": "user", "turnIndex": 1 },
            "turn": { "status": "sent" }
        });
        let parsed: HomeProjectRequestResponse = serde_json::from_value(raw).expect("parse");
        match parsed {
            HomeProjectRequestResponse::DirectRouted {
                binding_id,
                home_message_id,
                project_id,
                session_id,
                wake,
                turn,
            } => {
                assert_eq!(binding_id, "hb-1");
                assert_eq!(home_message_id, "hm-1");
                assert_eq!(project_id, "proj-alpha");
                assert_eq!(session_id, "sess-pm-1");
                assert!(wake.is_some());
                assert!(turn.is_some());
            }
            other => panic!("expected DirectRouted, got {other:?}"),
        }
    }

    #[test]
    fn deserializes_ambiguous_response_with_name_and_project_name_aliases() {
        let raw = json!({
            "kind": "ambiguous_project_target",
            "bindingId": "hb-ambig",
            "homeMessageId": "hm-ambig",
            "reason": "multiple_matches",
            "candidates": [
                { "projectId": "p1", "name": "Dup A", "targetEpoch": "ep-1" },
                { "projectId": "p2", "projectName": "Dup B", "targetEpoch": "ep-2" }
            ],
            "wakes": 0
        });
        let parsed: HomeProjectRequestResponse = serde_json::from_value(raw).expect("parse");
        match parsed {
            HomeProjectRequestResponse::AmbiguousProjectTarget {
                binding_id,
                reason,
                candidates,
                wakes,
                ..
            } => {
                assert_eq!(binding_id, "hb-ambig");
                assert_eq!(reason, "multiple_matches");
                assert_eq!(wakes, 0);
                assert_eq!(
                    candidates,
                    vec![
                        HomeProjectCandidate {
                            project_id: "p1".into(),
                            project_name: "Dup A".into(),
                            target_epoch: "ep-1".into(),
                        },
                        HomeProjectCandidate {
                            project_id: "p2".into(),
                            project_name: "Dup B".into(),
                            target_epoch: "ep-2".into(),
                        },
                    ]
                );
            }
            other => panic!("expected AmbiguousProjectTarget, got {other:?}"),
        }
    }
}
