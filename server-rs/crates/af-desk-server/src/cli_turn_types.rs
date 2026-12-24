use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::turn_files::FileEvidence;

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
}

impl CliUsageSnapshot {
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
pub(crate) struct CliTurnError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) resets_at: Option<String>,
    pub(crate) usage: Option<Box<CliUsageSnapshot>>,
}

impl CliTurnError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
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

pub(crate) fn turn_timeout_duration() -> Duration {
    let secs = std::env::var("AFDESK_TURN_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(DEFAULT_TURN_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

pub(crate) fn pgid_reap_grace_duration() -> Duration {
    let millis = std::env::var("AFDESK_PGID_REAP_GRACE_MS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&ms| ms > 0);
    millis.map_or(DEFAULT_PGID_REAP_GRACE, Duration::from_millis)
}

pub(crate) type UsageSnapshotSink = Arc<std::sync::Mutex<Option<CliUsageSnapshot>>>;
pub(crate) type FileEvidenceSink = Arc<std::sync::Mutex<FileEvidence>>;

pub(crate) struct ProviderCliOutput {
    pub(crate) parsed: ParsedCliOutput,
    pub(crate) machine_fallback: bool,
    pub(crate) usage: Option<CliUsageSnapshot>,
    pub(crate) routing_call: Option<Box<crate::agy_routing::RoutingCall>>,
}

/// Signal emitted during provider CLI streaming to distinguish phase starts, stdout activity, and alive heartbeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CliProgressSignal {
    pub(crate) heartbeat: bool,
    pub(crate) has_output: bool,
}

impl CliProgressSignal {
    pub(crate) const PHASE_START: Self = Self {
        heartbeat: false,
        has_output: false,
    };
}
