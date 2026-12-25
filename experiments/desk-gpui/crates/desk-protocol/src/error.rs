use thiserror::Error;

use crate::inbox::AF_INBOX_READ_ONLY_CODE;

const DEVICE_SCOPE_CODE: &str = "forbidden";
const DEVICE_SCOPE_MESSAGE: &str = "This endpoint is not permitted for this mobile session.";

/// Errors returned by `desk-protocol` operations.
#[derive(Debug, Error)]
pub enum DeskError {
    /// Invalid configuration (non-loopback URL, empty token, invalid dimensions, or unsafe path).
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// HTTP or WebSocket transport failure.
    #[error("transport error: {0}")]
    Transport(String),

    /// HTTP request returned a non-success status code.
    #[error("http error {status}: {message}")]
    HttpStatus { status: u16, message: String },

    /// JSON serialization or deserialization failure.
    #[error("protocol decode error: {0}")]
    Decode(#[from] serde_json::Error),

    /// Protocol invariant violation from the server.
    #[error("protocol error: {0}")]
    Protocol(String),

    /// Attaching to an existing PTY failed; never falls back to spawning a new PTY.
    #[error("failed to attach to pty '{pty_id}': {message}")]
    PtyAttachFailed { pty_id: String, message: String },

    /// Local filesystem I/O failure (e.g. token file or binding file).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// Remote attach session was revoked (e.g. SSH tunnel exited).
    #[error("remote attach session revoked")]
    SessionRevoked,

    /// Remote `/api/health` instance identity did not match SSH session-issue output.
    #[error("remote server instance mismatch: expected '{expected}', got '{actual}'")]
    InstanceMismatch { expected: String, actual: String },
}

impl DeskError {
    /// Returns `true` when the server rejected a start mutation due to `boot-hold` mode (HTTP 409).
    pub fn is_host_boot_hold(&self) -> bool {
        matches!(
            self,
            Self::HttpStatus { status: 409, message } if message.contains("host_boot_hold")
        )
    }

    pub fn is_af_inbox_read_only(&self) -> bool {
        matches!(
            self,
            Self::HttpStatus { status: 409, message } if message.contains(AF_INBOX_READ_ONLY_CODE)
        )
    }

    pub fn is_read_only_device(&self) -> bool {
        let Self::HttpStatus {
            status: 403,
            message,
        } = self
        else {
            return false;
        };
        serde_json::from_str::<serde_json::Value>(message).is_ok_and(|body| {
            body["error"]["code"] == DEVICE_SCOPE_CODE
                && body["error"]["message"] == DEVICE_SCOPE_MESSAGE
        })
    }

    pub fn is_attach_loop_not_running(&self) -> bool {
        matches!(
            self,
            Self::HttpStatus { status: 409, message } if message.contains("attach_loop_not_running")
        )
    }

    pub fn api_error_code(&self) -> Option<String> {
        let Self::HttpStatus { message, .. } = self else {
            return None;
        };
        serde_json::from_str::<serde_json::Value>(message)
            .ok()
            .and_then(|body| {
                body.get("error")
                    .and_then(|e| e.get("code"))
                    .or_else(|| body.get("code"))
                    .and_then(serde_json::Value::as_str)
                    .map(ToString::to_string)
            })
    }

    pub fn is_request_already_settled(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 409, .. })
            && self
                .api_error_code()
                .as_deref()
                .is_some_and(|c| c == "request_already_settled")
    }

    pub fn is_request_not_found(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 404, .. })
            && self
                .api_error_code()
                .as_deref()
                .is_some_and(|c| matches!(c, "request_not_found" | "session_not_found"))
    }

    pub fn is_forbidden(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 403, .. })
    }

    pub fn is_subagent_stale(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 409, .. })
            && self.api_error_code().as_deref() == Some("subagent_stale")
    }

    pub fn is_subagent_not_controllable(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 409, .. })
            && self.api_error_code().as_deref() == Some("subagent_not_controllable")
    }

    pub fn is_runner_unavailable(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 503, .. })
            && self.api_error_code().as_deref() == Some("runner_unavailable")
    }

    pub fn is_invalid_question_answer(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 400, .. })
            && self.api_error_code().as_deref().is_some_and(|c| {
                matches!(
                    c,
                    "invalid_question_answer"
                        | "invalid_runtime_response"
                        | "invalid_question_schema"
                        | "invalid_request"
                )
            })
    }
}
