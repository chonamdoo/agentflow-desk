use std::future::Future;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallDeadlineFitting {
    Active,
    Off,
}

impl CallDeadlineFitting {
    pub fn from_env() -> Self {
        if crate::mcp_schema_compat::is_class_b_off() {
            Self::Off
        } else {
            Self::Active
        }
    }

    pub async fn resolve(
        self,
        provider: impl Future<Output = Option<SupportedProvider>>,
    ) -> Option<McpCallDeadline> {
        match self {
            Self::Active => Some(provider.await.map_or(
                McpCallDeadline::Unverified,
                SupportedProvider::mcp_call_deadline,
            )),
            Self::Off => None,
        }
    }
}

pub fn configured_mcp_call_limit(provider: SupportedProvider) -> Option<Duration> {
    match CallDeadlineFitting::from_env() {
        CallDeadlineFitting::Active => provider.mcp_call_deadline().configured_limit(),
        CallDeadlineFitting::Off => None,
    }
}
