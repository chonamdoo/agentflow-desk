use std::time::Duration;

use super::SupportedProvider;

const UNVERIFIED_LIMIT: Duration = Duration::from_secs(60);
const MAX_RETURN_MARGIN: Duration = Duration::from_secs(15);
const RETURN_MARGIN_DIVISOR: u32 = 12;

pub const LONG_SESSION_MCP_CALL_LIMIT: Duration = Duration::from_secs(630);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpCallDeadline {
    Configured(Duration),
    Fixed(Duration),
    Idle(Duration),
    Unverified,
}

impl McpCallDeadline {
    pub fn silent_wait_budget(self) -> Duration {
        let limit = match self {
            Self::Configured(limit) | Self::Fixed(limit) | Self::Idle(limit) => limit,
            Self::Unverified => UNVERIFIED_LIMIT,
        };
        limit.saturating_sub((limit / RETURN_MARGIN_DIVISOR).min(MAX_RETURN_MARGIN))
    }

    pub const fn configured_limit(self) -> Option<Duration> {
        match self {
            Self::Configured(limit) => Some(limit),
            Self::Fixed(_) | Self::Idle(_) | Self::Unverified => None,
        }
    }
}

pub fn active_mcp_call_deadline(provider: SupportedProvider) -> Option<McpCallDeadline> {
    (!crate::mcp_schema_compat::is_class_b_off()).then(|| provider.mcp_call_deadline())
}
