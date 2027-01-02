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

    pub fn refusal_message(&self) -> Option<String> {
        let Self::HttpStatus {
            status: 400 | 403 | 409 | 422,
            message,
        } = self
        else {
            return None;
        };
        if self.is_read_only_device() {
            return None;
        }
        let body = serde_json::from_str::<serde_json::Value>(message).ok()?;
        let raw = body.pointer("/error/message")?.as_str()?;
        sanitize_refusal_message(raw)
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
                    .and_then(|e| e.get("code").or_else(|| e.as_str().map(|_| e)))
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

    pub fn is_project_skill_approval_conflict(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 409, .. })
            && self.api_error_code().as_deref().is_some_and(|c| {
                c == crate::agent_config::PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE
            })
    }

    pub fn is_agents_cursor_stale(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 409, .. })
            && self
                .api_error_code()
                .as_deref()
                .is_some_and(|c| c == crate::session_agents::AGENTS_CURSOR_STALE_CODE)
    }

    pub fn is_invalid_agents_cursor(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 400, .. })
            && self
                .api_error_code()
                .as_deref()
                .is_some_and(|c| c == crate::session_agents::INVALID_CURSOR_CODE)
    }

    pub fn is_capability_unavailable(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 503, .. })
            && self
                .api_error_code()
                .as_deref()
                .is_some_and(|c| c == "capability_unavailable")
    }

    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 401, .. })
    }

    pub fn is_turn_not_active(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 409, .. })
            && self
                .api_error_code()
                .as_deref()
                .is_some_and(|c| c == "turn_not_active")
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

    pub fn is_empty_plan_approval(&self) -> bool {
        matches!(self, Self::HttpStatus { status: 400, .. })
            && self
                .api_error_code()
                .as_deref()
                .is_some_and(|c| c == "empty_plan_approval")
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

fn sanitize_refusal_message(raw: &str) -> Option<String> {
    let stripped = crate::starter_issues::strip_terminal_escapes(raw);
    let mut cleaned = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if crate::starter_issues::is_bidi_or_zero_width(ch) {
            continue;
        }
        if matches!(
            ch,
            '\r' | '\n' | '\t' | '\u{2028}' | '\u{2029}' | '\u{0085}'
        ) {
            cleaned.push(' ');
            continue;
        }
        if ch.is_control() {
            continue;
        }
        cleaned.push(ch);
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<!doctype html")
        || lower.starts_with("<html")
        || lower.contains("<script")
    {
        return None;
    }
    let sanitized = crate::mcp::sanitize_mcp_error_message(trimmed);
    (!sanitized.is_empty()).then_some(sanitized)
}
