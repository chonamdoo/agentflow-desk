use af_desk_db::DbError;
use serde_json::Value;

use super::types::{DirectApiResponse, DirectApiStopReason};

pub enum DirectApiNextStep {
    Answer,
    RunTools,
}

pub struct DirectApiUnfinishedResponse {
    pub code: &'static str,
    pub message: String,
}

pub fn next_step(
    response: &DirectApiResponse,
) -> Result<DirectApiNextStep, DirectApiUnfinishedResponse> {
    let (code, what) = match response.stop_reason {
        DirectApiStopReason::EndTurn
            if response.text.trim().is_empty() && response.tool_calls.is_empty() =>
        {
            ("direct_api_response_empty", "was empty")
        }
        DirectApiStopReason::EndTurn => return Ok(DirectApiNextStep::Answer),
        DirectApiStopReason::ToolUse if !response.tool_calls.is_empty() => {
            return Ok(DirectApiNextStep::RunTools);
        }
        DirectApiStopReason::Refusal | DirectApiStopReason::Safety => {
            ("direct_api_response_refused", "was refused")
        }
        DirectApiStopReason::ToolUse
        | DirectApiStopReason::MaxTokens
        | DirectApiStopReason::Incomplete
        | DirectApiStopReason::Other => ("direct_api_response_incomplete", "did not finish"),
    };
    let reason = response
        .stop_reason_detail
        .as_deref()
        .unwrap_or("no stop reason");
    Err(DirectApiUnfinishedResponse {
        code,
        message: format!("Direct API response {what} ({reason}), so it was not saved as an answer"),
    })
}

fn is_effort_value(value: &Value) -> bool {
    !value.is_null() && value.as_str().is_none_or(|text| !text.trim().is_empty())
}

pub fn body_requests_effort(body: &Value) -> bool {
    ["/effort", "/input/effort", "/modelSelection/effort"]
        .iter()
        .filter_map(|pointer| body.pointer(pointer))
        .any(is_effort_value)
}

pub fn requests_effort(effort: Option<&str>) -> bool {
    effort.is_some_and(|text| !text.trim().is_empty())
}

pub fn effort_unsupported_error() -> DbError {
    DbError::InvalidInput {
        code: "direct_api_effort_unsupported",
        message: "Direct API runtimes do not support reasoning effort; send the message without it"
            .to_string(),
    }
}
