use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::sync::Semaphore;

/// Schema identifier for exception-first fleet triage pages.
pub const FLEET_TRIAGE_SCHEMA: &str = "afdesk.fleet-triage/1";

/// Strict serialized UTF-8 byte ceiling per fleet triage page (`<= 4,096 B`).
pub const TRIAGE_PAGE_MAX_BYTES: usize = 4_096;

/// Minimum serialized UTF-8 byte budget clamped so the standard envelope plus one truncated row fits for normal project/run IDs (extremely long IDs should use the default `TRIAGE_PAGE_MAX_BYTES = 4,096 B`).
pub const TRIAGE_PAGE_MIN_BYTES: usize = 256;

/// Secondary row count ceiling per fleet triage page (`max_rows = 20`).
pub const TRIAGE_PAGE_MAX_ROWS: usize = 20;

/// Strict UTF-8 byte ceiling for the constant-size Home `[Turn Context]` summary line.
pub const HOME_COUNTER_MAX_BYTES: usize = 256;

/// Minimum allowed bounded concurrency for per-project snapshot polling.
pub const MIN_POLL_CONCURRENCY: usize = 4;

/// Maximum allowed bounded concurrency for per-project snapshot polling.
pub const MAX_POLL_CONCURRENCY: usize = 8;

/// Default bounded concurrency for per-project snapshot polling.
pub const DEFAULT_POLL_CONCURRENCY: usize = 6;

/// Default independent per-project snapshot fetch timeout (`10s`).
pub const DEFAULT_PROJECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Default refresh interval for projects with active runs or exceptions (`5s`).
pub const DEFAULT_ACTIVE_INTERVAL: Duration = Duration::from_secs(5);

/// Initial exponential backoff interval for idle projects (`15s`).
pub const DEFAULT_IDLE_INITIAL_BACKOFF: Duration = Duration::from_secs(15);

/// Maximum exponential backoff interval for idle projects (`120s`).
pub const DEFAULT_IDLE_MAX_BACKOFF: Duration = Duration::from_secs(120);

/// Retry interval for degraded (`stale` / `lock_stuck`) projects.
pub const DEFAULT_DEGRADED_RETRY_INTERVAL: Duration = Duration::from_secs(10);

/// Clamps `input` to at most `max_bytes` on a valid UTF-8 character boundary without panicking.
pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

/// Truncates `input` to at most `max_bytes` UTF-8 bytes with a trailing `...` marker when truncated.
pub fn truncate_utf8_with_ellipsis(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    if max_bytes <= 3 {
        return truncate_utf8_bytes(input, max_bytes).to_string();
    }
    let prefix = truncate_utf8_bytes(input, max_bytes - 3);
    format!("{prefix}...")
}

/// Sync health of an individual project inside the hybrid N=50 fleet projector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSyncHealth {
    /// Snapshot was fetched cleanly within timeout.
    Healthy,
    /// Snapshot fetch timed out or failed; isolated to this project only.
    Stale,
    /// Repository lock was reported stuck; isolated to this project only.
    LockStuck,
}

impl ProjectSyncHealth {
    /// Returns true when the project is `Stale` or `LockStuck`.
    pub fn is_degraded(self) -> bool {
        matches!(self, Self::Stale | Self::LockStuck)
    }
}

/// How an active global hold may be lifted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HoldMode {
    /// E-STOP `pause` hold raised at `estop_epoch`; lifts without drain confirmation once a newer E-STOP epoch reports release.
    Pause { estop_epoch: u64 },
    /// `cancel` hold; lifts only through the drain-verified clear (`G5`).
    Cancel,
}

/// Class A global hold drain gate (`G5`), preserved even if all Class B modules are unshipped.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GlobalHoldGate {
    active_generation: Option<u64>,
    active_mode: Option<HoldMode>,
    last_generation: u64,
    #[serde(default)]
    last_estop_observed: Option<(u64, bool)>,
    drained_projects: BTreeSet<String>,
}

/// Errors returned when managing the Class A global hold drain gate (`G5`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HoldGateError {
    /// Attempted to record drain or clear hold when no global hold is active.
    #[error("global hold is not active")]
    HoldNotActive,
    /// Attempted to activate a non-monotonic hold generation.
    #[error("global hold generation {got} must be greater than last generation {last}")]
    NonMonotonicGeneration { last: u64, got: u64 },
    /// Drain confirmation or clear request targeted a stale or mismatched hold generation.
    #[error("global hold generation mismatch: active={expected}, got={got}")]
    GenerationMismatch { expected: u64, got: u64 },
    /// Attempted to clear a global hold against an empty authoritative project registry.
    #[error("cannot clear global hold with an empty authoritative project registry")]
    EmptyProjectRegistry,
    /// Attempted to mark or clear a degraded project while its repository lock/snapshot is stuck.
    #[error("project {project_id} is degraded ({health:?}) and cannot confirm drain")]
    DegradedProject {
        project_id: String,
        health: ProjectSyncHealth,
    },
    /// Attempted to clear a global hold before every registered project emitted `hold.drained`.
    #[error("cannot clear global hold before all projects are drained: {missing:?}")]
    UndrainedProjects { missing: Vec<String> },
    /// Attempted to lift a `cancel` hold through the `pause` release path.
    #[error("a cancel hold lifts only through the drain-verified clear")]
    CancelHoldNeedsDrain,
    /// Observed an E-STOP release whose epoch is not newer than the epoch that raised the active pause hold.
    #[error(
        "stale E-STOP release at epoch {observed}; the active pause hold was raised at epoch {hold_epoch}"
    )]
    StaleEstopRelease { hold_epoch: u64, observed: u64 },
}

impl GlobalHoldGate {
    /// Returns true while a global hold is active and admissions/attaches are blocked.
    pub fn is_active(&self) -> bool {
        self.active_generation.is_some()
    }

    /// Returns the active global hold generation if set.
    pub fn generation(&self) -> Option<u64> {
        self.active_generation
    }

    /// Returns how the active hold may be lifted, if a hold is active.
    pub fn mode(&self) -> Option<HoldMode> {
        self.active_mode
    }

    /// Returns the highest hold generation activated so far.
    pub fn last_generation(&self) -> u64 {
        self.last_generation
    }

    /// Records an observed `(active, estop_epoch)` E-STOP reading and returns `true` when it should be applied; stale epochs are ignored across both activations and releases, while an unchanged active epoch may re-apply once a `cancel` hold clears.
    pub fn note_estop_observation(&mut self, active: bool, estop_epoch: u64) -> bool {
        let (has_seen, seen_epoch, seen_active) = match self.last_estop_observed {
            Some((epoch, was_active)) => (true, epoch, was_active),
            None => (false, 0, false),
        };
        if crate::hold_gate_scalars::should_record_estop_observation(
            has_seen,
            seen_epoch,
            estop_epoch,
        ) {
            self.last_estop_observed = Some((estop_epoch, active));
        }
        crate::hold_gate_scalars::should_apply_estop_observation(
            has_seen,
            seen_epoch,
            seen_active,
            self.active_mode.is_some(),
            active,
            estop_epoch,
        )
    }

    /// Activates a strictly monotonic Class A global hold generation in `mode`, clearing prior drain records.
    pub fn activate(&mut self, generation: u64, mode: HoldMode) -> Result<(), HoldGateError> {
        if !crate::hold_gate_scalars::can_activate_generation(self.last_generation, generation) {
            return Err(HoldGateError::NonMonotonicGeneration {
                last: self.last_generation,
                got: generation,
            });
        }
        if let HoldMode::Pause { estop_epoch } = mode {
            let (has_seen, seen_epoch) = match self.last_estop_observed {
                Some((epoch, _)) => (true, epoch),
                None => (false, 0),
            };
            if crate::hold_gate_scalars::should_record_estop_observation(
                has_seen,
                seen_epoch,
                estop_epoch,
            ) {
                self.last_estop_observed = Some((estop_epoch, true));
            }
        }
        self.last_generation = generation;
        self.active_generation = Some(generation);
        self.active_mode = Some(mode);
        self.drained_projects.clear();
        Ok(())
    }

    /// Records `hold.drained` for `project_id` only when `generation` matches the active hold and the project is healthy.
    #[cfg(any(test, feature = "test-support"))]
    pub fn mark_project_drained(
        &mut self,
        generation: u64,
        project_id: impl Into<String>,
        health: ProjectSyncHealth,
    ) -> Result<(), HoldGateError> {
        let Some(active) = self.active_generation else {
            return Err(HoldGateError::HoldNotActive);
        };
        if active != generation {
            return Err(HoldGateError::GenerationMismatch {
                expected: active,
                got: generation,
            });
        }
        let pid = project_id.into();
        if health.is_degraded() {
            return Err(HoldGateError::DegradedProject {
                project_id: pid,
                health,
            });
        }
        self.drained_projects.insert(pid);
        Ok(())
    }

    /// Validates whether `generation` is active and every authoritative registered project is healthy and drained.
    pub fn verify_all_drained(
        &self,
        generation: u64,
        authoritative_projects: &BTreeMap<String, ProjectSyncHealth>,
    ) -> Result<(), HoldGateError> {
        let Some(active) = self.active_generation else {
            return Err(HoldGateError::HoldNotActive);
        };
        if active != generation {
            return Err(HoldGateError::GenerationMismatch {
                expected: active,
                got: generation,
            });
        }
        if authoritative_projects.is_empty() {
            return Err(HoldGateError::EmptyProjectRegistry);
        }
        for (pid, &health) in authoritative_projects {
            if health.is_degraded() {
                return Err(HoldGateError::DegradedProject {
                    project_id: pid.clone(),
                    health,
                });
            }
        }
        let missing: Vec<String> = authoritative_projects
            .keys()
            .filter(|pid| !self.drained_projects.contains(*pid))
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(HoldGateError::UndrainedProjects { missing });
        }
        Ok(())
    }

    /// Clears the active Class A global hold only when `generation` matches and all authoritative projects are healthy and drained (`G5`).
    pub fn clear(
        &mut self,
        generation: u64,
        authoritative_projects: &BTreeMap<String, ProjectSyncHealth>,
    ) -> Result<(), HoldGateError> {
        self.verify_all_drained(generation, authoritative_projects)?;
        self.active_generation = None;
        self.active_mode = None;
        self.drained_projects.clear();
        Ok(())
    }

    /// Lifts the active `pause` hold without drain confirmation when `observed_estop_epoch` is newer than the epoch that raised it; `cancel` holds and stale releases are refused.
    pub fn release_pause(&mut self, observed_estop_epoch: u64) -> Result<(), HoldGateError> {
        let (mode_tag, hold_epoch) = match self.active_mode {
            None => (crate::hold_gate_scalars::HOLD_MODE_NONE, 0),
            Some(HoldMode::Cancel) => (crate::hold_gate_scalars::HOLD_MODE_CANCEL, 0),
            Some(HoldMode::Pause { estop_epoch }) => {
                (crate::hold_gate_scalars::HOLD_MODE_PAUSE, estop_epoch)
            }
        };
        match crate::hold_gate_scalars::classify_pause_release(
            mode_tag,
            hold_epoch,
            observed_estop_epoch,
        ) {
            crate::hold_gate_scalars::PAUSE_RELEASE_OK => {
                let (has_seen, seen_epoch) = match self.last_estop_observed {
                    Some((epoch, _)) => (true, epoch),
                    None => (false, 0),
                };
                if crate::hold_gate_scalars::should_record_estop_observation(
                    has_seen,
                    seen_epoch,
                    observed_estop_epoch,
                ) {
                    self.last_estop_observed = Some((observed_estop_epoch, false));
                }
                self.active_generation = None;
                self.active_mode = None;
                self.drained_projects.clear();
                Ok(())
            }
            crate::hold_gate_scalars::PAUSE_RELEASE_ERR_CANCEL_NEEDS_DRAIN => {
                Err(HoldGateError::CancelHoldNeedsDrain)
            }
            crate::hold_gate_scalars::PAUSE_RELEASE_ERR_STALE_ESTOP => {
                Err(HoldGateError::StaleEstopRelease {
                    hold_epoch,
                    observed: observed_estop_epoch,
                })
            }
            _ => Err(HoldGateError::HoldNotActive),
        }
    }

    #[cfg(test)]
    pub(crate) fn force_clear_unchecked_for_test(&mut self) {
        self.active_generation = None;
        self.active_mode = None;
        self.drained_projects.clear();
    }
}

/// Exception-first triage severity category (`conflict/blocked > needs_you > ready_to_merge > stale/lock_stuck`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriageCategory {
    /// Overlapping live file changes or unresolved merge conflict (highest priority).
    Conflict,
    /// Blocked card or failed gate preventing progress.
    Blocked,
    /// Card waiting on human approval or answer.
    NeedsYou,
    /// Completed run verified ready to merge.
    ReadyToMerge,
    /// Project snapshot is stale after fetch timeout or error.
    Stale,
    /// Project repository lock is stuck.
    LockStuck,
}

impl TriageCategory {
    /// Returns the deterministic exception-first sort rank (smaller value sorts first).
    pub fn priority_rank(self) -> u8 {
        match self {
            Self::Conflict => 0,
            Self::Blocked => 1,
            Self::NeedsYou => 2,
            Self::ReadyToMerge => 3,
            Self::Stale => 4,
            Self::LockStuck => 5,
        }
    }
}

/// Single exception entry surfaced by a project's board snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectExceptionItem {
    /// Triage category of this exception.
    pub category: TriageCategory,
    /// Run or card identifier associated with the exception.
    pub run_id: String,
    /// Concise summary text for triage display.
    pub summary: String,
}

/// One live run on a project's board with the waiting state that decides whether it occupies an admission slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveRunRef {
    /// Run identifier exactly as reported by the board.
    pub run_id: String,
    /// Request that started the run, when the board names one.
    #[serde(default)]
    pub request_id: Option<String>,
    /// Board waiting classification of the run.
    pub waiting: af_factory_core::WaitingKind,
}

/// Snapshot returned by a per-project independent `af status --project <pid> --board` fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectBoardSnapshot {
    /// Unique project identifier.
    pub project_id: String,
    /// Number of currently live runs in this project.
    pub live_runs: usize,
    /// Number of queued requests awaiting admission in this project.
    pub queued_runs: usize,
    /// Live runs retained so capacity attribution can match them exactly by run identifier.
    #[serde(default)]
    pub live_run_refs: Vec<LiveRunRef>,
    /// Exception items observed in this project's board snapshot.
    pub exceptions: Vec<ProjectExceptionItem>,
    #[serde(default, skip_serializing)]
    pub run_identities: BTreeMap<String, (Option<String>, Option<String>)>,
}

impl ProjectBoardSnapshot {
    /// Returns true when the project has active runs, queued work, or open exceptions.
    pub fn is_active(&self) -> bool {
        self.live_runs > 0 || self.queued_runs > 0 || !self.exceptions.is_empty()
    }
}

/// Error returned by a single project's independent snapshot fetch.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProjectFetchError {
    /// Project repository lock is stuck.
    #[error("repository lock stuck: {0}")]
    LockStuck(String),
    /// Per-project snapshot command failed.
    #[error("snapshot fetch failed: {0}")]
    CommandFailed(String),
}

/// Outcome of a single project's independent snapshot fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectPollResult {
    /// Snapshot returned cleanly within the project timeout.
    Ok(ProjectBoardSnapshot),
    /// Snapshot fetch returned a command or lock error.
    Err(ProjectFetchError),
    /// Snapshot fetch exceeded the independent per-project timeout.
    TimedOut,
}

/// Async trait implementing an independent per-project snapshot read.
pub trait ProjectSnapshotFetcher: Send + Sync {
    /// Fetches the current board snapshot for a single `project_id`.
    fn fetch_project_snapshot<'a>(
        &'a self,
        project_id: String,
    ) -> Pin<Box<dyn Future<Output = Result<ProjectBoardSnapshot, ProjectFetchError>> + Send + 'a>>;
}

/// Hint emitted by the global `--watch --events` stream requesting immediate re-poll of one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchRefreshHint {
    /// Project identifier referenced by the watch event.
    pub project_id: String,
    /// Event type reported by the watch stream (diagnostic only).
    pub event_kind: String,
    /// Monotonic timestamp when the hint arrived.
    pub received_at: Instant,
}

/// Configuration for the Class A hybrid N=50 fleet projector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FleetProjectorConfig {
    /// Bounded concurrent snapshot fetch slots (clamped to `4..=8`).
    pub max_concurrency: usize,
    /// Independent per-project fetch timeout (default `10s`).
    pub project_timeout: Duration,
    /// Poll interval for active projects (default `5s`).
    pub active_interval: Duration,
    /// Initial backoff interval for idle projects (default `15s`).
    pub idle_initial_backoff: Duration,
    /// Maximum backoff interval for idle projects (default `120s`).
    pub idle_max_backoff: Duration,
    /// Retry interval for degraded (`stale`/`lock_stuck`) projects (default `10s`).
    pub degraded_retry_interval: Duration,
}

impl Default for FleetProjectorConfig {
    fn default() -> Self {
        Self {
            max_concurrency: DEFAULT_POLL_CONCURRENCY,
            project_timeout: DEFAULT_PROJECT_TIMEOUT,
            active_interval: DEFAULT_ACTIVE_INTERVAL,
            idle_initial_backoff: DEFAULT_IDLE_INITIAL_BACKOFF,
            idle_max_backoff: DEFAULT_IDLE_MAX_BACKOFF,
            degraded_retry_interval: DEFAULT_DEGRADED_RETRY_INTERVAL,
        }
    }
}

impl FleetProjectorConfig {
    /// Returns the bounded concurrency clamped strictly to `4..=8`.
    pub fn bounded_concurrency(&self) -> usize {
        self.max_concurrency
            .clamp(MIN_POLL_CONCURRENCY, MAX_POLL_CONCURRENCY)
    }

    /// Computes exponential idle backoff for a 1-based `idle_streak`.
    pub fn idle_backoff_for_streak(&self, idle_streak: u32) -> Duration {
        let shift = idle_streak.saturating_sub(1).min(16);
        let mult = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
        self.idle_initial_backoff
            .saturating_mul(mult)
            .min(self.idle_max_backoff)
    }
}

/// Per-project projection state maintained by `FleetProjector`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedProjectState {
    /// Unique project identifier.
    pub project_id: String,
    /// Current sync health (`Healthy`, `Stale`, or `LockStuck`).
    pub health: ProjectSyncHealth,
    /// Latest known board snapshot (preserved when degraded for diagnostics, never trusted as fresh).
    pub snapshot: Option<ProjectBoardSnapshot>,
    /// Most recent fetch or timeout error when degraded.
    pub last_error: Option<String>,
    /// Consecutive idle polls with zero active work.
    pub idle_streak: u32,
    /// Consecutive fetch failures or timeouts.
    pub consecutive_failures: u32,
    /// Next monotonic instant when this project is due for snapshot refresh.
    pub next_due_at: Instant,
    /// True when a global watch event requested immediate refresh of this project.
    pub refresh_hint_pending: bool,
    /// True while an independent snapshot fetch is currently in flight for this project.
    pub in_flight: bool,
    /// Timestamp of the last completed refresh attempt.
    pub last_polled_at: Option<Instant>,
}

/// Metrics returned after executing one bounded incremental poll cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollCycleReport {
    pub refreshed: Vec<String>,
    /// Number of due projects attempted in this cycle.
    pub polled: usize,
    /// Number of projects that refreshed cleanly.
    pub succeeded: usize,
    /// Number of projects that hit the independent per-project timeout.
    pub timed_out: usize,
    /// Number of projects that returned a fetch error (`LockStuck` or `CommandFailed`).
    pub errored: usize,
    /// Peak concurrent in-flight fetches observed during this cycle.
    pub peak_in_flight: usize,
}

/// Single row in a byte-budgeted `afdesk.fleet-triage/1` page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriageRow {
    /// Exception severity category.
    pub category: TriageCategory,
    /// Project identifier.
    pub project_id: String,
    /// Run or synthetic health identifier.
    pub run_id: String,
    /// Concise summary (safely UTF-8 truncated if required to keep page `<= 4,096 B`).
    pub summary: String,
    /// True when this row was truncated to guarantee minimum 1-row forward progress.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Pagination request parameters for fleet triage output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriagePageRequest {
    /// Optional keyset continuation cursor returned by a previous page.
    pub cursor: Option<String>,
    /// Optional project filter.
    pub project_id: Option<String>,
    /// Optional category filter (empty means all categories).
    pub categories: BTreeSet<TriageCategory>,
    /// Requested byte budget (clamped to `256..=4,096 B`).
    pub max_bytes: usize,
    /// Requested row cap (clamped to `1..=20`).
    pub max_rows: usize,
}

impl Default for TriagePageRequest {
    fn default() -> Self {
        Self {
            cursor: None,
            project_id: None,
            categories: BTreeSet::new(),
            max_bytes: TRIAGE_PAGE_MAX_BYTES,
            max_rows: TRIAGE_PAGE_MAX_ROWS,
        }
    }
}

/// Serialized exception-first fleet triage page (`afdesk.fleet-triage/1`, strictly `<= 4,096 B`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetTriagePage {
    /// Fixed schema tag (`afdesk.fleet-triage/1`).
    pub schema: String,
    /// Total matching exception items across the fleet.
    pub total: usize,
    /// Ordered exception rows fitting within both byte and row ceilings.
    pub rows: Vec<TriageRow>,
    /// Keyset continuation cursor when more rows follow, or `None` on the final page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// Error returned when a malformed or filter-mismatched triage pagination cursor is supplied.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TriageCursorError {
    /// Pagination cursor failed parsing or did not match the active triage filter.
    #[error("invalid triage cursor: {0}")]
    InvalidCursor(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TriageSortKey {
    rank: u8,
    project_id: String,
    run_id: String,
    summary_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct KeysetCursor {
    filter_hash: String,
    key: TriageSortKey,
}

struct InFlightGuard {
    current: Arc<AtomicUsize>,
}

impl InFlightGuard {
    fn enter(current: Arc<AtomicUsize>, peak: &AtomicUsize) -> Self {
        let now_active = current.fetch_add(1, Ordering::SeqCst) + 1;
        let mut prev_peak = peak.load(Ordering::SeqCst);
        while now_active > prev_peak {
            match peak.compare_exchange_weak(
                prev_peak,
                now_active,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => prev_peak = actual,
            }
        }
        Self { current }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.current.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, Default)]
struct ProjectorGuards {
    stuck_blocks_all: bool,
    ignore_byte_budget: bool,
}

/// Class A hybrid N=50 incremental fleet projector, global hold gate owner, and exception-first triage paginator.
#[derive(Debug, Clone)]
pub struct FleetProjector {
    config: FleetProjectorConfig,
    projects: BTreeMap<String, ProjectedProjectState>,
    hold_gate: GlobalHoldGate,
    #[cfg(any(test, feature = "test-support"))]
    watch_stream_errors: u64,
    #[cfg(any(test, feature = "test-support"))]
    guards: ProjectorGuards,
}

impl FleetProjector {
    /// Creates a new fleet projector with the given configuration.
    pub fn new(config: FleetProjectorConfig) -> Self {
        Self {
            config,
            projects: BTreeMap::new(),
            hold_gate: GlobalHoldGate::default(),
            #[cfg(any(test, feature = "test-support"))]
            watch_stream_errors: 0,
            #[cfg(any(test, feature = "test-support"))]
            guards: ProjectorGuards::default(),
        }
    }

    /// Returns the projector configuration.
    pub fn config(&self) -> FleetProjectorConfig {
        self.config
    }

    /// Returns the Class A global hold gate owned by this projector.
    pub fn hold_gate(&self) -> &GlobalHoldGate {
        &self.hold_gate
    }

    /// Returns an authoritative map of registered project IDs to their current sync health.
    #[cfg(any(test, feature = "test-support"))]
    pub fn authoritative_project_health(&self) -> BTreeMap<String, ProjectSyncHealth> {
        self.projects
            .iter()
            .map(|(pid, st)| (pid.clone(), st.health))
            .collect()
    }

    /// Activates a monotonic Class A global hold generation in `mode` (`G5`).
    pub fn activate_global_hold(
        &mut self,
        generation: u64,
        mode: HoldMode,
    ) -> Result<(), HoldGateError> {
        self.hold_gate.activate(generation, mode)
    }

    /// Records `hold.drained` for a registered project using its authoritative projector health (`G5`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn mark_project_drained(
        &mut self,
        generation: u64,
        project_id: &str,
    ) -> Result<(), HoldGateError> {
        let health = self
            .projects
            .get(project_id)
            .map(|st| st.health)
            .unwrap_or(ProjectSyncHealth::Stale);
        self.hold_gate
            .mark_project_drained(generation, project_id, health)
    }

    /// Clears the active Class A global hold only after all registered projects are healthy and drained (`G5`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn clear_global_hold(&mut self, generation: u64) -> Result<(), HoldGateError> {
        let authoritative = self.authoritative_project_health();
        self.hold_gate.clear(generation, &authoritative)
    }

    /// Records an observed `(active, estop_epoch)` E-STOP reading on the hold gate and reports whether it should be applied.
    pub fn note_estop_observation(&mut self, active: bool, estop_epoch: u64) -> bool {
        self.hold_gate.note_estop_observation(active, estop_epoch)
    }

    /// Lifts the active `pause` hold when a newer E-STOP epoch reports release, without drain confirmation.
    pub fn release_pause_hold(&mut self, observed_estop_epoch: u64) -> Result<(), HoldGateError> {
        self.hold_gate.release_pause(observed_estop_epoch)
    }

    /// Registers a project so it participates in independent polling immediately at `now`.
    pub fn register_project(&mut self, project_id: impl Into<String>, now: Instant) {
        let pid = project_id.into();
        self.projects
            .entry(pid.clone())
            .or_insert_with(|| ProjectedProjectState {
                project_id: pid,
                health: ProjectSyncHealth::Healthy,
                snapshot: None,
                last_error: None,
                idle_streak: 0,
                consecutive_failures: 0,
                next_due_at: now,
                refresh_hint_pending: false,
                in_flight: false,
                last_polled_at: None,
            });
    }

    /// Removes a project from projection tracking.
    pub fn unregister_project(&mut self, project_id: &str) -> Option<ProjectedProjectState> {
        self.projects.remove(project_id)
    }

    /// Returns the projected state for a single project.
    pub fn project_state(&self, project_id: &str) -> Option<&ProjectedProjectState> {
        self.projects.get(project_id)
    }

    /// Returns all projected project states keyed by project ID.
    pub fn projects(&self) -> &BTreeMap<String, ProjectedProjectState> {
        &self.projects
    }

    /// Applies a global `--watch` event strictly as a per-project refresh hint without mutating snapshot truth.
    #[cfg(any(test, feature = "test-support"))]
    pub fn apply_watch_hint(&mut self, hint: WatchRefreshHint) -> bool {
        let Some(entry) = self.projects.get_mut(&hint.project_id) else {
            return false;
        };
        entry.refresh_hint_pending = true;
        if hint.received_at < entry.next_due_at {
            entry.next_due_at = hint.received_at;
        }
        true
    }

    /// Records a global watch stream disconnection/error without interrupting per-project baseline polling.
    #[cfg(any(test, feature = "test-support"))]
    pub fn record_watch_stream_error(&mut self) {
        self.watch_stream_errors = self.watch_stream_errors.saturating_add(1);
    }

    /// Returns the cumulative count of recorded global watch stream errors.
    #[cfg(any(test, feature = "test-support"))]
    pub fn watch_stream_errors(&self) -> u64 {
        self.watch_stream_errors
    }

    /// Returns the project IDs currently due for refresh at `now` that are not already in flight.
    pub fn due_project_ids(&self, now: Instant) -> Vec<String> {
        self.projects
            .values()
            .filter(|p| !p.in_flight && (p.refresh_hint_pending || p.next_due_at <= now))
            .map(|p| p.project_id.clone())
            .collect()
    }

    /// Claims all currently due projects by marking them `in_flight` so async polling can proceed without holding a lock.
    #[cfg(any(test, feature = "test-support"))]
    pub fn claim_due_projects(&mut self, now: Instant) -> Vec<String> {
        self.claim_due_projects_with_hints(now)
            .into_iter()
            .map(|(pid, _)| pid)
            .collect()
    }

    fn claim_due_projects_with_hints(&mut self, now: Instant) -> Vec<(String, bool)> {
        let due = self.due_project_ids(now);
        let mut claimed = Vec::with_capacity(due.len());
        for pid in due {
            if let Some(entry) = self.projects.get_mut(&pid) {
                let had_hint = entry.refresh_hint_pending;
                entry.in_flight = true;
                entry.refresh_hint_pending = false;
                claimed.push((pid, had_hint));
            }
        }
        claimed
    }

    /// Releases an unapplied `in_flight` claim (for example on task cancellation) and optionally restores a pending watch hint.
    pub fn release_in_flight_claim(&mut self, project_id: &str, restore_hint: bool) {
        if let Some(entry) = self.projects.get_mut(project_id) {
            entry.in_flight = false;
            if restore_hint {
                entry.refresh_hint_pending = true;
            }
        }
    }

    /// Commits one completed independent fetch result into projector state and updates per-project cadence.
    pub fn apply_poll_result(
        &mut self,
        project_id: &str,
        result: ProjectPollResult,
        finished_at: Instant,
    ) -> PollOutcomeKind {
        let Some(entry) = self.projects.get_mut(project_id) else {
            return PollOutcomeKind::Dropped;
        };
        entry.in_flight = false;
        entry.last_polled_at = Some(finished_at);

        match result {
            ProjectPollResult::Ok(snapshot) => {
                if snapshot.project_id != project_id {
                    entry.health = ProjectSyncHealth::Stale;
                    entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                    entry.last_error = Some(format!(
                        "snapshot project_id mismatch: expected {project_id}, got {}",
                        snapshot.project_id
                    ));
                    entry.next_due_at =
                        saturating_instant_add(finished_at, self.config.degraded_retry_interval);
                    return PollOutcomeKind::Errored;
                }

                entry.health = ProjectSyncHealth::Healthy;
                entry.last_error = None;
                entry.consecutive_failures = 0;
                if snapshot.is_active() {
                    entry.idle_streak = 0;
                    entry.next_due_at =
                        saturating_instant_add(finished_at, self.config.active_interval);
                } else {
                    entry.idle_streak = entry.idle_streak.saturating_add(1);
                    entry.next_due_at = saturating_instant_add(
                        finished_at,
                        self.config.idle_backoff_for_streak(entry.idle_streak),
                    );
                }
                entry.snapshot = Some(snapshot);
                PollOutcomeKind::Succeeded
            }
            ProjectPollResult::TimedOut => {
                entry.health = ProjectSyncHealth::Stale;
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                entry.last_error = Some(format!(
                    "snapshot timed out after {}ms",
                    self.config.project_timeout.as_millis()
                ));
                entry.next_due_at =
                    saturating_instant_add(finished_at, self.config.degraded_retry_interval);
                PollOutcomeKind::TimedOut
            }
            ProjectPollResult::Err(err) => {
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                entry.health = match err {
                    ProjectFetchError::LockStuck(_) => ProjectSyncHealth::LockStuck,
                    ProjectFetchError::CommandFailed(_) => ProjectSyncHealth::Stale,
                };
                entry.last_error = Some(err.to_string());
                entry.next_due_at =
                    saturating_instant_add(finished_at, self.config.degraded_retry_interval);
                PollOutcomeKind::Errored
            }
        }
    }

    /// Polls all due projects independently for a single-owner projector; prefer `SharedFleetProjector` for concurrent readers and overlapping cadences.
    pub async fn poll_due_projects<F>(&mut self, fetcher: &F, now: Instant) -> PollCycleReport
    where
        F: ProjectSnapshotFetcher + ?Sized,
    {
        let claimed = self.claim_due_projects_with_hints(now);
        if claimed.is_empty() {
            return PollCycleReport {
                refreshed: Vec::new(),
                polled: 0,
                succeeded: 0,
                timed_out: 0,
                errored: 0,
                peak_in_flight: 0,
            };
        }

        let due: Vec<String> = claimed.iter().map(|(pid, _)| pid.clone()).collect();

        #[cfg(any(test, feature = "test-support"))]
        if self.guards.stuck_blocks_all {
            return self.poll_sequential_blocking_for_test(fetcher, due).await;
        }

        let semaphore = Arc::new(Semaphore::new(self.config.bounded_concurrency()));
        let timeout = self.config.project_timeout;
        let in_flight = Arc::new(AtomicUsize::new(0));
        let peak_in_flight = Arc::new(AtomicUsize::new(0));
        let mut claim_guard = BorrowedInFlightClaimGuard::new(self, claimed);

        let mut tasks = spawn_poll_futures(
            due,
            fetcher,
            semaphore,
            timeout,
            in_flight,
            Arc::clone(&peak_in_flight),
        );

        let mut report = PollCycleReport {
            refreshed: Vec::new(),
            polled: 0,
            succeeded: 0,
            timed_out: 0,
            errored: 0,
            peak_in_flight: 0,
        };

        while let Some((pid, outcome, finished_at)) = tasks.next().await {
            report.polled += 1;
            record_outcome_into_report(
                &pid,
                claim_guard.complete(&pid, outcome, finished_at),
                &mut report,
            );
        }

        report.peak_in_flight = peak_in_flight.load(Ordering::SeqCst);
        report
    }

    #[cfg(any(test, feature = "test-support"))]
    async fn poll_sequential_blocking_for_test<F>(
        &mut self,
        fetcher: &F,
        due: Vec<String>,
    ) -> PollCycleReport
    where
        F: ProjectSnapshotFetcher + ?Sized,
    {
        let mut report = PollCycleReport {
            refreshed: Vec::new(),
            polled: 0,
            succeeded: 0,
            timed_out: 0,
            errored: 0,
            peak_in_flight: 1,
        };
        let mut aborted = false;
        for pid in due {
            if aborted {
                if let Some(entry) = self.projects.get_mut(&pid) {
                    entry.in_flight = false;
                }
                continue;
            }
            report.polled += 1;
            let outcome = match tokio::time::timeout(
                self.config.project_timeout,
                fetcher.fetch_project_snapshot(pid.clone()),
            )
            .await
            {
                Ok(Ok(snapshot)) => ProjectPollResult::Ok(snapshot),
                Ok(Err(err)) => ProjectPollResult::Err(err),
                Err(_) => ProjectPollResult::TimedOut,
            };
            let stop = matches!(
                outcome,
                ProjectPollResult::TimedOut | ProjectPollResult::Err(_)
            );
            record_outcome_into_report(
                &pid,
                self.apply_poll_result(&pid, outcome, Instant::now()),
                &mut report,
            );
            if stop {
                aborted = true;
            }
        }
        report
    }

    /// Formats a constant-size (`<= 256 B`) Home `[Turn Context]` counter line without presenting stale cached data as fresh.
    pub fn format_home_counter_line(&self) -> String {
        let total = self.projects.len();
        let mut active = 0usize;
        let mut conflict_or_blocked = 0usize;
        let mut needs_you = 0usize;
        let mut ready_to_merge = 0usize;
        let mut degraded = 0usize;

        for state in self.projects.values() {
            if state.health.is_degraded() {
                degraded += 1;
                continue;
            }
            if let Some(snap) = &state.snapshot {
                if snap.is_active() {
                    active += 1;
                }
                for item in &snap.exceptions {
                    match item.category {
                        TriageCategory::Conflict | TriageCategory::Blocked => {
                            conflict_or_blocked += 1;
                        }
                        TriageCategory::NeedsYou => needs_you += 1,
                        TriageCategory::ReadyToMerge => ready_to_merge += 1,
                        TriageCategory::Stale | TriageCategory::LockStuck => {}
                    }
                }
            }
        }

        let line = format!(
            "fleet={total} active={active} conflict_blocked={conflict_or_blocked} needs_you={needs_you} ready_to_merge={ready_to_merge} stale={degraded}"
        );
        truncate_utf8_with_ellipsis(&line, HOME_COUNTER_MAX_BYTES)
    }

    /// Collects all current exception rows ordered by `conflict/blocked > needs_you > ready_to_merge > stale/lock_stuck`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn collect_triage_rows(&self, request: &TriagePageRequest) -> Vec<TriageRow> {
        self.collect_keyed_triage_rows(request)
            .into_iter()
            .map(|(_, row)| row)
            .collect()
    }

    fn collect_keyed_triage_rows(
        &self,
        request: &TriagePageRequest,
    ) -> Vec<(TriageSortKey, TriageRow)> {
        let mut keyed: BTreeMap<TriageSortKey, TriageRow> = BTreeMap::new();
        for state in self.projects.values() {
            if let Some(filter_pid) = &request.project_id
                && &state.project_id != filter_pid
            {
                continue;
            }

            if state.health.is_degraded() {
                let category = match state.health {
                    ProjectSyncHealth::LockStuck => TriageCategory::LockStuck,
                    ProjectSyncHealth::Stale | ProjectSyncHealth::Healthy => TriageCategory::Stale,
                };
                if request.categories.is_empty() || request.categories.contains(&category) {
                    let summary = state
                        .last_error
                        .clone()
                        .unwrap_or_else(|| "project snapshot stale".to_string());
                    let row = TriageRow {
                        category,
                        project_id: state.project_id.clone(),
                        run_id: "_project".to_string(),
                        summary: af_redact::redact_sensitive_text_untruncated(&summary),
                        truncated: false,
                    };
                    keyed.insert(sort_key_for_row(&row), row);
                }
                continue;
            }

            if let Some(snap) = &state.snapshot {
                for item in &snap.exceptions {
                    if !request.categories.is_empty()
                        && !request.categories.contains(&item.category)
                    {
                        continue;
                    }
                    let row = TriageRow {
                        category: item.category,
                        project_id: state.project_id.clone(),
                        run_id: if item.run_id.len() > 128
                            || af_redact::redact_sensitive_text_untruncated(&item.run_id)
                                != item.run_id
                        {
                            format!("run-{}", short_sha256_hex(&item.run_id, 16))
                        } else {
                            item.run_id.clone()
                        },
                        summary: af_redact::redact_sensitive_text_untruncated(&item.summary),
                        truncated: false,
                    };
                    keyed.insert(sort_key_for_row(&row), row);
                }
            }
        }

        keyed.into_iter().collect()
    }

    /// Returns one exception-first triage page strictly bounded to `<= 4,096 B` and `<= 20` rows using keyset pagination with minimum 1-row progress.
    pub fn triage_page(
        &self,
        request: &TriagePageRequest,
    ) -> Result<FleetTriagePage, TriageCursorError> {
        let filter_hash = compute_filter_hash(request);
        let after_key = parse_keyset_cursor(request.cursor.as_deref(), &filter_hash)?;
        let all_rows = self.collect_keyed_triage_rows(request);
        let total = all_rows.len();

        let max_bytes = request
            .max_bytes
            .clamp(TRIAGE_PAGE_MIN_BYTES, TRIAGE_PAGE_MAX_BYTES);
        let max_rows = request.max_rows.clamp(1, TRIAGE_PAGE_MAX_ROWS);

        let remaining: Vec<&(TriageSortKey, TriageRow)> = match &after_key {
            Some(anchor) => all_rows.iter().filter(|(key, _)| key > anchor).collect(),
            None => all_rows.iter().collect(),
        };

        if remaining.is_empty() {
            return Ok(FleetTriagePage {
                schema: FLEET_TRIAGE_SCHEMA.to_string(),
                total,
                rows: Vec::new(),
                cursor: None,
            });
        }

        let mut selected: Vec<TriageRow> = Vec::new();
        let mut last_included_key: Option<&TriageSortKey> = None;

        for (idx, (key, row)) in remaining.iter().enumerate() {
            if selected.len() >= max_rows {
                break;
            }
            let has_more = idx + 1 < remaining.len();
            let candidate_cursor = has_more.then(|| encode_keyset_cursor(&filter_hash, key));

            if self.ignore_byte_budget() {
                selected.push(row.clone());
                last_included_key = Some(key);
                continue;
            }

            selected.push(row.clone());
            let page_len = serialized_page_len(total, &selected, candidate_cursor.as_deref());
            if page_len <= max_bytes {
                last_included_key = Some(key);
                continue;
            }

            if selected.len() > 1 {
                selected.pop();
                break;
            }

            let fitted =
                fit_single_row_to_budget(row, total, candidate_cursor.as_deref(), max_bytes);
            selected[0] = fitted;
            last_included_key = Some(key);
            break;
        }

        let has_more = selected.len() < remaining.len();
        let next_cursor = if has_more {
            last_included_key.map(|key| encode_keyset_cursor(&filter_hash, key))
        } else {
            None
        };

        Ok(FleetTriagePage {
            schema: FLEET_TRIAGE_SCHEMA.to_string(),
            total,
            rows: selected,
            cursor: next_cursor,
        })
    }

    fn ignore_byte_budget(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.ignore_byte_budget
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }
}

/// Classification returned when committing one project poll result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollOutcomeKind {
    /// Snapshot refreshed cleanly.
    Succeeded,
    /// Snapshot fetch hit the per-project timeout.
    TimedOut,
    /// Snapshot fetch failed with an error or project mismatch.
    Errored,
    /// Project was unregistered before the fetch completed.
    Dropped,
}

/// Thread-safe hybrid N=50 projector that decouples async fetching from short-locked state commits.
#[derive(Debug, Clone)]
pub struct SharedFleetProjector {
    inner: Arc<Mutex<FleetProjector>>,
    semaphore: Arc<Semaphore>,
    in_flight_counter: Arc<AtomicUsize>,
}

impl SharedFleetProjector {
    /// Creates a new shared fleet projector with bounded concurrency (`4..=8`).
    pub fn new(config: FleetProjectorConfig) -> Self {
        let concurrency = config.bounded_concurrency();
        Self {
            inner: Arc::new(Mutex::new(FleetProjector::new(config))),
            semaphore: Arc::new(Semaphore::new(concurrency)),
            in_flight_counter: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Executes a non-blocking state read or mutation under a short lock.
    pub fn with_projector<R>(&self, f: impl FnOnce(&mut FleetProjector) -> R) -> R {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }

    /// Polls all due non-in-flight projects concurrently without holding the projector lock across I/O or timeouts.
    pub async fn poll_due_projects<F>(&self, fetcher: &F, now: Instant) -> PollCycleReport
    where
        F: ProjectSnapshotFetcher + ?Sized,
    {
        let (claimed, timeout) = self.with_projector(|p| {
            let claimed = p.claim_due_projects_with_hints(now);
            (claimed, p.config().project_timeout)
        });
        if claimed.is_empty() {
            return PollCycleReport {
                refreshed: Vec::new(),
                polled: 0,
                succeeded: 0,
                timed_out: 0,
                errored: 0,
                peak_in_flight: 0,
            };
        }

        let due: Vec<String> = claimed.iter().map(|(pid, _)| pid.clone()).collect();
        let mut claim_guard = SharedInFlightClaimGuard::new(Arc::clone(&self.inner), claimed);
        let peak_in_flight = Arc::new(AtomicUsize::new(0));
        let mut tasks = spawn_poll_futures(
            due,
            fetcher,
            Arc::clone(&self.semaphore),
            timeout,
            Arc::clone(&self.in_flight_counter),
            Arc::clone(&peak_in_flight),
        );

        let mut report = PollCycleReport {
            refreshed: Vec::new(),
            polled: 0,
            succeeded: 0,
            timed_out: 0,
            errored: 0,
            peak_in_flight: 0,
        };

        while let Some((pid, outcome, finished_at)) = tasks.next().await {
            report.polled += 1;
            let kind = self.with_projector(|p| p.apply_poll_result(&pid, outcome, finished_at));
            claim_guard.mark_completed(&pid);
            record_outcome_into_report(&pid, kind, &mut report);
        }

        report.peak_in_flight = peak_in_flight.load(Ordering::SeqCst);
        report
    }
}

struct BorrowedInFlightClaimGuard<'a> {
    projector: &'a mut FleetProjector,
    remaining: BTreeMap<String, bool>,
}

impl<'a> BorrowedInFlightClaimGuard<'a> {
    pub fn new(projector: &'a mut FleetProjector, claimed: Vec<(String, bool)>) -> Self {
        Self {
            projector,
            remaining: claimed.into_iter().collect(),
        }
    }

    fn complete(
        &mut self,
        pid: &str,
        outcome: ProjectPollResult,
        finished_at: Instant,
    ) -> PollOutcomeKind {
        self.remaining.remove(pid);
        self.projector.apply_poll_result(pid, outcome, finished_at)
    }
}

impl Drop for BorrowedInFlightClaimGuard<'_> {
    fn drop(&mut self) {
        for (pid, restore_hint) in &self.remaining {
            self.projector.release_in_flight_claim(pid, *restore_hint);
        }
    }
}

struct SharedInFlightClaimGuard {
    inner: Arc<Mutex<FleetProjector>>,
    remaining: BTreeMap<String, bool>,
}

impl SharedInFlightClaimGuard {
    pub fn new(inner: Arc<Mutex<FleetProjector>>, claimed: Vec<(String, bool)>) -> Self {
        Self {
            inner,
            remaining: claimed.into_iter().collect(),
        }
    }

    fn mark_completed(&mut self, pid: &str) {
        self.remaining.remove(pid);
    }
}

impl Drop for SharedInFlightClaimGuard {
    fn drop(&mut self) {
        if self.remaining.is_empty() {
            return;
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (pid, restore_hint) in &self.remaining {
            guard.release_in_flight_claim(pid, *restore_hint);
        }
    }
}

type PollFuture<'a> =
    Pin<Box<dyn Future<Output = (String, ProjectPollResult, Instant)> + Send + 'a>>;

fn spawn_poll_futures<'a, F>(
    due: Vec<String>,
    fetcher: &'a F,
    semaphore: Arc<Semaphore>,
    timeout: Duration,
    in_flight: Arc<AtomicUsize>,
    peak_in_flight: Arc<AtomicUsize>,
) -> FuturesUnordered<PollFuture<'a>>
where
    F: ProjectSnapshotFetcher + ?Sized,
{
    let tasks = FuturesUnordered::new();
    for pid in due {
        let sem = Arc::clone(&semaphore);
        let active_counter = Arc::clone(&in_flight);
        let peak_counter = Arc::clone(&peak_in_flight);
        let fut: PollFuture<'a> = Box::pin(async move {
            let result = match sem.acquire_owned().await {
                Ok(_permit) => {
                    let _guard = InFlightGuard::enter(active_counter, &peak_counter);
                    match tokio::time::timeout(timeout, fetcher.fetch_project_snapshot(pid.clone()))
                        .await
                    {
                        Ok(Ok(snapshot)) => ProjectPollResult::Ok(snapshot),
                        Ok(Err(err)) => ProjectPollResult::Err(err),
                        Err(_) => ProjectPollResult::TimedOut,
                    }
                }
                Err(_) => ProjectPollResult::Err(ProjectFetchError::CommandFailed(
                    "poll semaphore closed".to_string(),
                )),
            };
            (pid, result, Instant::now())
        });
        tasks.push(fut);
    }
    tasks
}

fn record_outcome_into_report(pid: &str, kind: PollOutcomeKind, report: &mut PollCycleReport) {
    match kind {
        PollOutcomeKind::Succeeded => {
            report.succeeded += 1;
            report.refreshed.push(pid.to_string());
        }
        PollOutcomeKind::TimedOut => report.timed_out += 1,
        PollOutcomeKind::Errored => report.errored += 1,
        PollOutcomeKind::Dropped => {}
    }
}

fn saturating_instant_add(base: Instant, delta: Duration) -> Instant {
    base.checked_add(delta).unwrap_or(base)
}

fn short_sha256_hex(input: &str, bytes_len: usize) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(bytes_len * 2);
    for b in digest.iter().take(bytes_len) {
        let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{b:02x}"));
    }
    out
}

fn compute_filter_hash(request: &TriagePageRequest) -> String {
    let mut canonical = String::new();
    if let Some(pid) = &request.project_id {
        canonical.push_str("p=");
        canonical.push_str(pid);
    }
    canonical.push('|');
    for cat in &request.categories {
        let _ =
            std::fmt::Write::write_fmt(&mut canonical, format_args!("{},", cat.priority_rank()));
    }
    short_sha256_hex(&canonical, 3)
}

fn sort_key_for_row(row: &TriageRow) -> TriageSortKey {
    TriageSortKey {
        rank: row.category.priority_rank(),
        project_id: row.project_id.clone(),
        run_id: row.run_id.clone(),
        summary_hash: short_sha256_hex(&row.summary, 3),
    }
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if !byte.is_ascii() || matches!(byte, b'%' | b':' | b'\r' | b'\n') {
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("%{byte:02X}"));
        } else {
            out.push(byte as char);
        }
    }
    out
}

fn percent_decode_component(input: &str) -> Result<String, TriageCursorError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(TriageCursorError::InvalidCursor(input.to_string()));
            }
            let hex = std::str::from_utf8(&bytes[idx + 1..idx + 3])
                .map_err(|_| TriageCursorError::InvalidCursor(input.to_string()))?;
            let val = u8::from_str_radix(hex, 16)
                .map_err(|_| TriageCursorError::InvalidCursor(input.to_string()))?;
            out.push(val);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).map_err(|_| TriageCursorError::InvalidCursor(input.to_string()))
}

fn encode_keyset_cursor(filter_hash: &str, key: &TriageSortKey) -> String {
    format!(
        "2:{}:{}:{}:{}:{}",
        filter_hash,
        key.rank,
        percent_encode_component(&key.project_id),
        percent_encode_component(&key.run_id),
        key.summary_hash
    )
}

fn parse_keyset_cursor(
    cursor: Option<&str>,
    expected_filter_hash: &str,
) -> Result<Option<TriageSortKey>, TriageCursorError> {
    let Some(raw) = cursor else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() != 6 || parts[0] != "2" {
        return Err(TriageCursorError::InvalidCursor(raw.to_string()));
    }
    let parsed = KeysetCursor {
        filter_hash: parts[1].to_string(),
        key: TriageSortKey {
            rank: parts[2]
                .parse::<u8>()
                .map_err(|_| TriageCursorError::InvalidCursor(raw.to_string()))?,
            project_id: percent_decode_component(parts[3])?,
            run_id: percent_decode_component(parts[4])?,
            summary_hash: parts[5].to_string(),
        },
    };
    if parsed.filter_hash != expected_filter_hash {
        return Err(TriageCursorError::InvalidCursor(format!(
            "filter mismatch for cursor {raw}"
        )));
    }
    if parsed.key.rank > 5
        || parsed.key.summary_hash.len() != 6
        || !parsed
            .key
            .summary_hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(TriageCursorError::InvalidCursor(raw.to_string()));
    }
    Ok(Some(parsed.key))
}

fn serialized_page_len(total: usize, rows: &[TriageRow], cursor: Option<&str>) -> usize {
    #[derive(Serialize)]
    struct PageView<'a> {
        schema: &'static str,
        total: usize,
        rows: &'a [TriageRow],
        #[serde(skip_serializing_if = "Option::is_none")]
        cursor: Option<&'a str>,
    }

    let view = PageView {
        schema: FLEET_TRIAGE_SCHEMA,
        total,
        rows,
        cursor,
    };
    serde_json::to_vec(&view)
        .map(|v| v.len())
        .unwrap_or(usize::MAX)
}

fn fit_single_row_to_budget(
    original: &TriageRow,
    total: usize,
    cursor: Option<&str>,
    max_bytes: usize,
) -> TriageRow {
    let mut row = original.clone();
    row.truncated = true;

    let mut low = 0usize;
    let mut high = original.summary.len();
    let mut best_summary = String::new();

    while low <= high {
        let mid = low + (high - low) / 2;
        row.summary = truncate_utf8_with_ellipsis(&original.summary, mid);
        let len = serialized_page_len(total, std::slice::from_ref(&row), cursor);
        if len <= max_bytes {
            best_summary = row.summary.clone();
            if mid == usize::MAX {
                break;
            }
            low = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            high = mid - 1;
        }
    }

    row.summary = best_summary;
    if serialized_page_len(total, std::slice::from_ref(&row), cursor) <= max_bytes {
        return row;
    }

    row.summary.clear();
    let orig_run_id = row.run_id.clone();
    let mut r_limit = orig_run_id.len();
    while serialized_page_len(total, std::slice::from_ref(&row), cursor) > max_bytes && r_limit > 0
    {
        r_limit /= 2;
        row.run_id = truncate_utf8_with_ellipsis(&orig_run_id, r_limit);
    }

    let orig_pid = row.project_id.clone();
    let mut p_limit = orig_pid.len();
    while serialized_page_len(total, std::slice::from_ref(&row), cursor) > max_bytes && p_limit > 0
    {
        p_limit /= 2;
        row.project_id = truncate_utf8_with_ellipsis(&orig_pid, p_limit);
    }

    row
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SyntheticFleetFetcher {
        hanging_projects: BTreeSet<String>,
        lock_stuck_projects: BTreeSet<String>,
        active_projects: BTreeSet<String>,
        fast_delay: Duration,
        call_counts: Mutex<BTreeMap<String, usize>>,
    }

    impl SyntheticFleetFetcher {
        fn calls_for(&self, pid: &str) -> usize {
            self.call_counts
                .lock()
                .expect("call counts lock")
                .get(pid)
                .copied()
                .unwrap_or(0)
        }
    }

    impl ProjectSnapshotFetcher for SyntheticFleetFetcher {
        fn fetch_project_snapshot<'a>(
            &'a self,
            project_id: String,
        ) -> Pin<
            Box<dyn Future<Output = Result<ProjectBoardSnapshot, ProjectFetchError>> + Send + 'a>,
        > {
            Box::pin(async move {
                *self
                    .call_counts
                    .lock()
                    .expect("call counts lock")
                    .entry(project_id.clone())
                    .or_insert(0) += 1;
                if self.hanging_projects.contains(&project_id) {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                tokio::time::sleep(self.fast_delay).await;
                if self.lock_stuck_projects.contains(&project_id) {
                    return Err(ProjectFetchError::LockStuck(format!(
                        "{project_id} ledger lock held"
                    )));
                }
                let is_active = self.active_projects.contains(&project_id);
                Ok(ProjectBoardSnapshot {
                    project_id,
                    live_runs: usize::from(is_active),
                    queued_runs: 0,
                    live_run_refs: Vec::new(),
                    exceptions: Vec::new(),
                    run_identities: BTreeMap::new(),
                })
            })
        }
    }

    async fn run_fifty_project_isolation_check(
        guards: ProjectorGuards,
    ) -> Result<PollCycleReport, String> {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig {
            max_concurrency: 6,
            project_timeout: Duration::from_millis(120),
            active_interval: Duration::from_secs(5),
            idle_initial_backoff: Duration::from_secs(15),
            idle_max_backoff: Duration::from_secs(120),
            degraded_retry_interval: Duration::from_secs(10),
        });
        projector.guards = guards;

        for i in 0..50 {
            projector.register_project(format!("proj-{i:02}"), now);
        }

        let mut hanging = BTreeSet::new();
        hanging.insert("proj-00".to_string());
        let mut active = BTreeSet::new();
        active.insert("proj-01".to_string());

        let fetcher = SyntheticFleetFetcher {
            hanging_projects: hanging,
            lock_stuck_projects: BTreeSet::new(),
            active_projects: active,
            fast_delay: Duration::from_millis(5),
            call_counts: Mutex::new(BTreeMap::new()),
        };

        let report = projector.poll_due_projects(&fetcher, now).await;
        if report.succeeded != 49 || report.timed_out != 1 {
            return Err(format!(
                "expected 49 succeeded and 1 timed_out, got {report:?}"
            ));
        }
        if report.peak_in_flight < MIN_POLL_CONCURRENCY
            || report.peak_in_flight > MAX_POLL_CONCURRENCY
        {
            return Err(format!(
                "peak concurrency {} outside 4..=8",
                report.peak_in_flight
            ));
        }
        let stuck = projector.project_state("proj-00").expect("proj-00");
        if stuck.health != ProjectSyncHealth::Stale {
            return Err(format!("expected proj-00 Stale, got {:?}", stuck.health));
        }
        for i in 1..50 {
            let pid = format!("proj-{i:02}");
            let state = projector.project_state(&pid).expect("registered project");
            if state.health != ProjectSyncHealth::Healthy {
                return Err(format!("expected {pid} Healthy, got {:?}", state.health));
            }
        }
        Ok(report)
    }

    #[tokio::test]
    async fn fifty_project_one_hanging_repo_isolates_stale_and_completes_other_49() {
        let start = Instant::now();
        let report = run_fifty_project_isolation_check(ProjectorGuards::default())
            .await
            .expect("50-project 1-stuck-repo isolation must pass");
        let elapsed = start.elapsed();
        assert_eq!(report.polled, 50);
        assert_eq!(report.succeeded, 49);
        assert_eq!(report.timed_out, 1);
        assert!((MIN_POLL_CONCURRENCY..=MAX_POLL_CONCURRENCY).contains(&report.peak_in_flight));
        assert!(elapsed < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn disable_to_fail_stuck_blocks_all_breaks_g4_isolation() {
        let result = run_fifty_project_isolation_check(ProjectorGuards {
            stuck_blocks_all: true,
            ..ProjectorGuards::default()
        })
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn shared_projector_multi_cycle_commits_fast_repos_and_keeps_active_cadence_during_stuck_timeout()
     {
        let t0 = Instant::now();
        let shared = SharedFleetProjector::new(FleetProjectorConfig {
            max_concurrency: 6,
            project_timeout: Duration::from_millis(350),
            active_interval: Duration::from_millis(40),
            idle_initial_backoff: Duration::from_secs(15),
            idle_max_backoff: Duration::from_secs(120),
            degraded_retry_interval: Duration::from_millis(100),
        });

        let mut active = BTreeSet::new();
        shared.with_projector(|p| {
            for i in 0..50 {
                let pid = format!("proj-{i:02}");
                p.register_project(pid.clone(), t0);
                if i > 0 {
                    active.insert(pid);
                }
            }
        });

        let mut hanging = BTreeSet::new();
        hanging.insert("proj-00".to_string());
        let fetcher = Arc::new(SyntheticFleetFetcher {
            hanging_projects: hanging,
            lock_stuck_projects: BTreeSet::new(),
            active_projects: active,
            fast_delay: Duration::from_millis(2),
            call_counts: Mutex::new(BTreeMap::new()),
        });

        let shared_c1 = shared.clone();
        let fetcher_c1 = Arc::clone(&fetcher);
        let cycle1_handle =
            tokio::spawn(async move { shared_c1.poll_due_projects(fetcher_c1.as_ref(), t0).await });

        let mut fast_committed_before_timeout = false;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let (healthy_polled, stuck_in_flight) = shared.with_projector(|p| {
                let healthy_polled = (1..50)
                    .filter(|i| {
                        p.project_state(&format!("proj-{i:02}"))
                            .and_then(|s| s.last_polled_at)
                            .is_some()
                    })
                    .count();
                let stuck_in_flight = p.project_state("proj-00").is_some_and(|s| s.in_flight);
                (healthy_polled, stuck_in_flight)
            });
            if healthy_polled == 49 && stuck_in_flight {
                fast_committed_before_timeout = true;
                break;
            }
        }
        assert!(
            fast_committed_before_timeout,
            "49 fast projects must commit while stuck proj-00 is still in flight"
        );

        let counter_line = shared.with_projector(|p| p.format_home_counter_line());
        assert!(counter_line.contains("active=49"));

        tokio::time::sleep(Duration::from_millis(50)).await;
        let cycle2_report = shared
            .poll_due_projects(fetcher.as_ref(), Instant::now())
            .await;
        assert_eq!(cycle2_report.polled, 49);
        assert_eq!(cycle2_report.succeeded, 49);
        assert_eq!(fetcher.calls_for("proj-00"), 1);
        assert_eq!(fetcher.calls_for("proj-01"), 2);

        let cycle1_report = cycle1_handle.await.expect("cycle1 join");
        assert_eq!(cycle1_report.succeeded, 49);
        assert_eq!(cycle1_report.timed_out, 1);
        let stuck_health =
            shared.with_projector(|p| p.project_state("proj-00").expect("p0").health);
        assert_eq!(stuck_health, ProjectSyncHealth::Stale);
    }

    #[test]
    fn degraded_project_hides_stale_cached_exceptions_and_rejects_mismatched_snapshot_id() {
        let t0 = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        projector.register_project("proj-a", t0);

        let ok_kind = projector.apply_poll_result(
            "proj-a",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "proj-a".to_string(),
                live_runs: 1,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: vec![ProjectExceptionItem {
                    category: TriageCategory::Conflict,
                    run_id: "r1".to_string(),
                    summary: "old conflict".to_string(),
                }],
                run_identities: BTreeMap::new(),
            }),
            t0,
        );
        assert_eq!(ok_kind, PollOutcomeKind::Succeeded);
        assert!(
            projector
                .format_home_counter_line()
                .contains("conflict_blocked=1")
        );

        let mismatch_kind = projector.apply_poll_result(
            "proj-a",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "proj-other".to_string(),
                live_runs: 0,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: Vec::new(),
                run_identities: BTreeMap::new(),
            }),
            t0 + Duration::from_secs(5),
        );
        assert_eq!(mismatch_kind, PollOutcomeKind::Errored);
        assert_eq!(
            projector.project_state("proj-a").expect("proj-a").health,
            ProjectSyncHealth::Stale
        );

        let counter = projector.format_home_counter_line();
        assert!(counter.contains("active=0"));
        assert!(counter.contains("conflict_blocked=0"));
        assert!(counter.contains("stale=1"));

        let rows = projector.collect_triage_rows(&TriagePageRequest::default());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].category, TriageCategory::Stale);
    }

    #[test]
    fn keyset_cursor_survives_mid_pagination_inserts_and_rejects_filter_mismatch() {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        projector.register_project("p1", now);
        projector.apply_poll_result(
            "p1",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "p1".to_string(),
                live_runs: 4,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: vec![
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r-1".to_string(),
                        summary: "first".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r-2".to_string(),
                        summary: "second".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r-3".to_string(),
                        summary: "third".to_string(),
                    },
                ],
                run_identities: BTreeMap::new(),
            }),
            now,
        );

        let p1 = projector
            .triage_page(&TriagePageRequest {
                max_rows: 1,
                ..TriagePageRequest::default()
            })
            .expect("page 1");
        assert_eq!(p1.rows.len(), 1);
        assert_eq!(p1.rows[0].run_id, "r-1");
        let cursor = p1.cursor.clone().expect("cursor after page 1");

        projector.apply_poll_result(
            "p1",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "p1".to_string(),
                live_runs: 5,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: vec![
                    ProjectExceptionItem {
                        category: TriageCategory::Conflict,
                        run_id: "r-0-new-conflict".to_string(),
                        summary: "inserted ahead".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r-1".to_string(),
                        summary: "first".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r-2".to_string(),
                        summary: "second".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r-3".to_string(),
                        summary: "third".to_string(),
                    },
                ],
                run_identities: BTreeMap::new(),
            }),
            now + Duration::from_secs(5),
        );

        let p2 = projector
            .triage_page(&TriagePageRequest {
                cursor: Some(cursor.clone()),
                max_rows: 10,
                ..TriagePageRequest::default()
            })
            .expect("page 2");
        let ids: Vec<&str> = p2.rows.iter().map(|r| r.run_id.as_str()).collect();
        assert_eq!(ids, vec!["r-2", "r-3"]);

        let mut filtered_req = TriagePageRequest {
            cursor: Some(cursor),
            ..TriagePageRequest::default()
        };
        filtered_req.categories.insert(TriageCategory::Conflict);
        assert!(matches!(
            projector.triage_page(&filtered_req),
            Err(TriageCursorError::InvalidCursor(_))
        ));
    }

    #[test]
    fn pause_release_refuses_cancel_holds_and_stale_estop_epochs() {
        let mut gate = GlobalHoldGate::default();
        assert_eq!(gate.release_pause(1), Err(HoldGateError::HoldNotActive));
        gate.activate(1, HoldMode::Cancel).expect("cancel");
        assert_eq!(
            gate.release_pause(99),
            Err(HoldGateError::CancelHoldNeedsDrain)
        );
        assert!(gate.is_active());
        gate.force_clear_unchecked_for_test();
        gate.activate(2, HoldMode::Pause { estop_epoch: 7 })
            .expect("pause");
        assert_eq!(
            gate.release_pause(7),
            Err(HoldGateError::StaleEstopRelease {
                hold_epoch: 7,
                observed: 7
            })
        );
        assert!(gate.is_active());
        gate.release_pause(8).expect("newer release");
        assert!(!gate.is_active());
        assert_eq!(gate.mode(), None);
    }

    #[test]
    fn class_a_global_hold_gate_enforces_generation_registry_and_health() {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        projector
            .activate_global_hold(1, HoldMode::Cancel)
            .expect("activate gen 1");
        assert!(matches!(
            projector.activate_global_hold(1, HoldMode::Cancel),
            Err(HoldGateError::NonMonotonicGeneration { last: 1, got: 1 })
        ));
        assert!(matches!(
            projector.clear_global_hold(1),
            Err(HoldGateError::EmptyProjectRegistry)
        ));

        projector.register_project("p0", now);
        projector.register_project("p1", now);
        assert!(matches!(
            projector.mark_project_drained(99, "p0"),
            Err(HoldGateError::GenerationMismatch {
                expected: 1,
                got: 99
            })
        ));
        projector.mark_project_drained(1, "p0").expect("drain p0");
        projector.apply_poll_result("p1", ProjectPollResult::TimedOut, now);
        assert!(matches!(
            projector.mark_project_drained(1, "p1"),
            Err(HoldGateError::DegradedProject {
                health: ProjectSyncHealth::Stale,
                ..
            })
        ));
        assert!(matches!(
            projector.clear_global_hold(1),
            Err(HoldGateError::DegradedProject {
                health: ProjectSyncHealth::Stale,
                ..
            })
        ));

        projector.apply_poll_result(
            "p1",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "p1".to_string(),
                live_runs: 0,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: Vec::new(),
                run_identities: BTreeMap::new(),
            }),
            now + Duration::from_secs(10),
        );
        projector
            .mark_project_drained(1, "p1")
            .expect("drain recovered p1");
        assert!(matches!(
            projector.clear_global_hold(2),
            Err(HoldGateError::GenerationMismatch {
                expected: 1,
                got: 2
            })
        ));
        projector.clear_global_hold(1).expect("clear gen 1");
        assert!(!projector.hold_gate().is_active());
    }

    #[tokio::test]
    async fn watch_hint_schedules_only_target_project_and_never_mutates_snapshot_truth() {
        let t0 = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig {
            project_timeout: Duration::from_millis(100),
            active_interval: Duration::from_secs(5),
            idle_initial_backoff: Duration::from_secs(15),
            idle_max_backoff: Duration::from_secs(120),
            ..FleetProjectorConfig::default()
        });
        projector.register_project("proj-a", t0);
        projector.register_project("proj-b", t0);

        let mut lock_stuck = BTreeSet::new();
        lock_stuck.insert("proj-a".to_string());
        let fetcher = SyntheticFleetFetcher {
            hanging_projects: BTreeSet::new(),
            lock_stuck_projects: lock_stuck,
            active_projects: BTreeSet::new(),
            fast_delay: Duration::from_millis(2),
            call_counts: Mutex::new(BTreeMap::new()),
        };

        let r1 = projector.poll_due_projects(&fetcher, t0).await;
        assert_eq!(r1.succeeded, 1);
        assert_eq!(r1.errored, 1);
        assert_eq!(
            projector.project_state("proj-a").expect("proj-a").health,
            ProjectSyncHealth::LockStuck
        );
        assert_eq!(
            projector.project_state("proj-b").expect("proj-b").health,
            ProjectSyncHealth::Healthy
        );

        let hint_time = t0 + Duration::from_secs(1);
        assert!(projector.apply_watch_hint(WatchRefreshHint {
            project_id: "proj-a".to_string(),
            event_kind: "run.done".to_string(),
            received_at: hint_time,
        }));
        assert_eq!(
            projector.project_state("proj-a").expect("proj-a").health,
            ProjectSyncHealth::LockStuck
        );
        assert_eq!(
            projector.due_project_ids(hint_time),
            vec!["proj-a".to_string()]
        );

        projector.record_watch_stream_error();
        assert_eq!(projector.watch_stream_errors(), 1);
        assert_eq!(
            projector.due_project_ids(hint_time),
            vec!["proj-a".to_string()]
        );
    }

    #[test]
    fn idle_exponential_backoff_caps_at_max_and_concurrency_clamps_to_4_8() {
        let cfg = FleetProjectorConfig {
            max_concurrency: 1,
            ..FleetProjectorConfig::default()
        };
        assert_eq!(cfg.bounded_concurrency(), 4);
        let cfg_hi = FleetProjectorConfig {
            max_concurrency: 64,
            ..FleetProjectorConfig::default()
        };
        assert_eq!(cfg_hi.bounded_concurrency(), 8);

        assert_eq!(cfg.idle_backoff_for_streak(1), Duration::from_secs(15));
        assert_eq!(cfg.idle_backoff_for_streak(2), Duration::from_secs(30));
        assert_eq!(cfg.idle_backoff_for_streak(3), Duration::from_secs(60));
        assert_eq!(cfg.idle_backoff_for_streak(4), Duration::from_secs(120));
        assert_eq!(cfg.idle_backoff_for_streak(8), Duration::from_secs(120));
    }

    #[test]
    fn triage_orders_exceptions_strictly_by_priority() {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        for pid in ["p-stale", "p-lock", "p-main"] {
            projector.register_project(pid, now);
        }

        projector.apply_poll_result("p-stale", ProjectPollResult::TimedOut, now);
        projector.apply_poll_result(
            "p-lock",
            ProjectPollResult::Err(ProjectFetchError::LockStuck("lock busy".to_string())),
            now,
        );
        projector.apply_poll_result(
            "p-main",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "p-main".to_string(),
                live_runs: 4,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: vec![
                    ProjectExceptionItem {
                        category: TriageCategory::ReadyToMerge,
                        run_id: "r-ready".to_string(),
                        summary: "ready".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r-human".to_string(),
                        summary: "needs approval".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::Blocked,
                        run_id: "r-blocked".to_string(),
                        summary: "gate blocked".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::Conflict,
                        run_id: "r-conflict".to_string(),
                        summary: "path overlap".to_string(),
                    },
                ],
                run_identities: BTreeMap::new(),
            }),
            now,
        );

        let page = projector
            .triage_page(&TriagePageRequest::default())
            .expect("triage page");
        let categories: Vec<TriageCategory> = page.rows.iter().map(|r| r.category).collect();
        assert_eq!(
            categories,
            vec![
                TriageCategory::Conflict,
                TriageCategory::Blocked,
                TriageCategory::NeedsYou,
                TriageCategory::ReadyToMerge,
                TriageCategory::Stale,
                TriageCategory::LockStuck,
            ]
        );
        let counter = projector.format_home_counter_line();
        assert!(counter.len() <= HOME_COUNTER_MAX_BYTES);
        assert!(counter.contains("fleet=3"));
        assert!(counter.contains("conflict_blocked=2"));
        assert!(counter.contains("stale=2"));
    }

    fn verify_s8_byte_budget_266b_rows(guards: ProjectorGuards) -> Result<(), String> {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        projector.guards = guards;

        let mut items = Vec::new();
        for i in 0..25 {
            let run_id = format!("r{i:03}");
            let probe = TriageRow {
                category: TriageCategory::Conflict,
                project_id: "p8".to_string(),
                run_id: run_id.clone(),
                summary: String::new(),
                truncated: false,
            };
            let base_len = serde_json::to_vec(&probe).expect("serialize probe").len();
            let pad_len = 266usize.saturating_sub(base_len);
            let summary = "x".repeat(pad_len);
            let exact_row = TriageRow {
                summary: summary.clone(),
                ..probe
            };
            assert_eq!(serde_json::to_vec(&exact_row).expect("row").len(), 266);
            items.push(ProjectExceptionItem {
                category: TriageCategory::Conflict,
                run_id,
                summary,
            });
        }

        projector.register_project("p8", now);
        projector.apply_poll_result(
            "p8",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "p8".to_string(),
                live_runs: 25,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: items,
                run_identities: BTreeMap::new(),
            }),
            now,
        );

        let mut cursor = None;
        let mut collected = 0usize;
        let mut page_sizes = Vec::new();
        loop {
            let page = projector
                .triage_page(&TriagePageRequest {
                    cursor: cursor.clone(),
                    ..TriagePageRequest::default()
                })
                .map_err(|e| e.to_string())?;
            let bytes = serde_json::to_vec(&page).expect("serialize page").len();
            if bytes > TRIAGE_PAGE_MAX_BYTES {
                return Err(format!(
                    "S8 byte budget exceeded: {bytes} > {TRIAGE_PAGE_MAX_BYTES}"
                ));
            }
            if page.rows.len() > TRIAGE_PAGE_MAX_ROWS {
                return Err(format!(
                    "row cap exceeded: {} > {TRIAGE_PAGE_MAX_ROWS}",
                    page.rows.len()
                ));
            }
            page_sizes.push(page.rows.len());
            collected += page.rows.len();
            match page.cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }

        if collected != 25 {
            return Err(format!(
                "expected all 25 rows across pages, got {collected}"
            ));
        }
        if page_sizes.first().copied() != Some(15) {
            return Err(format!(
                "expected first page to hold 15 worst-case 266B rows, got {page_sizes:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn s8_worst_case_266b_rows_paginate_at_15_rows_within_4096_bytes() {
        verify_s8_byte_budget_266b_rows(ProjectorGuards::default())
            .expect("S8 4,096 B pagination must pass");
    }

    #[test]
    fn disable_to_fail_ignoring_byte_budget_breaks_s8() {
        assert!(
            verify_s8_byte_budget_266b_rows(ProjectorGuards {
                ignore_byte_budget: true,
                ..ProjectorGuards::default()
            })
            .is_err()
        );
    }

    #[test]
    fn oversized_multibyte_utf8_row_makes_minimum_one_row_progress_without_panic() {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        projector.register_project("proj:utf8", now);

        let huge_summary = "한글충돌경고🚀\"quote\"\\slash\n".repeat(400);
        projector.apply_poll_result(
            "proj:utf8",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "proj:utf8".to_string(),
                live_runs: 2,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: vec![
                    ProjectExceptionItem {
                        category: TriageCategory::Conflict,
                        run_id: "r:01".to_string(),
                        summary: huge_summary,
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::NeedsYou,
                        run_id: "r:02".to_string(),
                        summary: "short follow-up".to_string(),
                    },
                ],
                run_identities: BTreeMap::new(),
            }),
            now,
        );

        let p1 = projector
            .triage_page(&TriagePageRequest::default())
            .expect("page 1");
        let p1_bytes = serde_json::to_vec(&p1).expect("p1 json").len();
        assert!(p1_bytes <= TRIAGE_PAGE_MAX_BYTES);
        assert_eq!(p1.rows.len(), 1);
        assert!(p1.rows[0].truncated);
        assert!(p1.cursor.is_some());

        let p2 = projector
            .triage_page(&TriagePageRequest {
                cursor: p1.cursor,
                ..TriagePageRequest::default()
            })
            .expect("page 2");
        let p2_bytes = serde_json::to_vec(&p2).expect("p2 json").len();
        assert!(p2_bytes <= TRIAGE_PAGE_MAX_BYTES);
        assert_eq!(p2.rows.len(), 1);
        assert!(!p2.rows[0].truncated);
        assert_eq!(p2.rows[0].run_id, "r:02");
        assert_eq!(p2.cursor, None);

        assert!(matches!(
            projector.triage_page(&TriagePageRequest {
                cursor: Some("bad-cursor".to_string()),
                ..TriagePageRequest::default()
            }),
            Err(TriageCursorError::InvalidCursor(_))
        ));
    }

    #[test]
    fn small_rows_respect_secondary_max_rows_20_cap() {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        projector.register_project("proj-many", now);

        let exceptions = (0..35)
            .map(|i| ProjectExceptionItem {
                category: TriageCategory::ReadyToMerge,
                run_id: format!("r-{i:02}"),
                summary: "ok".to_string(),
            })
            .collect();
        projector.apply_poll_result(
            "proj-many",
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: "proj-many".to_string(),
                live_runs: 35,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions,
                run_identities: BTreeMap::new(),
            }),
            now,
        );

        let p1 = projector
            .triage_page(&TriagePageRequest::default())
            .expect("page 1");
        assert_eq!(p1.rows.len(), 20);
        assert!(p1.cursor.is_some());
        assert!(serde_json::to_vec(&p1).expect("p1 json").len() <= TRIAGE_PAGE_MAX_BYTES);

        let p2 = projector
            .triage_page(&TriagePageRequest {
                cursor: p1.cursor,
                ..TriagePageRequest::default()
            })
            .expect("page 2");
        assert_eq!(p2.rows.len(), 15);
        assert_eq!(p2.cursor, None);
    }

    #[test]
    fn non_ascii_utf8_project_and_run_ids_paginate_losslessly_without_loops() {
        let now = Instant::now();
        let mut projector = FleetProjector::new(FleetProjectorConfig::default());
        let pid_a = "프로젝트-가:1";
        let pid_b = "프로젝트-나:2";
        projector.register_project(pid_a, now);
        projector.register_project(pid_b, now);

        projector.apply_poll_result(
            pid_a,
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: pid_a.to_string(),
                live_runs: 2,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: vec![
                    ProjectExceptionItem {
                        category: TriageCategory::Conflict,
                        run_id: "작업-1🚀".to_string(),
                        summary: "충돌 1".to_string(),
                    },
                    ProjectExceptionItem {
                        category: TriageCategory::Conflict,
                        run_id: "작업-2🚀".to_string(),
                        summary: "충돌 2".to_string(),
                    },
                ],
                run_identities: BTreeMap::new(),
            }),
            now,
        );
        projector.apply_poll_result(
            pid_b,
            ProjectPollResult::Ok(ProjectBoardSnapshot {
                project_id: pid_b.to_string(),
                live_runs: 1,
                queued_runs: 0,
                live_run_refs: Vec::new(),
                exceptions: vec![ProjectExceptionItem {
                    category: TriageCategory::Conflict,
                    run_id: "작업-3🚀".to_string(),
                    summary: "충돌 3".to_string(),
                }],
                run_identities: BTreeMap::new(),
            }),
            now,
        );

        let mut cursor = None;
        let mut seen = Vec::new();
        for _ in 0..10 {
            let page = projector
                .triage_page(&TriagePageRequest {
                    cursor: cursor.clone(),
                    max_rows: 1,
                    ..TriagePageRequest::default()
                })
                .expect("non-ascii keyset page");
            assert_eq!(page.rows.len(), 1);
            seen.push((page.rows[0].project_id.clone(), page.rows[0].run_id.clone()));
            match page.cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }

        assert_eq!(
            seen,
            vec![
                (pid_a.to_string(), "작업-1🚀".to_string()),
                (pid_a.to_string(), "작업-2🚀".to_string()),
                (pid_b.to_string(), "작업-3🚀".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn cancelling_poll_due_projects_releases_unapplied_in_flight_claims_and_hints() {
        let t0 = Instant::now();
        let mut single = FleetProjector::new(FleetProjectorConfig {
            project_timeout: Duration::from_secs(5),
            ..FleetProjectorConfig::default()
        });
        single.register_project("proj-hang", t0);
        let mut hanging = BTreeSet::new();
        hanging.insert("proj-hang".to_string());
        let slow_fetcher = SyntheticFleetFetcher {
            hanging_projects: hanging.clone(),
            lock_stuck_projects: BTreeSet::new(),
            active_projects: BTreeSet::new(),
            fast_delay: Duration::from_millis(2),
            call_counts: Mutex::new(BTreeMap::new()),
        };

        let cancelled = tokio::time::timeout(
            Duration::from_millis(30),
            single.poll_due_projects(&slow_fetcher, t0),
        )
        .await;
        assert!(cancelled.is_err());
        assert!(
            !single
                .project_state("proj-hang")
                .expect("proj-hang")
                .in_flight
        );
        assert_eq!(single.due_project_ids(t0), vec!["proj-hang".to_string()]);

        let fast_fetcher = SyntheticFleetFetcher {
            hanging_projects: BTreeSet::new(),
            lock_stuck_projects: BTreeSet::new(),
            active_projects: BTreeSet::new(),
            fast_delay: Duration::from_millis(2),
            call_counts: Mutex::new(BTreeMap::new()),
        };
        let recovered = single.poll_due_projects(&fast_fetcher, t0).await;
        assert_eq!(recovered.succeeded, 1);

        let shared = SharedFleetProjector::new(FleetProjectorConfig {
            project_timeout: Duration::from_secs(5),
            ..FleetProjectorConfig::default()
        });
        shared.with_projector(|p| {
            p.register_project("proj-hang", t0 + Duration::from_secs(60));
            p.apply_watch_hint(WatchRefreshHint {
                project_id: "proj-hang".to_string(),
                event_kind: "run.updated".to_string(),
                received_at: t0,
            });
        });

        let cancelled_shared = tokio::time::timeout(
            Duration::from_millis(30),
            shared.poll_due_projects(&slow_fetcher, t0),
        )
        .await;
        assert!(cancelled_shared.is_err());
        shared.with_projector(|p| {
            let st = p.project_state("proj-hang").expect("proj-hang");
            assert!(!st.in_flight);
            assert!(st.refresh_hint_pending);
            assert_eq!(p.due_project_ids(t0), vec!["proj-hang".to_string()]);
        });

        let recovered_shared = shared.poll_due_projects(&fast_fetcher, t0).await;
        assert_eq!(recovered_shared.succeeded, 1);
    }

    #[test]
    fn hold_gate_scalars_cover_boundaries_and_hold_transitions() {
        use crate::hold_gate_scalars::*;

        assert!(!can_activate_generation(0, 0));
        assert!(can_activate_generation(0, 1));
        assert!(!can_activate_generation(1, 1));
        assert!(!can_activate_generation(u64::MAX, 0));
        assert!(!can_activate_generation(u64::MAX, u64::MAX));
        assert!(can_activate_generation(u64::MAX - 1, u64::MAX));

        assert!(should_record_estop_observation(false, 0, 0));
        assert!(!should_record_estop_observation(true, 0, 0));
        assert!(!should_record_estop_observation(true, u64::MAX, u64::MAX));
        assert!(should_record_estop_observation(
            true,
            u64::MAX - 1,
            u64::MAX
        ));

        assert!(should_apply_estop_observation(
            false, 0, false, false, false, 0
        ));
        assert!(!should_apply_estop_observation(
            true, 5, true, false, true, 4
        ));
        assert!(should_apply_estop_observation(
            true, 5, true, false, true, 5
        ));
        assert!(!should_apply_estop_observation(
            true, 5, true, true, true, 5
        ));
        assert!(!should_apply_estop_observation(
            true, 5, false, false, true, 5
        ));
        assert!(should_apply_estop_observation(
            true,
            u64::MAX - 1,
            false,
            true,
            false,
            u64::MAX
        ));

        assert_eq!(
            classify_pause_release(HOLD_MODE_NONE, 0, u64::MAX),
            PAUSE_RELEASE_ERR_NOT_ACTIVE
        );
        assert_eq!(
            classify_pause_release(99, 0, u64::MAX),
            PAUSE_RELEASE_ERR_NOT_ACTIVE
        );
        assert_eq!(
            classify_pause_release(HOLD_MODE_CANCEL, 0, u64::MAX),
            PAUSE_RELEASE_ERR_CANCEL_NEEDS_DRAIN
        );
        assert_eq!(
            classify_pause_release(HOLD_MODE_PAUSE, u64::MAX, u64::MAX),
            PAUSE_RELEASE_ERR_STALE_ESTOP
        );
        assert_eq!(
            classify_pause_release(HOLD_MODE_PAUSE, 7, 6),
            PAUSE_RELEASE_ERR_STALE_ESTOP
        );
        assert_eq!(
            classify_pause_release(HOLD_MODE_PAUSE, u64::MAX - 1, u64::MAX),
            PAUSE_RELEASE_OK
        );

        let mut gate = GlobalHoldGate::default();
        assert!(gate.note_estop_observation(true, 5));
        assert!(!gate.note_estop_observation(true, 4));
        assert!(!gate.note_estop_observation(false, 5));
        gate.activate(1, HoldMode::Cancel).expect("cancel");
        assert!(!gate.note_estop_observation(true, 5));
        let mut reg = BTreeMap::new();
        reg.insert("p0".to_string(), ProjectSyncHealth::Healthy);
        gate.mark_project_drained(1, "p0", ProjectSyncHealth::Healthy)
            .expect("drain");
        gate.clear(1, &reg).expect("clear");
        assert!(gate.note_estop_observation(true, 5));
        gate.activate(
            2,
            HoldMode::Pause {
                estop_epoch: u64::MAX - 1,
            },
        )
        .expect("max-1");
        assert_eq!(
            gate.release_pause(u64::MAX - 1),
            Err(HoldGateError::StaleEstopRelease {
                hold_epoch: u64::MAX - 1,
                observed: u64::MAX - 1,
            })
        );
        gate.release_pause(u64::MAX).expect("max release");
    }
}
