use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use crate::mcp_schema_compat::{
    is_class_b_off as is_class_b_disabled, is_class_b_off_value as is_class_b_disabled_value,
};

/// Unship condition under which this Class B wake coalescing module can be deleted in a single commit.
pub const UNSHIP_TRIGGER: &str = "Remove when af core or PM event stream natively coalesces worker transition notifications per project.";

/// Default per-project coalescing window for bursty worker transition notifications.
pub const DEFAULT_COALESCE_WINDOW: Duration = Duration::from_secs(30);

/// Default upper bound on retained individual transition records per project bucket.
pub const DEFAULT_MAX_RETAINED_EVENTS: usize = 64;

/// Default UTF-8 byte ceiling on a rendered coalesced event summary.
pub const DEFAULT_SUMMARY_MAX_BYTES: usize = 1_024;

/// Origin classification of a PM wake signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeProvenance {
    /// Direct human request; must never be delayed or coalesced.
    User,
    /// Worker state transition notice eligible for 30s per-project coalescing.
    TransitionNotice,
    /// Non-transition system wake passed through immediately.
    System,
}

/// Single worker transition event carried by a transition-notice wake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionEvent {
    /// Identifier of the run whose state transitioned.
    pub run_id: String,
    /// Previous state label if known.
    pub from_state: Option<String>,
    /// New observed state label.
    pub to_state: String,
    /// Short summary or detail string associated with this transition.
    pub detail: String,
    /// Monotonic timestamp when this event was observed.
    pub observed_at: Instant,
    pub origin: Option<String>,
    pub request_id: Option<String>,
}

/// Incoming wake request submitted to the coalescer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeRequest {
    /// Target project identifier.
    pub project_id: String,
    /// Provenance of the wake request.
    pub provenance: WakeProvenance,
    /// Optional transition payload (used when `provenance == WakeProvenance::TransitionNotice`).
    pub event: Option<TransitionEvent>,
    /// Optional user message identifier (preserved for `WakeProvenance::User`).
    pub user_message_id: Option<String>,
    /// Monotonic timestamp when the request arrived.
    pub received_at: Instant,
}

/// Emitted wake ready for dispatch to a project PM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalescedWake {
    /// Target project identifier.
    pub project_id: String,
    /// Preserved provenance of this wake.
    pub provenance: WakeProvenance,
    /// Total number of individual events merged into this wake.
    pub event_count: usize,
    /// Retained individual transition events (bounded by `max_retained_events`).
    pub events: Vec<TransitionEvent>,
    pub latest_events: Vec<TransitionEvent>,
    pub overflow_runs: Vec<String>,
    pub overflow_latest: BTreeMap<String, TransitionEvent>,
    pub run_event_counts: BTreeMap<String, usize>,
    pub run_identities: BTreeMap<String, (Option<String>, Option<String>)>,
    /// Deterministic bounded UTF-8 summary of merged transitions.
    pub summary: String,
    /// Monotonic timestamp of the earliest event in this wake.
    pub first_observed_at: Instant,
    /// Monotonic timestamp of the latest event in this wake.
    pub last_observed_at: Instant,
    /// Optional user message identifier when `provenance == WakeProvenance::User`.
    pub user_message_id: Option<String>,
}

/// Result returned when submitting a wake request to the coalescer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WakeAction {
    /// Wake must be dispatched immediately without buffering.
    Immediate(CoalescedWake),
    /// Transition-notice wake was absorbed into the project's active coalescing window.
    Buffered {
        project_id: String,
        buffered_count: usize,
        flush_at: Instant,
    },
}

/// Configuration for Class B per-project wake coalescing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WakeCoalesceConfig {
    /// Coalescing window duration per project (default 30s).
    pub window: Duration,
    /// Maximum individual transition events and distinct run IDs retained per project bucket.
    pub max_retained_events: usize,
    /// UTF-8 byte ceiling for generated coalesced summaries.
    pub summary_max_bytes: usize,
    /// Explicit Class B pass-through toggle (`AFDESK_B_OFF=1`).
    pub class_b_off: bool,
}

impl Default for WakeCoalesceConfig {
    fn default() -> Self {
        Self {
            window: DEFAULT_COALESCE_WINDOW,
            max_retained_events: DEFAULT_MAX_RETAINED_EVENTS,
            summary_max_bytes: DEFAULT_SUMMARY_MAX_BYTES,
            class_b_off: false,
        }
    }
}

impl WakeCoalesceConfig {
    /// Builds configuration reading `AFDESK_B_OFF` from the process environment.
    pub fn from_env() -> Self {
        Self {
            class_b_off: is_class_b_disabled(),
            ..Self::default()
        }
    }

    /// Builds configuration from an explicit optional `AFDESK_B_OFF` value.
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_env_value(raw: Option<&str>) -> Self {
        Self {
            class_b_off: is_class_b_disabled_value(raw),
            ..Self::default()
        }
    }

    /// Returns a copy with `class_b_off` updated.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_passthrough(mut self, off: bool) -> Self {
        self.class_b_off = off;
        self
    }

    /// Returns true when coalescing is bypassed and all wakes dispatch immediately.
    pub fn is_passthrough(&self) -> bool {
        self.class_b_off || self.window.is_zero()
    }
}

#[derive(Debug, Clone)]
struct ProjectWakeBucket {
    first_observed_at: Instant,
    last_observed_at: Instant,
    flush_at: Instant,
    total_events: usize,
    events: Vec<TransitionEvent>,
    latest_by_run: BTreeMap<String, TransitionEvent>,
    overflow_runs: BTreeSet<String>,
    overflow_latest: BTreeMap<String, TransitionEvent>,
    run_event_counts: BTreeMap<String, usize>,
    run_identities: BTreeMap<String, (Option<String>, Option<String>)>,
    overflow_runs_capped: bool,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, Default)]
struct CoalesceGuards {
    coalesce_user_wakes: bool,
    disable_transition_coalescing: bool,
    sliding_window_reset: bool,
}

/// Per-project 30s transition-notice wake coalescer with strict `User` bypass and `AFDESK_B_OFF=1` pass-through.
#[derive(Debug, Clone)]
pub struct WakeCoalescer {
    config: WakeCoalesceConfig,
    buckets: BTreeMap<String, ProjectWakeBucket>,
    #[cfg(any(test, feature = "test-support"))]
    guards: CoalesceGuards,
}

impl WakeCoalescer {
    /// Creates a new wake coalescer with the given configuration.
    pub fn new(config: WakeCoalesceConfig) -> Self {
        Self {
            config,
            buckets: BTreeMap::new(),
            #[cfg(any(test, feature = "test-support"))]
            guards: CoalesceGuards::default(),
        }
    }

    /// Creates a new wake coalescer reading `AFDESK_B_OFF` from the environment.
    pub fn from_env() -> Self {
        Self::new(WakeCoalesceConfig::from_env())
    }

    /// Returns the active configuration.
    pub fn config(&self) -> WakeCoalesceConfig {
        self.config
    }

    /// Returns the number of projects currently holding buffered transition notices.
    #[cfg(any(test, feature = "test-support"))]
    pub fn buffered_project_count(&self) -> usize {
        self.buckets.len()
    }

    /// Returns the earliest flush deadline across all buffered project buckets.
    #[cfg(any(test, feature = "test-support"))]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.buckets.values().map(|b| b.flush_at).min()
    }

    /// Submits an incoming wake request, immediately dispatching `User`/pass-through wakes and buffering `TransitionNotice` bursts per project.
    pub fn submit(&mut self, request: WakeRequest) -> WakeAction {
        if self.config.is_passthrough() {
            return WakeAction::Immediate(build_immediate_wake(
                request,
                self.config.summary_max_bytes,
            ));
        }

        match request.provenance {
            WakeProvenance::User if !self.guard_coalesce_user_wakes() => {
                WakeAction::Immediate(build_immediate_wake(request, self.config.summary_max_bytes))
            }
            WakeProvenance::System => {
                WakeAction::Immediate(build_immediate_wake(request, self.config.summary_max_bytes))
            }
            WakeProvenance::TransitionNotice if self.guard_disable_transition_coalescing() => {
                WakeAction::Immediate(build_immediate_wake(request, self.config.summary_max_bytes))
            }
            WakeProvenance::TransitionNotice | WakeProvenance::User => {
                self.buffer_transition(request)
            }
        }
    }

    /// Drains and returns all project buckets whose coalescing window has expired at `now`.
    pub fn flush_due(&mut self, now: Instant) -> Vec<CoalescedWake> {
        self.flush_due_if(now, |_| true)
    }

    pub fn flush_due_if(
        &mut self,
        now: Instant,
        can_flush: impl Fn(&str) -> bool,
    ) -> Vec<CoalescedWake> {
        let due_keys: Vec<String> = self
            .buckets
            .iter()
            .filter_map(|(pid, bucket)| {
                (now >= bucket.flush_at && can_flush(pid)).then_some(pid.clone())
            })
            .collect();

        let mut out = Vec::with_capacity(due_keys.len());
        for pid in due_keys {
            if let Some(bucket) = self.buckets.remove(&pid) {
                out.push(finalize_bucket(pid, bucket, self.config.summary_max_bytes));
            }
        }
        out
    }

    /// Flushes and returns all buffered project wakes in deterministic project order.
    pub fn flush_all(&mut self) -> Vec<CoalescedWake> {
        let drained: Vec<(String, ProjectWakeBucket)> =
            std::mem::take(&mut self.buckets).into_iter().collect();
        drained
            .into_iter()
            .map(|(pid, bucket)| finalize_bucket(pid, bucket, self.config.summary_max_bytes))
            .collect()
    }

    pub fn retain_projects(&mut self, keep: impl Fn(&str) -> bool) {
        self.buckets.retain(|project_id, _| keep(project_id));
    }

    pub fn retain_transitions(&mut self, project: &str, keep: impl Fn(&TransitionEvent) -> bool) {
        let Some(bucket) = self.buckets.get_mut(project) else {
            return;
        };
        bucket.latest_by_run.retain(|_, e| keep(e));
        bucket.overflow_latest.retain(|_, e| keep(e));
        bucket.events.retain(|e| keep(e));
        bucket
            .overflow_runs
            .retain(|id| bucket.overflow_latest.contains_key(id));
        bucket.run_event_counts.retain(|id, _| {
            bucket.latest_by_run.contains_key(id) || bucket.overflow_runs.contains(id)
        });
        bucket
            .run_identities
            .retain(|id, _| bucket.run_event_counts.contains_key(id));
        bucket.total_events = bucket.run_event_counts.values().sum();
        if bucket.total_events == 0 {
            self.buckets.remove(project);
        }
    }

    pub fn contains_transition(&self, project: &str, event: &TransitionEvent) -> bool {
        self.buckets
            .get(project)
            .and_then(|b| {
                b.latest_by_run
                    .get(&event.run_id)
                    .or_else(|| b.overflow_latest.get(&event.run_id))
            })
            .is_some_and(|e| e.to_state == event.to_state)
    }

    fn buffer_transition(&mut self, request: WakeRequest) -> WakeAction {
        let event = request.event.unwrap_or_else(|| TransitionEvent {
            run_id: "unknown".to_string(),
            from_state: None,
            to_state: "changed".to_string(),
            detail: String::new(),
            observed_at: request.received_at,
            origin: None,
            request_id: None,
        });
        let max_retained = self.config.max_retained_events.max(1);
        let window = self.config.window;
        let sliding = self.guard_sliding_window_reset();

        let bucket = self
            .buckets
            .entry(request.project_id.clone())
            .and_modify(|existing| {
                existing.total_events = existing.total_events.saturating_add(1);
                if request.received_at > existing.last_observed_at {
                    existing.last_observed_at = request.received_at;
                }
                if sliding {
                    existing.flush_at = saturating_instant_add(request.received_at, window);
                }
                if existing.latest_by_run.contains_key(&event.run_id)
                    || existing.latest_by_run.len() < max_retained
                {
                    existing.overflow_runs.remove(&event.run_id);
                    existing.overflow_latest.remove(&event.run_id);
                    merge_run_identity(&mut existing.run_identities, &event);
                    existing
                        .latest_by_run
                        .insert(event.run_id.clone(), event.clone());
                    existing
                        .run_event_counts
                        .entry(event.run_id.clone())
                        .and_modify(|count| *count = count.saturating_add(1))
                        .or_insert(1);
                } else if existing.overflow_runs.contains(&event.run_id) {
                    merge_run_identity(&mut existing.run_identities, &event);
                    existing
                        .overflow_latest
                        .insert(event.run_id.clone(), event.clone());
                    existing
                        .run_event_counts
                        .entry(event.run_id.clone())
                        .and_modify(|count| *count = count.saturating_add(1))
                        .or_insert(1);
                } else if existing.overflow_runs.len() < max_retained {
                    merge_run_identity(&mut existing.run_identities, &event);
                    existing.overflow_runs.insert(event.run_id.clone());
                    existing
                        .overflow_latest
                        .insert(event.run_id.clone(), event.clone());
                    existing
                        .run_event_counts
                        .entry(event.run_id.clone())
                        .and_modify(|count| *count = count.saturating_add(1))
                        .or_insert(1);
                } else {
                    existing.overflow_runs_capped = true;
                }
                if existing.events.len() < max_retained {
                    existing.events.push(event.clone());
                } else if let Some(last) = existing.events.last_mut() {
                    *last = event.clone();
                }
            })
            .or_insert_with(|| {
                let mut latest_by_run = BTreeMap::new();
                latest_by_run.insert(event.run_id.clone(), event.clone());
                let mut run_event_counts = BTreeMap::new();
                run_event_counts.insert(event.run_id.clone(), 1);
                let mut run_identities = BTreeMap::new();
                if event.origin.is_some() || event.request_id.is_some() {
                    run_identities.insert(
                        event.run_id.clone(),
                        (event.origin.clone(), event.request_id.clone()),
                    );
                }
                ProjectWakeBucket {
                    first_observed_at: request.received_at,
                    last_observed_at: request.received_at,
                    flush_at: saturating_instant_add(request.received_at, window),
                    total_events: 1,
                    events: vec![event],
                    latest_by_run,
                    overflow_runs: BTreeSet::new(),
                    overflow_latest: BTreeMap::new(),
                    run_event_counts,
                    run_identities,
                    overflow_runs_capped: false,
                }
            });

        WakeAction::Buffered {
            project_id: request.project_id,
            buffered_count: bucket.total_events,
            flush_at: bucket.flush_at,
        }
    }

    fn guard_coalesce_user_wakes(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.coalesce_user_wakes
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    fn guard_disable_transition_coalescing(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.disable_transition_coalescing
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    fn guard_sliding_window_reset(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.sliding_window_reset
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }
}

/// Thread-safe handle wrapping `WakeCoalescer` for concurrent event producers and flushers.
#[derive(Debug, Clone)]
pub struct SharedWakeCoalescer {
    inner: Arc<Mutex<WakeCoalescer>>,
}

impl SharedWakeCoalescer {
    /// Creates a new thread-safe wake coalescer handle.
    pub fn new(config: WakeCoalesceConfig) -> Self {
        Self {
            inner: Arc::new(Mutex::new(WakeCoalescer::new(config))),
        }
    }

    /// Executes `f` while holding the coalescer mutex.
    pub fn with_coalescer<R>(&self, f: impl FnOnce(&mut WakeCoalescer) -> R) -> R {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }
}

fn merge_run_identity(
    identities: &mut BTreeMap<String, (Option<String>, Option<String>)>,
    event: &TransitionEvent,
) {
    if event.origin.is_none() && event.request_id.is_none() {
        return;
    }
    let entry = identities
        .entry(event.run_id.clone())
        .or_insert((None, None));
    if entry.0.is_none() && event.origin.is_some() {
        entry.0 = event.origin.clone();
    }
    if entry.1.is_none() && event.request_id.is_some() {
        entry.1 = event.request_id.clone();
    }
}

fn saturating_instant_add(base: Instant, delta: Duration) -> Instant {
    base.checked_add(delta).unwrap_or(base)
}

fn build_immediate_wake(request: WakeRequest, summary_max_bytes: usize) -> CoalescedWake {
    let (events, summary) = match request.event {
        Some(ev) => {
            let rendered =
                format_transition_summary(1, std::slice::from_ref(&ev), summary_max_bytes);
            (vec![ev], rendered)
        }
        None => {
            let label = match request.provenance {
                WakeProvenance::User => "user wake".to_string(),
                WakeProvenance::TransitionNotice => "transition notice".to_string(),
                WakeProvenance::System => "system wake".to_string(),
            };
            (
                Vec::new(),
                truncate_utf8_with_ellipsis(&label, summary_max_bytes),
            )
        }
    };

    let latest_events = events.clone();
    let mut run_event_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut run_identities: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for ev in &latest_events {
        run_event_counts
            .entry(ev.run_id.clone())
            .and_modify(|count| *count = count.saturating_add(1))
            .or_insert(1);
        if ev.origin.is_some() || ev.request_id.is_some() {
            run_identities.insert(
                ev.run_id.clone(),
                (ev.origin.clone(), ev.request_id.clone()),
            );
        }
    }
    CoalescedWake {
        project_id: request.project_id,
        provenance: request.provenance,
        event_count: 1,
        events,
        latest_events,
        overflow_runs: Vec::new(),
        overflow_latest: BTreeMap::new(),
        run_event_counts,
        run_identities,
        summary,
        first_observed_at: request.received_at,
        last_observed_at: request.received_at,
        user_message_id: request.user_message_id,
    }
}

fn finalize_bucket(
    project_id: String,
    bucket: ProjectWakeBucket,
    summary_max_bytes: usize,
) -> CoalescedWake {
    let total_runs = bucket.latest_by_run.len() + bucket.overflow_runs.len();
    let summary = format_latest_by_run_summary(
        bucket.total_events,
        total_runs,
        bucket.overflow_runs_capped,
        &bucket.latest_by_run,
        summary_max_bytes,
    );
    let latest_events = bucket.latest_by_run.into_values().collect();
    let overflow_runs = bucket.overflow_runs.into_iter().collect();
    CoalescedWake {
        project_id,
        provenance: WakeProvenance::TransitionNotice,
        event_count: bucket.total_events,
        events: bucket.events,
        latest_events,
        overflow_runs,
        overflow_latest: bucket.overflow_latest,
        run_event_counts: bucket.run_event_counts,
        run_identities: bucket.run_identities,
        summary,
        first_observed_at: bucket.first_observed_at,
        last_observed_at: bucket.last_observed_at,
        user_message_id: None,
    }
}

pub fn format_transition_summary(
    total_events: usize,
    events: &[TransitionEvent],
    max_bytes: usize,
) -> String {
    let mut latest_by_run: BTreeMap<String, TransitionEvent> = BTreeMap::new();
    for ev in events {
        latest_by_run.insert(ev.run_id.clone(), ev.clone());
    }
    format_latest_by_run_summary(
        total_events,
        latest_by_run.len(),
        false,
        &latest_by_run,
        max_bytes,
    )
}

fn format_latest_by_run_summary(
    total_events: usize,
    total_runs: usize,
    runs_capped: bool,
    latest_by_run: &BTreeMap<String, TransitionEvent>,
    max_bytes: usize,
) -> String {
    let mut out = String::new();
    let plus = if runs_capped { "+" } else { "" };
    let _ = write!(
        out,
        "{total_events} transition(s) across {total_runs}{plus} run(s):"
    );
    for (idx, (run_id, ev)) in latest_by_run.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push(' ');
        if let Some(prev) = &ev.from_state {
            let _ = write!(out, "{run_id}({prev}->{})", ev.to_state);
        } else {
            let _ = write!(out, "{run_id}(->{})", ev.to_state);
        }
    }

    truncate_utf8_with_ellipsis(&out, max_bytes)
}

fn truncate_utf8_with_ellipsis(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    if max_bytes <= 3 {
        let mut end = max_bytes;
        while end > 0 && !input.is_char_boundary(end) {
            end -= 1;
        }
        return input[..end].to_string();
    }
    let mut end = max_bytes - 3;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &input[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transition_req(project_id: &str, run_id: &str, to: &str, at: Instant) -> WakeRequest {
        WakeRequest {
            project_id: project_id.to_string(),
            provenance: WakeProvenance::TransitionNotice,
            event: Some(TransitionEvent {
                run_id: run_id.to_string(),
                from_state: Some("RUNNING".to_string()),
                to_state: to.to_string(),
                detail: format!("{run_id} moved to {to}"),
                observed_at: at,
                origin: None,
                request_id: None,
            }),
            user_message_id: None,
            received_at: at,
        }
    }

    fn user_req(project_id: &str, msg_id: &str, at: Instant) -> WakeRequest {
        WakeRequest {
            project_id: project_id.to_string(),
            provenance: WakeProvenance::User,
            event: None,
            user_message_id: Some(msg_id.to_string()),
            received_at: at,
        }
    }

    fn verify_coalescing_contract(guards: CoalesceGuards) -> Result<(), String> {
        let t0 = Instant::now();
        let mut coalescer = WakeCoalescer::new(WakeCoalesceConfig::default());
        coalescer.guards = guards;

        let a1 = coalescer.submit(transition_req("proj-a", "run-1", "NEEDS_YOU", t0));
        if !matches!(
            a1,
            WakeAction::Buffered {
                buffered_count: 1,
                ..
            }
        ) {
            return Err(format!(
                "expected first transition notice buffered, got {a1:?}"
            ));
        }

        let u1 = coalescer.submit(user_req("proj-a", "msg-1", t0 + Duration::from_secs(5)));
        match u1 {
            WakeAction::Immediate(wake) if wake.provenance == WakeProvenance::User => {}
            other => {
                return Err(format!(
                    "User wake must NEVER be delayed or coalesced, got {other:?}"
                ));
            }
        }

        let a2 = coalescer.submit(transition_req(
            "proj-a",
            "run-2",
            "DONE",
            t0 + Duration::from_secs(20),
        ));
        if !matches!(
            a2,
            WakeAction::Buffered {
                buffered_count: 2,
                ..
            }
        ) {
            return Err(format!("expected second transition buffered, got {a2:?}"));
        }

        if !coalescer.flush_due(t0 + Duration::from_secs(29)).is_empty() {
            return Err("bucket flushed prematurely before 30s window".to_string());
        }

        let due = coalescer.flush_due(t0 + Duration::from_secs(30));
        if due.len() != 1 || due[0].event_count != 2 {
            return Err(format!(
                "expected 1 coalesced wake with 2 events at t0+30s (fixed window), got {due:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn production_defaults_coalesce_transitions_and_never_delay_user() {
        verify_coalescing_contract(CoalesceGuards::default())
            .expect("production coalescing contract must pass");
    }

    #[test]
    fn disable_to_fail_mutations_break_coalescing_invariants() {
        assert!(
            verify_coalescing_contract(CoalesceGuards {
                coalesce_user_wakes: true,
                ..CoalesceGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_coalescing_contract(CoalesceGuards {
                disable_transition_coalescing: true,
                ..CoalesceGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_coalescing_contract(CoalesceGuards {
                sliding_window_reset: true,
                ..CoalesceGuards::default()
            })
            .is_err()
        );
    }

    #[test]
    fn per_project_isolation_and_burst_summary_merging() {
        let t0 = Instant::now();
        let mut coalescer = WakeCoalescer::new(WakeCoalesceConfig::default());

        for i in 0..10 {
            let action = coalescer.submit(transition_req(
                "proj-a",
                &format!("run-{}", i % 3),
                if i % 2 == 0 { "NEEDS_YOU" } else { "DONE" },
                t0 + Duration::from_secs(i as u64),
            ));
            assert!(matches!(action, WakeAction::Buffered { .. }));
        }

        let b_action = coalescer.submit(transition_req(
            "proj-b",
            "run-b1",
            "BLOCKED",
            t0 + Duration::from_secs(10),
        ));
        assert!(matches!(
            b_action,
            WakeAction::Buffered {
                buffered_count: 1,
                ..
            }
        ));
        assert_eq!(coalescer.buffered_project_count(), 2);
        assert_eq!(
            coalescer.next_deadline(),
            Some(t0 + Duration::from_secs(30))
        );

        let flushed_30 = coalescer.flush_due(t0 + Duration::from_secs(30));
        assert_eq!(flushed_30.len(), 1);
        assert_eq!(flushed_30[0].project_id, "proj-a");
        assert_eq!(flushed_30[0].event_count, 10);
        assert!(
            flushed_30[0]
                .summary
                .contains("10 transition(s) across 3 run(s)")
        );
        assert_eq!(coalescer.buffered_project_count(), 1);

        let flushed_40 = coalescer.flush_due(t0 + Duration::from_secs(40));
        assert_eq!(flushed_40.len(), 1);
        assert_eq!(flushed_40[0].project_id, "proj-b");
        assert_eq!(flushed_40[0].event_count, 1);
        assert_eq!(coalescer.buffered_project_count(), 0);
    }

    #[test]
    fn class_b_off_passthrough_emits_transitions_immediately() {
        assert!(is_class_b_disabled_value(Some("1")));
        assert!(!is_class_b_disabled_value(Some("0")));
        assert!(!is_class_b_disabled_value(None));

        let t0 = Instant::now();
        let cfg = WakeCoalesceConfig::from_env_value(Some("1"));
        assert!(cfg.is_passthrough());
        let mut coalescer = WakeCoalescer::new(cfg);

        for i in 0..5 {
            let action = coalescer.submit(transition_req(
                "proj-a",
                &format!("run-{i}"),
                "DONE",
                t0 + Duration::from_secs(i as u64),
            ));
            match action {
                WakeAction::Immediate(wake) => {
                    assert_eq!(wake.provenance, WakeProvenance::TransitionNotice);
                    assert_eq!(wake.event_count, 1);
                }
                other => panic!("AFDESK_B_OFF=1 must pass through immediately, got {other:?}"),
            }
        }
        assert_eq!(coalescer.buffered_project_count(), 0);
        assert!(!UNSHIP_TRIGGER.is_empty());
    }

    #[test]
    fn summary_truncation_and_overflow_runs_stay_bounded_under_run_storm() {
        let t0 = Instant::now();
        let mut coalescer = WakeCoalescer::new(WakeCoalesceConfig {
            window: Duration::from_secs(30),
            max_retained_events: 4,
            summary_max_bytes: 64,
            class_b_off: false,
        });

        for i in 0..500 {
            coalescer.submit(transition_req(
                "proj-ko",
                &format!("작업-{i}"),
                "완료상태🚀",
                t0 + Duration::from_millis(i as u64),
            ));
        }

        let bucket = coalescer.buckets.get("proj-ko").expect("proj-ko bucket");
        assert_eq!(bucket.latest_by_run.len(), 4);
        assert_eq!(bucket.overflow_runs.len(), 4);
        assert!(bucket.overflow_runs_capped);

        let wakes = coalescer.flush_due(t0 + Duration::from_secs(30));
        assert_eq!(wakes.len(), 1);
        assert_eq!(wakes[0].event_count, 500);
        assert_eq!(wakes[0].events.len(), 4);
        assert!(
            wakes[0]
                .summary
                .contains("500 transition(s) across 8+ run(s):")
        );
        assert!(wakes[0].summary.len() <= 64);
    }

    #[test]
    fn concurrent_shared_coalescer_preserves_all_transition_counts() {
        let shared = SharedWakeCoalescer::new(WakeCoalesceConfig::default());
        let t0 = Instant::now();

        std::thread::scope(|scope| {
            for worker in 0..8usize {
                let coalescer = shared.clone();
                scope.spawn(move || {
                    for n in 0..25usize {
                        let pid = format!("proj-{}", worker % 4);
                        coalescer.with_coalescer(|c| {
                            c.submit(transition_req(
                                &pid,
                                &format!("run-{worker}-{n}"),
                                "DONE",
                                t0 + Duration::from_millis(n as u64),
                            ));
                        });
                    }
                });
            }
        });

        let drained = shared.with_coalescer(|c| c.flush_due(t0 + Duration::from_secs(30)));
        assert_eq!(drained.len(), 4);
        let total: usize = drained.iter().map(|w| w.event_count).sum();
        assert_eq!(total, 200);
    }

    #[test]
    fn noisy_run_does_not_clobber_sibling_run_summary() {
        let t0 = Instant::now();
        let mut coalescer = WakeCoalescer::new(WakeCoalesceConfig {
            window: Duration::from_secs(30),
            max_retained_events: 4,
            summary_max_bytes: 512,
            class_b_off: false,
        });

        for i in 0..10 {
            coalescer.submit(transition_req(
                "proj-x",
                "noisy-run",
                "RUNNING",
                t0 + Duration::from_millis(i),
            ));
        }
        coalescer.submit(transition_req(
            "proj-x",
            "sibling-run",
            "NEEDS_YOU",
            t0 + Duration::from_millis(11),
        ));
        coalescer.submit(transition_req(
            "proj-x",
            "noisy-run",
            "DONE",
            t0 + Duration::from_millis(12),
        ));

        let wakes = coalescer.flush_due(t0 + Duration::from_secs(30));
        assert_eq!(wakes.len(), 1);
        assert_eq!(wakes[0].event_count, 12);
        assert!(
            wakes[0]
                .summary
                .contains("12 transition(s) across 2 run(s):")
        );
        assert!(wakes[0].summary.contains("sibling-run(RUNNING->NEEDS_YOU)"));
        assert!(wakes[0].summary.contains("noisy-run(RUNNING->DONE)"));
    }
}
