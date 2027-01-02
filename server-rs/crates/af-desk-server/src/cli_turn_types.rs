use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::{ThreadTotal, TokenCells};
use serde_json::Value;

pub use crate::turn_files::FileEvidence;

const DEFAULT_TURN_TIMEOUT_SECS: u64 = 3600;
const DEFAULT_PGID_REAP_GRACE: Duration = Duration::from_secs(2);

/// Structural tool-access tier enforced via provider CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolProfile {
    NoTools,
    ReadOnlyExplorer,
    #[default]
    WriteWorker,
}

/// Explicit per-turn permission policy enforced across provider CLIs and AGY ACP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnPermissionPolicy {
    ReadOnly,
    UnattendedReject,
    BotWorkspaceWrite,
    Supervised,
    #[default]
    WorkspaceAutoEdit,
    FullBypass,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CliRateLimitWindow {
    pub window_id: String,
    pub status: String,
    pub used_percent: Option<f64>,
    pub resets_at: Option<String>,
    pub window_minutes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliCacheMetrics {
    pub api_request_count: Option<i64>,
    pub last_context_tokens: Option<i64>,
    pub peak_context_tokens: Option<i64>,
    pub cache_write_5m_tokens: Option<i64>,
    pub cache_write_1h_tokens: Option<i64>,
    pub compact_boundary_seen: bool,
    pub(crate) seen_message_ids: HashSet<String>,
    pub(crate) assistant_message_usage: std::collections::HashMap<String, [i64; 5]>,
    pub(crate) active_stream_message_ids: std::collections::HashMap<Option<String>, String>,
    pub(crate) counted_result_usage: Option<TokenCells>,
    pub(crate) stream_usage: StreamUsage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamSpeaker {
    Leader,
    Teammate,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct StreamUsage {
    messages: std::collections::HashMap<String, TokenCells>,
    leader: TokenCells,
    since_last_result: TokenCells,
}

impl StreamUsage {
    pub fn count(&mut self, speaker: StreamSpeaker, message_id: Option<&str>, cells: TokenCells) {
        let grown = match message_id {
            Some(id) => {
                let seen = self.messages.entry(id.to_string()).or_default();
                let before = std::mem::replace(seen, seen.max_each(cells));
                seen.minus(before)
            }
            None => cells,
        };
        self.since_last_result = self.since_last_result.plus(grown);
        if speaker == StreamSpeaker::Leader {
            self.leader = self.leader.plus(grown);
        }
    }

    pub fn close_result(&mut self) {
        self.since_last_result = TokenCells::default();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TeamCells {
    #[default]
    NoTeam,
    Added(TokenCells),
    Threads(Vec<ThreadTotal>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCostTotal {
    pub session_id: String,
    pub span: SessionCostSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionCostSpan {
    SingleTurn,
    NewSession,
    ResumedSession,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CliUsageSnapshot {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub reported_cost_usd: Option<f64>,
    pub model: Option<String>,
    pub rate_limits: Vec<CliRateLimitWindow>,
    pub is_cumulative: bool,
    pub codex_thread_id: Option<String>,
    pub acp_session_id: Option<String>,
    pub acp_is_resumed: bool,
    pub session_cost_total: Option<SessionCostTotal>,
    pub usage_observed: bool,
    pub cache_metrics: Option<Box<CliCacheMetrics>>,
    pub team: TeamCells,
    pub precision: UsagePrecision,
    pub report: UsageReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageReport {
    #[default]
    SoFar,
    Final,
}

impl CliUsageSnapshot {
    pub fn cut_off(mut self) -> Self {
        self.report = UsageReport::SoFar;
        self
    }

    pub fn cells(&self) -> TokenCells {
        TokenCells {
            input_tokens: self.input_tokens.max(0),
            output_tokens: self.output_tokens.max(0),
            cache_read_tokens: self.cache_read_tokens.max(0),
            cache_write_tokens: self.cache_write_tokens.max(0),
            cache_write_1h_tokens: self.cache_write_1h_tokens().unwrap_or(0).max(0),
            reasoning_tokens: self.reasoning_tokens.max(0),
        }
    }

    pub fn set_cells(&mut self, cells: TokenCells) {
        self.input_tokens = cells.input_tokens;
        self.output_tokens = cells.output_tokens;
        self.cache_read_tokens = cells.cache_read_tokens;
        self.cache_write_tokens = cells.cache_write_tokens;
        self.reasoning_tokens = cells.reasoning_tokens;
        if let Some(metrics) = self.cache_metrics.as_deref_mut()
            && metrics.cache_write_1h_tokens.is_some()
        {
            metrics.cache_write_1h_tokens = Some(cells.cache_write_1h_tokens);
            metrics.cache_write_5m_tokens =
                Some((cells.cache_write_tokens - cells.cache_write_1h_tokens).max(0));
        }
        self.usage_observed = true;
    }

    pub fn cells_with_team(&self) -> TokenCells {
        match &self.team {
            TeamCells::NoTeam => self.cells(),
            TeamCells::Added(team) => self.cells().plus(*team),
            TeamCells::Threads(threads) => threads
                .iter()
                .fold(self.cells(), |sum, thread| sum.plus(thread.total)),
        }
    }

    pub(crate) fn cells_seen_in_stream(&self) -> TokenCells {
        let metrics = self.cache_metrics.as_deref();
        match metrics.filter(|metrics| metrics.counted_result_usage.is_some()) {
            Some(metrics) => self.cells().plus(metrics.stream_usage.since_last_result),
            None => self.cells(),
        }
    }

    pub(crate) fn leader_cells_in_stream(&self) -> TokenCells {
        self.cache_metrics
            .as_deref()
            .map_or_else(TokenCells::default, |metrics| metrics.stream_usage.leader)
    }

    pub fn cache_metrics_mut(&mut self) -> &mut CliCacheMetrics {
        self.cache_metrics
            .get_or_insert_with(|| Box::new(CliCacheMetrics::default()))
    }

    pub fn api_request_count(&self) -> Option<i64> {
        self.cache_metrics
            .as_deref()
            .and_then(|m| m.api_request_count)
    }

    pub fn last_context_tokens(&self) -> Option<i64> {
        self.cache_metrics
            .as_deref()
            .and_then(|m| m.last_context_tokens)
    }

    pub fn peak_context_tokens(&self) -> Option<i64> {
        self.cache_metrics
            .as_deref()
            .and_then(|m| m.peak_context_tokens)
    }

    pub fn cache_write_5m_tokens(&self) -> Option<i64> {
        self.cache_metrics
            .as_deref()
            .and_then(|m| m.cache_write_5m_tokens)
    }

    pub fn cache_write_1h_tokens(&self) -> Option<i64> {
        self.cache_metrics
            .as_deref()
            .and_then(|m| m.cache_write_1h_tokens)
    }

    pub fn compact_boundary_seen(&self) -> bool {
        self.cache_metrics
            .as_deref()
            .is_some_and(|m| m.compact_boundary_seen)
    }

    pub fn has_tokens(&self) -> bool {
        self.input_tokens > 0
            || self.output_tokens > 0
            || self.cache_read_tokens > 0
            || self.cache_write_tokens > 0
            || self.reasoning_tokens > 0
    }

    pub fn has_usage(&self) -> bool {
        self.has_tokens() || self.reported_cost_usd.is_some() || self.usage_observed
    }
}

/// Parsed assistant text, optional resume token, and structured tool/skill activity extracted from provider CLI stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCliOutput {
    pub text: String,
    pub resume_token: Option<String>,
    pub tool_events: Vec<Value>,
}

#[derive(Debug)]
pub struct CliTurnError {
    pub code: &'static str,
    pub message: String,
    pub resets_at: Option<String>,
    pub usage: Option<Box<CliUsageSnapshot>>,
}

impl CliTurnError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            resets_at: None,
            usage: None,
        }
    }

    pub(crate) fn with_reset_hint(mut self, resets_at: Option<String>) -> Self {
        if self.code == "usage_limit_reached" {
            self.resets_at = resets_at.or(self.resets_at);
        }
        self
    }
}

pub fn turn_timeout_duration() -> Duration {
    let secs = std::env::var("AFDESK_TURN_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(DEFAULT_TURN_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

pub fn pgid_reap_grace_duration() -> Duration {
    let millis = std::env::var("AFDESK_PGID_REAP_GRACE_MS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&ms| ms > 0);
    millis.map_or(DEFAULT_PGID_REAP_GRACE, Duration::from_millis)
}

pub type UsageSnapshotSink = Arc<std::sync::Mutex<Option<CliUsageSnapshot>>>;
pub type FileEvidenceSink = Arc<std::sync::Mutex<FileEvidence>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsagePrecision {
    #[default]
    Exact,
    Approximate,
}

impl UsagePrecision {
    pub const fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Exact, Self::Exact) => Self::Exact,
            _ => Self::Approximate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamResults {
    Collected,
    Missing(UsagePrecision),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnReply {
    Answered,
    Blank,
    DeniedByUser,
    NoTeammates,
}

impl TurnReply {
    pub const fn blank_when(blank: bool) -> Self {
        if blank { Self::Blank } else { Self::Answered }
    }

    pub fn failure(self, text: &str) -> Option<CliTurnError> {
        self.failure_with_tool_result(text, false)
    }

    pub fn failure_with_tool_result(
        self,
        text: &str,
        has_tool_result: bool,
    ) -> Option<CliTurnError> {
        match self {
            Self::DeniedByUser => Some(CliTurnError::new(
                "tool_denied",
                "명령이 거절되어 멈췄어요.",
            )),
            Self::NoTeammates => Some(CliTurnError::new(
                "team_without_members",
                "팀원 없이 끝났어요.",
            )),
            Self::Answered if !text.trim().is_empty() => None,
            Self::Answered | Self::Blank if has_tool_result => None,
            Self::Answered | Self::Blank => Some(CliTurnError::new(
                "empty_cli_response",
                "모델이 답변을 반환하지 않았습니다.",
            )),
        }
    }
}

pub struct ProviderCliOutput {
    pub parsed: ParsedCliOutput,
    pub reply: TurnReply,
    pub usage: Option<CliUsageSnapshot>,
    pub routing_call: Option<Box<crate::agy_routing::RoutingCall>>,
    pub observed_account_identity: Option<crate::agy_account::AgyAccountIdentity>,
    pub team_results: TeamResults,
}

/// Signal emitted during provider CLI streaming to distinguish phase starts, stdout activity, and alive heartbeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliProgressSignal {
    pub heartbeat: bool,
    pub has_output: bool,
}

impl CliProgressSignal {
    pub const PHASE_START: Self = Self {
        heartbeat: false,
        has_output: false,
    };
}
