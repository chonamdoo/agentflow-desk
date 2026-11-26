use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

/// Pinned abort target for Model 12 R8.
///
/// Intentionally omits any `Card`/`Origin` variant so UI retry can never accidentally
/// cancel a newer run started on the same card.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AbortTarget {
    Run { project: String, run: String },
    Request { project: String, request_id: String },
}

impl AbortTarget {
    /// Returns a compact human-facing identifier for target badges (`run` or `request_id`).
    pub fn display_target_id(&self) -> &str {
        match self {
            Self::Run { run, .. } => run,
            Self::Request { request_id, .. } => request_id,
        }
    }

    /// Returns the project identifier associated with this target.
    pub fn project(&self) -> &str {
        match self {
            Self::Run { project, .. } | Self::Request { project, .. } => project,
        }
    }
}

/// Wire payload returned by Desk's `POST /api/af/abort-run` and `POST /api/af/abort` routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfOperationResult {
    pub code: i32,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default, alias = "timed_out")]
    pub timed_out: bool,
    #[serde(default)]
    pub requested: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
}

/// Classified Model 12 outcome of an `af abort` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfAbortOutcome {
    Exit0AlreadyDone,
    Exit0Converged,
    Exit4Durable,
    Exit4PendingDurability,
    Rejected(i32),
    UnknownOutcome,
}

/// Classifies an `af abort` response according to Model 12 (§6.2).
pub fn parse_af_abort_outcome(res: Result<AfOperationResult, DeskError>) -> AfAbortOutcome {
    let Ok(op) = res else {
        return AfAbortOutcome::UnknownOutcome;
    };
    if op.timed_out {
        return AfAbortOutcome::UnknownOutcome;
    }
    match op.code {
        0 => {
            if stdout_json_indicates_already_done(&op.stdout) {
                AfAbortOutcome::Exit0AlreadyDone
            } else {
                AfAbortOutcome::Exit0Converged
            }
        }
        4 => {
            if stdout_json_confirms_durable_exit4(&op.stdout) {
                AfAbortOutcome::Exit4Durable
            } else {
                AfAbortOutcome::Exit4PendingDurability
            }
        }
        1 | 2 | 3 | 78 => AfAbortOutcome::Rejected(op.code),
        _ => AfAbortOutcome::UnknownOutcome,
    }
}

fn parse_stdout_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Some(val);
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate) {
            return Some(val);
        }
    }
    None
}

fn stdout_json_indicates_already_done(stdout: &str) -> bool {
    let Some(val) = parse_stdout_json(stdout) else {
        return false;
    };
    val.get("already")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("done"))
}

fn stdout_json_confirms_durable_exit4(stdout: &str) -> bool {
    let Some(val) = parse_stdout_json(stdout) else {
        return false;
    };
    let Some(pending) = val.get("pending").and_then(Value::as_array) else {
        return false;
    };
    !pending
        .iter()
        .any(|entry| entry.as_str() == Some("intent_durability"))
}

#[derive(Serialize)]
struct AbortRunBody<'a> {
    project: &'a str,
    run: &'a str,
}

#[derive(Serialize)]
struct AbortRequestBody<'a> {
    project: &'a str,
    request_id: &'a str,
}

impl DeskClient {
    /// Sends a pinned abort request (`POST /api/af/abort-run` or `POST /api/af/abort`).
    pub async fn post_af_abort(
        &self,
        target: &AbortTarget,
    ) -> Result<AfOperationResult, DeskError> {
        let (url, request_builder) = match target {
            AbortTarget::Run { project, run } => {
                if project.trim().is_empty() || run.trim().is_empty() {
                    return Err(DeskError::InvalidConfig(
                        "abort run target requires non-empty project and run".to_string(),
                    ));
                }
                let url = self.config().http_url("api/af/abort-run")?;
                let req = self
                    .authorized_request(Method::POST, url.clone())?
                    .json(&AbortRunBody { project, run });
                (url, req)
            }
            AbortTarget::Request {
                project,
                request_id,
            } => {
                if project.trim().is_empty() || request_id.trim().is_empty() {
                    return Err(DeskError::InvalidConfig(
                        "abort request target requires non-empty project and request_id"
                            .to_string(),
                    ));
                }
                let url = self.config().http_url("api/af/abort")?;
                let req = self
                    .authorized_request(Method::POST, url.clone())?
                    .json(&AbortRequestBody {
                        project,
                        request_id,
                    });
                (url, req)
            }
        };
        let _ = url;
        let response = request_builder
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(code: i32, stdout: &str, timed_out: bool) -> AfOperationResult {
        AfOperationResult {
            code,
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out,
            requested: None,
            origin: None,
            run: None,
        }
    }

    #[test]
    fn af_ops_classifies_exit0_already_done_vs_converged() {
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, r#"{"already":"done"}"#, false))),
            AfAbortOutcome::Exit0AlreadyDone
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, r#"{"aborted":true}"#, false))),
            AfAbortOutcome::Exit0Converged
        );
    }

    #[test]
    fn af_ops_classifies_exit4_pending_durability_conservatively() {
        assert_eq!(
            parse_af_abort_outcome(Ok(op(
                4,
                r#"{"pending":["intent_durability","scope_empty"]}"#,
                false
            ))),
            AfAbortOutcome::Exit4PendingDurability
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(4, r#"{"pending":["scope_empty"]}"#, false))),
            AfAbortOutcome::Exit4Durable
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(4, "not-json", false))),
            AfAbortOutcome::Exit4PendingDurability
        );
    }

    #[test]
    fn af_ops_classifies_rejections_and_unknown_outcomes() {
        for code in [1, 2, 3, 78] {
            assert_eq!(
                parse_af_abort_outcome(Ok(op(code, "", false))),
                AfAbortOutcome::Rejected(code)
            );
        }
        assert_eq!(
            parse_af_abort_outcome(Ok(op(75, "", false))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, "", true))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Err(DeskError::Transport("eof".to_string()))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Err(DeskError::SessionRevoked)),
            AfAbortOutcome::UnknownOutcome
        );
    }
}
