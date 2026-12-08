use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Semaphore;

/// Schema identifier for exception-first fleet triage pages.
pub const FLEET_TRIAGE_SCHEMA: &str = "afdesk.fleet-triage/1";

/// Strict serialized UTF-8 byte ceiling per fleet triage page (`<= 4,096 B`).
pub const TRIAGE_PAGE_MAX_BYTES: usize = 4_096;

/// Minimum serialized UTF-8 byte budget clamped to ensure envelope + 1 truncated row always fits.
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

/// Snapshot returned by a per-project independent `af status --project <pid> --board` fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectBoardSnapshot {
    /// Unique project identifier.
    pub project_id: String,
    /// Number of currently live runs in this project.
    pub live_runs: usize,
    /// Number of queued requests awaiting admission in this project.
    pub queued_runs: usize,
    /// Exception items observed in this project's board snapshot.
    pub exceptions: Vec<ProjectExceptionItem>,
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
    /// Timestamp of the last completed refresh attempt.
    pub last_polled_at: Option<Instant>,
}

/// Metrics returned after executing one bounded incremental poll cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollCycleReport {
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
    /// Optional continuation cursor returned by a previous page (`v1:<offset>`).
    pub cursor: Option<String>,
    /// Optional project filter.
    pub project_id: Option<String>,
    /// Optional category filter (empty means all categories).
    pub categories: BTreeSet<TriageCategory>,
    /// Requested byte budget (clamped to `<= 4,096 B`).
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
    /// Continuation cursor when more rows follow, or `None` on the final page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Error returned when a malformed triage pagination cursor is supplied.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TriageCursorError {
    /// Cursor did not match `v1:<usize>`.
    #[error("invalid triage cursor: {0}")]
    InvalidCursor(String),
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

#[derive(Debug, Clone, Copy, Default)]
struct ProjectorGuards {
    stuck_blocks_all: bool,
    ignore_byte_budget: bool,
}

/// Class A hybrid N=50 incremental fleet projector and exception-first triage paginator.
#[derive(Debug, Clone)]
pub struct FleetProjector {
    config: FleetProjectorConfig,
    projects: BTreeMap<String, ProjectedProjectState>,
    watch_stream_errors: u64,
    guards: ProjectorGuards,
}

impl FleetProjector {
    /// Creates a new fleet projector with the given configuration.
    pub fn new(config: FleetProjectorConfig) -> Self {
        Self {
            config,
            projects: BTreeMap::new(),
            watch_stream_errors: 0,
            guards: ProjectorGuards::default(),
        }
    }

    /// Returns the projector configuration.
    pub fn config(&self) -> FleetProjectorConfig {
        self.config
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
    pub fn record_watch_stream_error(&mut self) {
        self.watch_stream_errors = self.watch_stream_errors.saturating_add(1);
    }

    /// Returns the cumulative count of recorded global watch stream errors.
    pub fn watch_stream_errors(&self) -> u64 {
        self.watch_stream_errors
    }

    /// Returns the project IDs currently due for refresh at `now`.
    pub fn due_project_ids(&self, now: Instant) -> Vec<String> {
        self.projects
            .values()
            .filter(|p| p.refresh_hint_pending || p.next_due_at <= now)
            .map(|p| p.project_id.clone())
            .collect()
    }

    /// Polls all due projects independently with bounded concurrency (`4..=8`) and per-project timeouts.
    pub async fn poll_due_projects<F>(&mut self, fetcher: &F, now: Instant) -> PollCycleReport
    where
        F: ProjectSnapshotFetcher + ?Sized,
    {
        let due = self.due_project_ids(now);
        if due.is_empty() {
            return PollCycleReport {
                polled: 0,
                succeeded: 0,
                timed_out: 0,
                errored: 0,
                peak_in_flight: 0,
            };
        }

        if self.guards.stuck_blocks_all {
            return self.poll_sequential_blocking_for_test(fetcher, due).await;
        }

        let concurrency = self.config.bounded_concurrency();
        let timeout = self.config.project_timeout;
        let semaphore = Arc::new(Semaphore::new(concurrency));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let peak_in_flight = Arc::new(AtomicUsize::new(0));

        let mut tasks = FuturesUnordered::new();
        for pid in due {
            let sem = Arc::clone(&semaphore);
            let active_counter = Arc::clone(&in_flight);
            let peak_counter = Arc::clone(&peak_in_flight);
            tasks.push(async move {
                let result = match sem.acquire_owned().await {
                    Ok(_permit) => {
                        let _guard = InFlightGuard::enter(active_counter, &peak_counter);
                        match tokio::time::timeout(
                            timeout,
                            fetcher.fetch_project_snapshot(pid.clone()),
                        )
                        .await
                        {
                            Ok(Ok(snapshot)) => FetchOutcome::Ok(snapshot),
                            Ok(Err(err)) => FetchOutcome::Err(err),
                            Err(_) => FetchOutcome::TimedOut,
                        }
                    }
                    Err(_) => FetchOutcome::Err(ProjectFetchError::CommandFailed(
                        "poll semaphore closed".to_string(),
                    )),
                };
                (pid, result, Instant::now())
            });
        }

        let mut report = PollCycleReport {
            polled: 0,
            succeeded: 0,
            timed_out: 0,
            errored: 0,
            peak_in_flight: 0,
        };

        while let Some((pid, outcome, finished_at)) = tasks.next().await {
            report.polled += 1;
            self.apply_fetch_outcome(&pid, outcome, finished_at, &mut report);
        }

        report.peak_in_flight = peak_in_flight.load(Ordering::SeqCst);
        report
    }

    async fn poll_sequential_blocking_for_test<F>(
        &mut self,
        fetcher: &F,
        due: Vec<String>,
    ) -> PollCycleReport
    where
        F: ProjectSnapshotFetcher + ?Sized,
    {
        let mut report = PollCycleReport {
            polled: 0,
            succeeded: 0,
            timed_out: 0,
            errored: 0,
            peak_in_flight: 1,
        };
        for pid in due {
            report.polled += 1;
            let outcome = match tokio::time::timeout(
                self.config.project_timeout,
                fetcher.fetch_project_snapshot(pid.clone()),
            )
            .await
            {
                Ok(Ok(snapshot)) => FetchOutcome::Ok(snapshot),
                Ok(Err(err)) => FetchOutcome::Err(err),
                Err(_) => FetchOutcome::TimedOut,
            };
            let stop = matches!(outcome, FetchOutcome::TimedOut | FetchOutcome::Err(_));
            self.apply_fetch_outcome(&pid, outcome, Instant::now(), &mut report);
            if stop {
                break;
            }
        }
        report
    }

    fn apply_fetch_outcome(
        &mut self,
        project_id: &str,
        outcome: FetchOutcome,
        finished_at: Instant,
        report: &mut PollCycleReport,
    ) {
        let Some(entry) = self.projects.get_mut(project_id) else {
            return;
        };
        entry.refresh_hint_pending = false;
        entry.last_polled_at = Some(finished_at);

        match outcome {
            FetchOutcome::Ok(snapshot) => {
                report.succeeded += 1;
                entry.health = ProjectSyncHealth::Healthy;
                entry.last_error = None;
                entry.consecutive_failures = 0;
                if snapshot.is_active() {
                    entry.idle_streak = 0;
                    entry.next_due_at = finished_at + self.config.active_interval;
                } else {
                    entry.idle_streak = entry.idle_streak.saturating_add(1);
                    entry.next_due_at =
                        finished_at + self.config.idle_backoff_for_streak(entry.idle_streak);
                }
                entry.snapshot = Some(snapshot);
            }
            FetchOutcome::TimedOut => {
                report.timed_out += 1;
                entry.health = ProjectSyncHealth::Stale;
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                entry.last_error = Some(format!(
                    "snapshot timed out after {}ms",
                    self.config.project_timeout.as_millis()
                ));
                entry.next_due_at = finished_at + self.config.degraded_retry_interval;
            }
            FetchOutcome::Err(err) => {
                report.errored += 1;
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                entry.health = match err {
                    ProjectFetchError::LockStuck(_) => ProjectSyncHealth::LockStuck,
                    ProjectFetchError::CommandFailed(_) => ProjectSyncHealth::Stale,
                };
                entry.last_error = Some(err.to_string());
                entry.next_due_at = finished_at + self.config.degraded_retry_interval;
            }
        }
    }

    /// Formats a constant-size (`<= 256 B`) Home `[Turn Context]` counter line without panicking.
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

    /// Collects all exception rows ordered by `conflict/blocked > needs_you > ready_to_merge > stale/lock_stuck`.
    pub fn collect_triage_rows(&self, request: &TriagePageRequest) -> Vec<TriageRow> {
        let mut rows = Vec::new();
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
                    rows.push(TriageRow {
                        category,
                        project_id: state.project_id.clone(),
                        run_id: "_project".to_string(),
                        summary: state
                            .last_error
                            .clone()
                            .unwrap_or_else(|| "project snapshot stale".to_string()),
                        truncated: false,
                    });
                }
            }

            if let Some(snap) = &state.snapshot {
                for item in &snap.exceptions {
                    if !request.categories.is_empty()
                        && !request.categories.contains(&item.category)
                    {
                        continue;
                    }
                    rows.push(TriageRow {
                        category: item.category,
                        project_id: state.project_id.clone(),
                        run_id: item.run_id.clone(),
                        summary: item.summary.clone(),
                        truncated: false,
                    });
                }
            }
        }

        rows.sort_by(|a, b| {
            a.category
                .priority_rank()
                .cmp(&b.category.priority_rank())
                .then_with(|| a.project_id.cmp(&b.project_id))
                .then_with(|| a.run_id.cmp(&b.run_id))
                .then_with(|| a.summary.cmp(&b.summary))
        });
        rows
    }

    /// Returns one exception-first triage page strictly bounded to `<= 4,096 B` and `<= 20` rows with minimum 1-row progress.
    pub fn triage_page(
        &self,
        request: &TriagePageRequest,
    ) -> Result<FleetTriagePage, TriageCursorError> {
        let start_offset = parse_triage_cursor(request.cursor.as_deref())?;
        let all_rows = self.collect_triage_rows(request);
        let total = all_rows.len();

        let max_bytes = request
            .max_bytes
            .clamp(TRIAGE_PAGE_MIN_BYTES, TRIAGE_PAGE_MAX_BYTES);
        let max_rows = request.max_rows.clamp(1, TRIAGE_PAGE_MAX_ROWS);

        if start_offset >= total {
            return Ok(FleetTriagePage {
                schema: FLEET_TRIAGE_SCHEMA.to_string(),
                total,
                rows: Vec::new(),
                next_cursor: None,
            });
        }

        let remaining = &all_rows[start_offset..];
        let mut selected: Vec<TriageRow> = Vec::new();

        for (rel_idx, row) in remaining.iter().enumerate() {
            if selected.len() >= max_rows {
                break;
            }
            let next_offset = start_offset + rel_idx + 1;
            let has_more = next_offset < total;
            let candidate_cursor = has_more.then(|| encode_triage_cursor(next_offset));

            if self.guards.ignore_byte_budget {
                selected.push(row.clone());
                continue;
            }

            selected.push(row.clone());
            let page_len = serialized_page_len(total, &selected, candidate_cursor.as_deref());
            if page_len <= max_bytes {
                continue;
            }

            if selected.len() > 1 {
                selected.pop();
                break;
            }

            let fitted =
                fit_single_row_to_budget(row, total, candidate_cursor.as_deref(), max_bytes);
            selected[0] = fitted;
            break;
        }

        let next_offset = start_offset + selected.len();
        let next_cursor = (next_offset < total).then(|| encode_triage_cursor(next_offset));

        Ok(FleetTriagePage {
            schema: FLEET_TRIAGE_SCHEMA.to_string(),
            total,
            rows: selected,
            next_cursor,
        })
    }
}

enum FetchOutcome {
    Ok(ProjectBoardSnapshot),
    Err(ProjectFetchError),
    TimedOut,
}

fn encode_triage_cursor(offset: usize) -> String {
    format!("v1:{offset}")
}

fn parse_triage_cursor(cursor: Option<&str>) -> Result<usize, TriageCursorError> {
    let Some(raw) = cursor else {
        return Ok(0);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    let Some(num) = trimmed.strip_prefix("v1:") else {
        return Err(TriageCursorError::InvalidCursor(raw.to_string()));
    };
    num.parse::<usize>()
        .map_err(|_| TriageCursorError::InvalidCursor(raw.to_string()))
}

fn serialized_page_len(total: usize, rows: &[TriageRow], next_cursor: Option<&str>) -> usize {
    #[derive(Serialize)]
    struct PageView<'a> {
        schema: &'static str,
        total: usize,
        rows: &'a [TriageRow],
        #[serde(skip_serializing_if = "Option::is_none")]
        next_cursor: Option<&'a str>,
    }

    let view = PageView {
        schema: FLEET_TRIAGE_SCHEMA,
        total,
        rows,
        next_cursor,
    };
    serde_json::to_vec(&view)
        .map(|v| v.len())
        .unwrap_or(usize::MAX)
}

fn fit_single_row_to_budget(
    original: &TriageRow,
    total: usize,
    next_cursor: Option<&str>,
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
        let len = serialized_page_len(total, std::slice::from_ref(&row), next_cursor);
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
    if serialized_page_len(total, std::slice::from_ref(&row), next_cursor) <= max_bytes {
        return row;
    }

    row.summary.clear();
    let orig_run_id = row.run_id.clone();
    let mut r_limit = orig_run_id.len();
    while serialized_page_len(total, std::slice::from_ref(&row), next_cursor) > max_bytes
        && r_limit > 0
    {
        r_limit /= 2;
        row.run_id = truncate_utf8_with_ellipsis(&orig_run_id, r_limit);
    }

    let orig_pid = row.project_id.clone();
    let mut p_limit = orig_pid.len();
    while serialized_page_len(total, std::slice::from_ref(&row), next_cursor) > max_bytes
        && p_limit > 0
    {
        p_limit /= 2;
        row.project_id = truncate_utf8_with_ellipsis(&orig_pid, p_limit);
    }

    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct SyntheticFleetFetcher {
        hanging_projects: BTreeSet<String>,
        lock_stuck_projects: BTreeSet<String>,
        active_projects: BTreeSet<String>,
        fast_delay: Duration,
        completed_order: Mutex<Vec<String>>,
    }

    impl ProjectSnapshotFetcher for SyntheticFleetFetcher {
        fn fetch_project_snapshot<'a>(
            &'a self,
            project_id: String,
        ) -> Pin<
            Box<dyn Future<Output = Result<ProjectBoardSnapshot, ProjectFetchError>> + Send + 'a>,
        > {
            Box::pin(async move {
                if self.hanging_projects.contains(&project_id) {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                tokio::time::sleep(self.fast_delay).await;
                if self.lock_stuck_projects.contains(&project_id) {
                    return Err(ProjectFetchError::LockStuck(format!(
                        "{project_id} ledger lock held"
                    )));
                }
                self.completed_order
                    .lock()
                    .expect("completed lock")
                    .push(project_id.clone());
                let is_active = self.active_projects.contains(&project_id);
                Ok(ProjectBoardSnapshot {
                    project_id,
                    live_runs: usize::from(is_active),
                    queued_runs: 0,
                    exceptions: Vec::new(),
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
            completed_order: Mutex::new(Vec::new()),
        };

        let report = projector.poll_due_projects(&fetcher, now).await;
        if report.succeeded != 49 || report.timed_out != 1 {
            return Err(format!(
                "expected 49 succeeded and 1 timed_out, got {report:?}"
            ));
        }
        let completed_count = fetcher
            .completed_order
            .lock()
            .expect("completed lock")
            .len();
        if completed_count != 49 {
            return Err(format!(
                "expected 49 completed fast projects, got {completed_count}"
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

        let active_p = projector.project_state("proj-01").expect("proj-01");
        let idle_p = projector.project_state("proj-02").expect("proj-02");
        if active_p.idle_streak != 0 || idle_p.idle_streak != 1 {
            return Err(format!(
                "expected active streak 0 and idle streak 1, got {} and {}",
                active_p.idle_streak, idle_p.idle_streak
            ));
        }
        let active_delta = active_p
            .next_due_at
            .saturating_duration_since(active_p.last_polled_at.expect("polled"));
        let idle_delta = idle_p
            .next_due_at
            .saturating_duration_since(idle_p.last_polled_at.expect("polled"));
        if active_delta != Duration::from_secs(5) || idle_delta != Duration::from_secs(15) {
            return Err(format!(
                "unexpected schedule intervals active={active_delta:?} idle={idle_delta:?}"
            ));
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
        assert!(
            elapsed < Duration::from_secs(2),
            "1 stuck repo must not serialize the remaining 49 repos: elapsed={elapsed:?}"
        );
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
            completed_order: Mutex::new(Vec::new()),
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

        if let Some(st) = projector.projects.get_mut("p-stale") {
            st.health = ProjectSyncHealth::Stale;
            st.last_error = Some("timed out".to_string());
        }
        if let Some(st) = projector.projects.get_mut("p-lock") {
            st.health = ProjectSyncHealth::LockStuck;
            st.last_error = Some("lock busy".to_string());
        }
        if let Some(st) = projector.projects.get_mut("p-main") {
            st.snapshot = Some(ProjectBoardSnapshot {
                project_id: "p-main".to_string(),
                live_runs: 4,
                queued_runs: 0,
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
            });
        }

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
            let run_id = format!("run-{i:04}");
            let probe = TriageRow {
                category: TriageCategory::Conflict,
                project_id: "proj-s8".to_string(),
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

        projector.register_project("proj-s8", now);
        projector
            .projects
            .get_mut("proj-s8")
            .expect("proj-s8")
            .snapshot = Some(ProjectBoardSnapshot {
            project_id: "proj-s8".to_string(),
            live_runs: 25,
            queued_runs: 0,
            exceptions: items,
        });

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
            match page.next_cursor {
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
        projector.register_project("proj-utf8", now);

        let huge_summary = "한글충돌경고🚀\"quote\"\\slash\n".repeat(400);
        projector
            .projects
            .get_mut("proj-utf8")
            .expect("proj-utf8")
            .snapshot = Some(ProjectBoardSnapshot {
            project_id: "proj-utf8".to_string(),
            live_runs: 2,
            queued_runs: 0,
            exceptions: vec![
                ProjectExceptionItem {
                    category: TriageCategory::Conflict,
                    run_id: "r-01".to_string(),
                    summary: huge_summary,
                },
                ProjectExceptionItem {
                    category: TriageCategory::NeedsYou,
                    run_id: "r-02".to_string(),
                    summary: "short follow-up".to_string(),
                },
            ],
        });

        let p1 = projector
            .triage_page(&TriagePageRequest::default())
            .expect("page 1");
        let p1_bytes = serde_json::to_vec(&p1).expect("p1 json").len();
        assert!(p1_bytes <= TRIAGE_PAGE_MAX_BYTES);
        assert_eq!(p1.rows.len(), 1);
        assert!(p1.rows[0].truncated);
        assert_eq!(p1.next_cursor.as_deref(), Some("v1:1"));

        let p2 = projector
            .triage_page(&TriagePageRequest {
                cursor: p1.next_cursor,
                ..TriagePageRequest::default()
            })
            .expect("page 2");
        let p2_bytes = serde_json::to_vec(&p2).expect("p2 json").len();
        assert!(p2_bytes <= TRIAGE_PAGE_MAX_BYTES);
        assert_eq!(p2.rows.len(), 1);
        assert!(!p2.rows[0].truncated);
        assert_eq!(p2.rows[0].run_id, "r-02");
        assert_eq!(p2.next_cursor, None);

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
        projector
            .projects
            .get_mut("proj-many")
            .expect("proj-many")
            .snapshot = Some(ProjectBoardSnapshot {
            project_id: "proj-many".to_string(),
            live_runs: 35,
            queued_runs: 0,
            exceptions,
        });

        let p1 = projector
            .triage_page(&TriagePageRequest::default())
            .expect("page 1");
        assert_eq!(p1.rows.len(), 20);
        assert_eq!(p1.next_cursor.as_deref(), Some("v1:20"));
        assert!(serde_json::to_vec(&p1).expect("p1 json").len() <= TRIAGE_PAGE_MAX_BYTES);

        let p2 = projector
            .triage_page(&TriagePageRequest {
                cursor: p1.next_cursor,
                ..TriagePageRequest::default()
            })
            .expect("page 2");
        assert_eq!(p2.rows.len(), 15);
        assert_eq!(p2.next_cursor, None);
    }
}
