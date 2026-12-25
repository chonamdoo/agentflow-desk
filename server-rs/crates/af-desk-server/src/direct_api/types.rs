use std::fmt;

use af_desk_db::DirectApiCallRecord;
use af_desk_db::DirectApiTokenUsage;
use af_desk_db::direct_api_binding::direct_api_fixed_host;
use af_desk_db::write_usage::UsageInitiatorKind;
use af_vault::Zeroizing;
use serde_json::Value;

use crate::capability::Capability;

macro_rules! direct_api_runtimes {
    ($($variant:ident),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum DirectApiRuntime {
            $($variant),+
        }

        impl DirectApiRuntime {
            pub(crate) const ALL: [Self; [$(Self::$variant),+].len()] = [$(Self::$variant),+];
        }
    };
}

direct_api_runtimes!(AnthropicMessages, OpenaiResponses, GoogleGenerateContent);

impl DirectApiRuntime {
    pub(crate) fn from_harness(raw: &str) -> Option<Self> {
        match af_desk_db::direct_api_binding::canonical_direct_api_harness(raw)? {
            "anthropic-messages" => Some(Self::AnthropicMessages),
            "openai-responses" => Some(Self::OpenaiResponses),
            "google-generate-content" => Some(Self::GoogleGenerateContent),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicMessages => "anthropic-messages",
            Self::OpenaiResponses => "openai-responses",
            Self::GoogleGenerateContent => "google-generate-content",
        }
    }

    pub(crate) fn fixed_host(self) -> &'static str {
        direct_api_fixed_host(self.as_str()).unwrap_or_default()
    }

    pub(crate) fn capability(self) -> Capability {
        match self {
            Self::AnthropicMessages => Capability::ProvidersAnthropicMessages,
            Self::OpenaiResponses => Capability::ProvidersOpenaiResponses,
            Self::GoogleGenerateContent => Capability::ProvidersGoogleGenerateContent,
        }
    }
}

pub struct DirectApiSecret(Zeroizing<String>);

impl DirectApiSecret {
    pub fn new(raw: String) -> Result<Self, DirectApiError> {
        let zeroed = Zeroizing::new(raw);
        let trimmed = zeroed.trim();
        if trimmed.is_empty() {
            return Err(DirectApiError::new(
                "account_unavailable",
                409,
                "Direct API credential is empty",
            ));
        }
        Ok(Self(Zeroizing::new(trimmed.to_string())))
    }

    pub(super) fn from_zeroizing(raw: Zeroizing<String>) -> Result<Self, DirectApiError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(DirectApiError::new(
                "account_unavailable",
                409,
                "Direct API credential is empty",
            ));
        }
        Ok(Self(Zeroizing::new(trimmed.to_string())))
    }

    pub(super) fn expose_for_header(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for DirectApiSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for DirectApiSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiTurnPin {
    pub binding_generation: i64,
    pub runtime: DirectApiRuntime,
    pub model: String,
    pub account_id: String,
    pub key_generation: i64,
    pub estop_epoch: i64,
    pub rate_revision: i64,
}

#[derive(Clone)]
pub struct DirectApiCallContext {
    pub bot_id: String,
    pub turn_id: String,
    pub call_index: u32,
    pub runtime: DirectApiRuntime,
    pub model: String,
    pub account_id: String,
    pub actor: String,
    pub thread_id: Option<String>,
    pub project_id: Option<String>,
    pub initiator_kind: UsageInitiatorKind,
    pub turn_pin: Option<DirectApiTurnPin>,
}

impl fmt::Debug for DirectApiCallContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectApiCallContext")
            .field("bot_id", &self.bot_id)
            .field("turn_id", &self.turn_id)
            .field("call_index", &self.call_index)
            .field("runtime", &self.runtime)
            .field("account_id", &self.account_id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DirectApiToolDef {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DirectApiToolCall {
    pub id: String,
    pub wire_id: Option<String>,
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DirectApiToolResult {
    pub call_id: String,
    pub wire_id: Option<String>,
    pub name: String,
    pub content: String,
}

#[derive(Clone, PartialEq, Eq)]
pub enum DirectApiMessage {
    UserText(String),
    Assistant {
        text: String,
        tool_calls: Vec<DirectApiToolCall>,
        provider_payload: Option<Value>,
    },
    ToolResults(Vec<DirectApiToolResult>),
}

#[derive(Clone)]
pub struct DirectApiRequest {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<DirectApiMessage>,
    pub tools: Vec<DirectApiToolDef>,
    pub max_output_tokens: u32,
    pub max_input_tokens: Option<i64>,
}

impl fmt::Debug for DirectApiRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectApiRequest")
            .field("model", &self.model)
            .field("messages_len", &self.messages.len())
            .field("tools_len", &self.tools.len())
            .field("max_output_tokens", &self.max_output_tokens)
            .field("content", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectApiStopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
    Incomplete,
    Safety,
    Other,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DirectApiResponse {
    pub text: String,
    pub tool_calls: Vec<DirectApiToolCall>,
    pub stop_reason: DirectApiStopReason,
    pub stop_reason_detail: Option<String>,
    pub usage: DirectApiTokenUsage,
    pub provider_payload: Option<Value>,
}

impl fmt::Debug for DirectApiResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectApiResponse")
            .field("stop_reason", &self.stop_reason)
            .field("tool_calls_len", &self.tool_calls.len())
            .field("usage", &self.usage)
            .field("content", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiError {
    code: &'static str,
    http_status: u16,
    message: String,
}

pub trait DirectApiErrorDetails {
    fn code(&self) -> &'static str;
    fn http_status(&self) -> u16;
    fn message(&self) -> &str;
}

impl DirectApiErrorDetails for DirectApiError {
    fn code(&self) -> &'static str {
        self.code
    }

    fn http_status(&self) -> u16 {
        self.http_status
    }

    fn message(&self) -> &str {
        &self.message
    }
}

impl DirectApiError {
    pub(crate) fn new(code: &'static str, http_status: u16, message: impl Into<String>) -> Self {
        Self {
            code,
            http_status,
            message: message.into(),
        }
    }

    pub(crate) fn from_db(err: af_desk_db::DbError) -> Self {
        match err {
            af_desk_db::DbError::InvalidInput {
                code: af_desk_db::DIRECT_API_PRICING_UNAVAILABLE,
                message,
            } => Self::new(af_desk_db::DIRECT_API_PRICING_UNAVAILABLE, 503, message),
            af_desk_db::DbError::InvalidInput { code, message } => Self::new(code, 400, message),
            af_desk_db::DbError::Forbidden { code, message } => Self::new(code, 403, message),
            af_desk_db::DbError::ForbiddenForBot { code, message, .. } => {
                Self::new(code, 403, message)
            }
            af_desk_db::DbError::NotFound { code, message } => Self::new(code, 404, message),
            af_desk_db::DbError::Conflict { code, message } => Self::new(code, 409, message),
            _ => Self::new(
                "direct_api_ledger_error",
                500,
                "Direct API ledger operation failed",
            ),
        }
    }

    pub(crate) fn invalid_model(message: impl Into<String>) -> Self {
        Self::new("direct_model_required", 400, message)
    }

    pub(crate) fn invalid_request(message: impl Into<String>) -> Self {
        Self::new("direct_api_invalid_request", 400, message)
    }

    pub(crate) fn invalid_response(message: impl Into<String>) -> Self {
        Self::new("direct_api_invalid_response", 502, message)
    }

    pub(crate) fn redirect_forbidden() -> Self {
        Self::new(
            "direct_api_redirect_forbidden",
            502,
            "Direct API redirects are forbidden",
        )
    }

    pub(crate) fn provider_http_status(status: u16) -> Self {
        let (code, desk_status) = match status {
            401 | 403 => ("direct_api_auth_failed", 502),
            429 => ("direct_api_rate_limited", 429),
            300..=399 => ("direct_api_redirect_forbidden", 502),
            _ => ("direct_api_provider_error", 502),
        };
        Self::new(
            code,
            desk_status,
            format!("Direct API upstream request failed with status {status}"),
        )
    }

    pub(crate) fn transport_failed(label: &'static str) -> Self {
        Self::new("direct_api_transport_error", 502, label)
    }
}

impl fmt::Display for DirectApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for DirectApiError {}

#[derive(Debug)]
pub enum DirectApiCallOutcome {
    Executed {
        response: DirectApiResponse,
        turn_pin: DirectApiTurnPin,
    },
    Replayed(Box<DirectApiCallRecord>),
    OverrunLocked(DirectApiCallRecord),
}
