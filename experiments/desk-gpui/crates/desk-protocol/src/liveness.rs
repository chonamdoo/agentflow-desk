//! Non-coding bot stream liveness monitoring, broken-stream detection,
//! and bounded single-attempt recovery policy.

use serde::{Deserialize, Serialize};

/// Silence threshold in milliseconds before the first liveness probe is emitted.
pub const QUIET_RUN_MS: u64 = 45_000;

/// Interval in milliseconds between consecutive unanswered liveness probes.
pub const PROBE_INTERVAL_MS: u64 = 10_000;

/// Maximum number of unanswered liveness probes before requesting a resync.
pub const UNANSWERED_TRIES: u32 = 3;

/// Maximum automatic recovery attempts allowed for non-coding bots before escalating to `NEEDS_YOU`.
pub const NON_CODING_MAX_RECOVERY_ATTEMPTS: u32 = 1;

/// Execution ownership boundary separating non-coding bot runs from `af`-owned coding runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotWorkloadScope {
    NonCodingBot,
    AfCodingRun,
}

impl BotWorkloadScope {
    /// Classifies a bot workload from its canonical role and `af_run` ownership flag.
    pub fn classify(role: &str, has_af_run: bool) -> Self {
        if has_af_run || role.trim().eq_ignore_ascii_case("coding") {
            Self::AfCodingRun
        } else {
            Self::NonCodingBot
        }
    }
}

/// Step-wise action returned by [`QuietRunWatcher::tick`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietRunAction {
    Inactive,
    Healthy {
        silent_ms: u64,
    },
    Probe {
        attempt: u32,
        max_attempts: u32,
        silent_ms: u64,
    },
    AwaitingProbe {
        probes_sent: u32,
        max_attempts: u32,
        silent_ms: u64,
    },
    TimedOutNeedsResync {
        silent_ms: u64,
        unanswered_probes: u32,
    },
}

/// Tracks stream silence for an active run, emits bounded liveness probes after [`QUIET_RUN_MS`],
/// and resets cleanly on activity or OS/app wake.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuietRunWatcher {
    active: bool,
    last_activity_ms: u64,
    last_probe_ms: Option<u64>,
    probes_sent: u32,
    timed_out: bool,
    broken_stream: bool,
}

impl QuietRunWatcher {
    /// Creates an inactive watcher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an active watcher anchored at `now_ms`.
    pub fn started_at(now_ms: u64) -> Self {
        Self {
            active: true,
            last_activity_ms: now_ms,
            last_probe_ms: None,
            probes_sent: 0,
            timed_out: false,
            broken_stream: false,
        }
    }

    /// Starts watching an active run if it is not already active.
    pub fn start(&mut self, now_ms: u64) {
        if self.active {
            return;
        }
        self.active = true;
        self.last_activity_ms = now_ms;
        self.last_probe_ms = None;
        self.probes_sent = 0;
        self.timed_out = false;
        self.broken_stream = false;
    }

    /// Stops watching when the run completes, pauses, or stops.
    pub fn stop(&mut self) {
        self.active = false;
        self.last_probe_ms = None;
        self.probes_sent = 0;
        self.timed_out = false;
        self.broken_stream = false;
    }

    /// Records stream or run progress, resetting silence and probe counters.
    pub fn on_activity(&mut self, now_ms: u64) {
        self.active = true;
        self.last_activity_ms = now_ms;
        self.last_probe_ms = None;
        self.probes_sent = 0;
        self.timed_out = false;
        self.broken_stream = false;
    }

    /// Resets silence and probe state after system sleep or app foreground wake.
    pub fn on_wake(&mut self, now_ms: u64) {
        if !self.active {
            return;
        }
        self.last_activity_ms = now_ms;
        self.last_probe_ms = None;
        self.probes_sent = 0;
        self.timed_out = false;
    }

    /// Marks that an active stream reported a broken-stream transport/ordering error.
    pub fn mark_broken_stream(&mut self) {
        if self.active {
            self.broken_stream = true;
        }
    }

    /// Returns `true` while a run is actively watched.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Returns the number of probes emitted in the current silent window.
    pub fn probes_sent(&self) -> u32 {
        self.probes_sent
    }

    /// Returns `true` when all [`UNANSWERED_TRIES`] probes went unanswered.
    pub fn is_timed_out(&self) -> bool {
        self.timed_out
    }

    /// Returns `true` when a broken stream was flagged on the active run.
    pub fn has_broken_stream(&self) -> bool {
        self.broken_stream
    }

    /// Returns elapsed silence in milliseconds at `now_ms`, or `0` if inactive.
    pub fn silent_duration_ms(&self, now_ms: u64) -> u64 {
        if !self.active {
            return 0;
        }
        now_ms.saturating_sub(self.last_activity_ms)
    }

    /// Evaluates elapsed silence at `now_ms` and advances probe state if due.
    pub fn tick(&mut self, now_ms: u64) -> QuietRunAction {
        if !self.active {
            return QuietRunAction::Inactive;
        }
        let silent_ms = now_ms.saturating_sub(self.last_activity_ms);
        if self.timed_out {
            return QuietRunAction::TimedOutNeedsResync {
                silent_ms,
                unanswered_probes: self.probes_sent,
            };
        }
        if silent_ms < QUIET_RUN_MS {
            return QuietRunAction::Healthy { silent_ms };
        }
        if self.probes_sent == 0 {
            self.probes_sent = 1;
            self.last_probe_ms = Some(now_ms);
            return QuietRunAction::Probe {
                attempt: 1,
                max_attempts: UNANSWERED_TRIES,
                silent_ms,
            };
        }
        let since_probe =
            now_ms.saturating_sub(self.last_probe_ms.unwrap_or(self.last_activity_ms));
        if since_probe < PROBE_INTERVAL_MS {
            return QuietRunAction::AwaitingProbe {
                probes_sent: self.probes_sent,
                max_attempts: UNANSWERED_TRIES,
                silent_ms,
            };
        }
        if self.probes_sent < UNANSWERED_TRIES {
            self.probes_sent += 1;
            self.last_probe_ms = Some(now_ms);
            return QuietRunAction::Probe {
                attempt: self.probes_sent,
                max_attempts: UNANSWERED_TRIES,
                silent_ms,
            };
        }
        self.timed_out = true;
        QuietRunAction::TimedOutNeedsResync {
            silent_ms,
            unanswered_probes: self.probes_sent,
        }
    }
}

/// Classification of detected broken-stream errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokenStreamKind {
    OutOfOrderChunk,
    MissingToolResults,
    PrematureClose,
    MalformedEventStream,
}

const OUT_OF_ORDER_PATTERNS: [&str; 9] = [
    "out of order",
    "out-of-order",
    "sequence gap",
    "seq gap",
    "before run_started",
    "cannot send",
    "not started",
    "without start",
    "unexpected event",
];

const MISSING_TOOL_RESULTS_PATTERNS: [&str; 3] = [
    "ai_missingtoolresultserror",
    "missing tool result",
    "missing tool_result",
];

const PREMATURE_CLOSE_PATTERNS: [&str; 6] = [
    "unexpected eof",
    "stream closed",
    "premature close",
    "incomplete stream",
    "broken stream",
    "connection reset",
];

const MALFORMED_STREAM_PATTERNS: [&str; 4] = [
    "malformed sse",
    "sse parse",
    "invalid chunk",
    "unterminated stream",
];

/// Classifies a stream or runtime error string as a broken stream when resync/repair applies.
pub fn classify_broken_stream(error: &str) -> Option<BrokenStreamKind> {
    let lower = error.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if MISSING_TOOL_RESULTS_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
    {
        return Some(BrokenStreamKind::MissingToolResults);
    }
    if OUT_OF_ORDER_PATTERNS.iter().any(|pat| lower.contains(pat)) {
        return Some(BrokenStreamKind::OutOfOrderChunk);
    }
    if PREMATURE_CLOSE_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
    {
        return Some(BrokenStreamKind::PrematureClose);
    }
    if MALFORMED_STREAM_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
    {
        return Some(BrokenStreamKind::MalformedEventStream);
    }
    None
}

/// Returns `true` when `error` matches an out-of-order, truncated, or broken stream failure.
pub fn is_broken_stream(error: &str) -> bool {
    classify_broken_stream(error).is_some()
}

/// Projected runtime liveness state for non-coding bots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionLiveness {
    Active,
    QuietProbing,
    Stalled,
    NeedsYou,
    Idle,
    Stopped,
}

impl SessionLiveness {
    /// Canonical Korean status badge label following ADR-0003 and ADR-0005.
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Active => "실행 중",
            Self::QuietProbing => "응답 확인 중",
            Self::Stalled => "동기화 필요",
            Self::NeedsYou => "확인 필요",
            Self::Idle => "대기",
            Self::Stopped => "멈춤",
        }
    }

    /// Calm Korean inline guidance message when attention or resync is helpful.
    pub fn calm_notice_ko(self) -> Option<&'static str> {
        match self {
            Self::QuietProbing => Some("응답이 잠시 조용해 상태를 확인하고 있습니다."),
            Self::Stalled => Some("응답 확인 시간이 지났습니다. 최신 상태를 다시 동기화해 주세요."),
            Self::NeedsYou => Some("자동 확인 후에도 응답이 없어 사람의 확인이 필요합니다."),
            Self::Active | Self::Idle | Self::Stopped => None,
        }
    }

    /// Returns `true` when the UI should offer or trigger a resync action.
    pub fn needs_resync(self) -> bool {
        matches!(self, Self::Stalled | Self::NeedsYou)
    }
}

/// Projects a non-coding bot's liveness state from its raw status, watcher, and recovery policy.
pub fn project_bot_liveness(
    scope: BotWorkloadScope,
    bot_state: &str,
    estop_active: bool,
    watcher: Option<&QuietRunWatcher>,
    recovery: Option<&RecoveryPolicy>,
) -> SessionLiveness {
    let normalized = bot_state.trim().to_ascii_lowercase();
    if estop_active || matches!(normalized.as_str(), "paused" | "estopped" | "archived") {
        return SessionLiveness::Stopped;
    }
    if matches!(
        normalized.as_str(),
        "waiting" | "needs_you" | "waiting_approval" | "waiting_human_wall"
    ) {
        return SessionLiveness::NeedsYou;
    }

    if scope == BotWorkloadScope::NonCodingBot && recovery.is_some_and(RecoveryPolicy::is_escalated)
    {
        return SessionLiveness::NeedsYou;
    }

    if let Some(w) = watcher
        && w.is_active()
    {
        if scope == BotWorkloadScope::NonCodingBot && (w.is_timed_out() || w.has_broken_stream()) {
            return SessionLiveness::Stalled;
        }
        if scope == BotWorkloadScope::NonCodingBot && w.probes_sent() > 0 {
            return SessionLiveness::QuietProbing;
        }
        return SessionLiveness::Active;
    }

    if matches!(
        normalized.as_str(),
        "running" | "working" | "thinking" | "browsing" | "delegating"
    ) {
        return SessionLiveness::Active;
    }

    SessionLiveness::Idle
}

/// Failure category evaluated by [`RecoveryPolicy`] for non-coding bots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryFailureKind {
    McpHandshakeTimeout,
    BrokenStream,
    QuietRunUnresponsive,
    ProviderTransient,
    RateLimitBackoff,
    PolicyBlocked,
    ApprovalDeclined,
}

impl RecoveryFailureKind {
    fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::McpHandshakeTimeout
                | Self::BrokenStream
                | Self::QuietRunUnresponsive
                | Self::ProviderTransient
                | Self::RateLimitBackoff
        )
    }
}

/// Reason a non-coding bot run escalated to `NEEDS_YOU`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryEscalationReason {
    AttemptsExhausted,
    NonRetryableFailure,
}

/// Outcome returned by [`RecoveryPolicy`] for a failure event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RecoveryDecision {
    RetryOnce { attempt: u32, max_attempts: u32 },
    EscalateToNeedsYou { reason: RecoveryEscalationReason },
    DelegateToAfCore,
}

/// Bounded 1-attempt recovery policy strictly scoped to non-coding bots.
///
/// Coding runs are owned exclusively by `af` and always resolve to [`RecoveryDecision::DelegateToAfCore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryPolicy {
    pub max_attempts: u32,
    attempts_used: u32,
    escalated: bool,
}

impl Default for RecoveryPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl RecoveryPolicy {
    /// Creates a non-coding bot recovery policy with `max_attempts = 1`.
    pub fn new() -> Self {
        Self {
            max_attempts: NON_CODING_MAX_RECOVERY_ATTEMPTS,
            attempts_used: 0,
            escalated: false,
        }
    }

    /// Returns how many automatic recovery attempts have been consumed.
    pub fn attempts_used(&self) -> u32 {
        self.attempts_used
    }

    /// Returns `true` once recovery has escalated to `NEEDS_YOU`.
    pub fn is_escalated(&self) -> bool {
        self.escalated
    }

    /// Resets attempt accounting after a non-coding bot run completes or recovers cleanly.
    pub fn reset(&mut self) {
        self.attempts_used = 0;
        self.escalated = false;
    }

    /// Evaluates the next decision without mutating policy counters.
    pub fn evaluate(
        &self,
        scope: BotWorkloadScope,
        failure: RecoveryFailureKind,
    ) -> RecoveryDecision {
        if scope == BotWorkloadScope::AfCodingRun {
            return RecoveryDecision::DelegateToAfCore;
        }
        if !failure.is_retryable() {
            return RecoveryDecision::EscalateToNeedsYou {
                reason: RecoveryEscalationReason::NonRetryableFailure,
            };
        }
        let capped_max = self.max_attempts.min(NON_CODING_MAX_RECOVERY_ATTEMPTS);
        if self.escalated || self.attempts_used >= capped_max {
            return RecoveryDecision::EscalateToNeedsYou {
                reason: RecoveryEscalationReason::AttemptsExhausted,
            };
        }
        RecoveryDecision::RetryOnce {
            attempt: self.attempts_used + 1,
            max_attempts: capped_max,
        }
    }

    /// Records a failure and advances attempt accounting, escalating to `NEEDS_YOU` after 1 attempt.
    pub fn record_failure(
        &mut self,
        scope: BotWorkloadScope,
        failure: RecoveryFailureKind,
    ) -> RecoveryDecision {
        let decision = self.evaluate(scope, failure);
        match decision {
            RecoveryDecision::RetryOnce { .. } => {
                self.attempts_used = self.attempts_used.saturating_add(1);
            }
            RecoveryDecision::EscalateToNeedsYou { .. } => {
                self.escalated = true;
            }
            RecoveryDecision::DelegateToAfCore => {}
        }
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_run_watcher_probes_after_45s_and_escalates_after_3_unanswered_tries() {
        assert_eq!(QUIET_RUN_MS, 45_000);
        assert_eq!(PROBE_INTERVAL_MS, 10_000);
        assert_eq!(UNANSWERED_TRIES, 3);

        let mut watcher = QuietRunWatcher::started_at(1_000);
        assert_eq!(
            watcher.tick(45_999),
            QuietRunAction::Healthy { silent_ms: 44_999 }
        );
        assert_eq!(
            watcher.tick(46_000),
            QuietRunAction::Probe {
                attempt: 1,
                max_attempts: 3,
                silent_ms: 45_000
            }
        );
        assert_eq!(
            watcher.tick(55_999),
            QuietRunAction::AwaitingProbe {
                probes_sent: 1,
                max_attempts: 3,
                silent_ms: 54_999
            }
        );
        assert_eq!(
            watcher.tick(56_000),
            QuietRunAction::Probe {
                attempt: 2,
                max_attempts: 3,
                silent_ms: 55_000
            }
        );
        assert_eq!(
            watcher.tick(66_000),
            QuietRunAction::Probe {
                attempt: 3,
                max_attempts: 3,
                silent_ms: 65_000
            }
        );
        assert_eq!(
            watcher.tick(75_999),
            QuietRunAction::AwaitingProbe {
                probes_sent: 3,
                max_attempts: 3,
                silent_ms: 74_999
            }
        );
        assert_eq!(
            watcher.tick(76_000),
            QuietRunAction::TimedOutNeedsResync {
                silent_ms: 75_000,
                unanswered_probes: 3
            }
        );
        assert!(watcher.is_timed_out());
    }

    #[test]
    fn on_wake_and_on_activity_reset_silence_and_probes_without_false_timeout() {
        let mut watcher = QuietRunWatcher::started_at(0);
        assert!(matches!(
            watcher.tick(45_000),
            QuietRunAction::Probe { attempt: 1, .. }
        ));
        assert!(matches!(
            watcher.tick(55_000),
            QuietRunAction::Probe { attempt: 2, .. }
        ));

        watcher.on_wake(120_000);
        assert_eq!(watcher.probes_sent(), 0);
        assert!(!watcher.is_timed_out());
        assert_eq!(
            watcher.tick(125_000),
            QuietRunAction::Healthy { silent_ms: 5_000 }
        );

        assert!(matches!(
            watcher.tick(165_000),
            QuietRunAction::Probe { attempt: 1, .. }
        ));
        watcher.on_activity(166_000);
        assert_eq!(watcher.probes_sent(), 0);
        assert_eq!(
            watcher.tick(180_000),
            QuietRunAction::Healthy { silent_ms: 14_000 }
        );

        watcher.stop();
        assert!(!watcher.is_active());
        assert_eq!(watcher.tick(250_000), QuietRunAction::Inactive);

        let mut inactive = QuietRunWatcher::new();
        inactive.on_wake(10_000);
        assert!(!inactive.is_active());
    }

    #[test]
    fn detects_broken_stream_patterns_without_false_positives() {
        assert_eq!(
            classify_broken_stream("Cannot send TEXT_MESSAGE_CONTENT before TEXT_MESSAGE_START"),
            Some(BrokenStreamKind::OutOfOrderChunk)
        );
        assert_eq!(
            classify_broken_stream("AG-UI stream chunk out of order: sequence gap detected"),
            Some(BrokenStreamKind::OutOfOrderChunk)
        );
        assert_eq!(
            classify_broken_stream("AI_MissingToolResultsError: missing tool result for call_1"),
            Some(BrokenStreamKind::MissingToolResults)
        );
        assert_eq!(
            classify_broken_stream("Unexpected EOF while reading SSE stream"),
            Some(BrokenStreamKind::PrematureClose)
        );
        assert_eq!(
            classify_broken_stream("Malformed SSE frame in bot stream"),
            Some(BrokenStreamKind::MalformedEventStream)
        );
        assert!(is_broken_stream("stream closed prematurely"));

        assert!(!is_broken_stream(""));
        assert!(!is_broken_stream("401 Unauthorized: invalid token"));
        assert!(!is_broken_stream("429 Rate limit exceeded"));
        assert!(!is_broken_stream("Permission denied for mail.send"));
    }

    #[test]
    fn recovery_policy_allows_at_most_one_attempt_for_non_coding_bots_and_never_touches_af() {
        let mut policy = RecoveryPolicy::new();
        assert_eq!(policy.max_attempts, 1);

        assert_eq!(
            policy.record_failure(
                BotWorkloadScope::NonCodingBot,
                RecoveryFailureKind::McpHandshakeTimeout
            ),
            RecoveryDecision::RetryOnce {
                attempt: 1,
                max_attempts: 1
            }
        );
        assert_eq!(policy.attempts_used(), 1);
        assert!(!policy.is_escalated());

        assert_eq!(
            policy.record_failure(
                BotWorkloadScope::NonCodingBot,
                RecoveryFailureKind::McpHandshakeTimeout
            ),
            RecoveryDecision::EscalateToNeedsYou {
                reason: RecoveryEscalationReason::AttemptsExhausted
            }
        );
        assert!(policy.is_escalated());

        policy.reset();
        assert_eq!(
            policy.record_failure(
                BotWorkloadScope::NonCodingBot,
                RecoveryFailureKind::ApprovalDeclined
            ),
            RecoveryDecision::EscalateToNeedsYou {
                reason: RecoveryEscalationReason::NonRetryableFailure
            }
        );
        assert_eq!(policy.attempts_used(), 0);
        assert!(policy.is_escalated());

        let mut coding_policy = RecoveryPolicy::new();
        assert_eq!(
            coding_policy.record_failure(
                BotWorkloadScope::AfCodingRun,
                RecoveryFailureKind::BrokenStream
            ),
            RecoveryDecision::DelegateToAfCore
        );
        assert_eq!(coding_policy.attempts_used(), 0);
        assert!(!coding_policy.is_escalated());
        assert_eq!(
            BotWorkloadScope::classify("coding", false),
            BotWorkloadScope::AfCodingRun
        );
        assert_eq!(
            BotWorkloadScope::classify("ops_incident", true),
            BotWorkloadScope::AfCodingRun
        );
        assert_eq!(
            BotWorkloadScope::classify("ops_incident", false),
            BotWorkloadScope::NonCodingBot
        );
    }

    #[test]
    fn projects_session_liveness_with_calm_korean_copy() {
        let mut watcher = QuietRunWatcher::started_at(0);
        assert_eq!(
            project_bot_liveness(
                BotWorkloadScope::NonCodingBot,
                "active",
                false,
                Some(&watcher),
                None
            ),
            SessionLiveness::Active
        );

        watcher.tick(45_000);
        let probing = project_bot_liveness(
            BotWorkloadScope::NonCodingBot,
            "running",
            false,
            Some(&watcher),
            None,
        );
        assert_eq!(probing, SessionLiveness::QuietProbing);
        assert_eq!(probing.label_ko(), "응답 확인 중");
        assert!(probing.calm_notice_ko().is_some());

        watcher.tick(55_000);
        watcher.tick(65_000);
        watcher.tick(75_000);
        let stalled = project_bot_liveness(
            BotWorkloadScope::NonCodingBot,
            "running",
            false,
            Some(&watcher),
            None,
        );
        assert_eq!(stalled, SessionLiveness::Stalled);
        assert!(stalled.needs_resync());

        let mut policy = RecoveryPolicy::new();
        policy.record_failure(
            BotWorkloadScope::NonCodingBot,
            RecoveryFailureKind::QuietRunUnresponsive,
        );
        policy.record_failure(
            BotWorkloadScope::NonCodingBot,
            RecoveryFailureKind::QuietRunUnresponsive,
        );
        assert_eq!(
            project_bot_liveness(
                BotWorkloadScope::NonCodingBot,
                "active",
                false,
                Some(&watcher),
                Some(&policy)
            ),
            SessionLiveness::NeedsYou
        );
        assert_eq!(
            project_bot_liveness(
                BotWorkloadScope::NonCodingBot,
                "running",
                true,
                Some(&watcher),
                Some(&policy)
            ),
            SessionLiveness::Stopped
        );
        assert_eq!(
            project_bot_liveness(
                BotWorkloadScope::AfCodingRun,
                "running",
                false,
                Some(&watcher),
                Some(&policy)
            ),
            SessionLiveness::Active
        );
    }
}
