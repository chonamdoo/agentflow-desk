use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::fleet_projector::{GlobalHoldGate, ProjectSyncHealth};
pub use crate::mcp_schema_compat::{
    is_class_b_off as is_class_b_disabled, is_class_b_off_value as is_class_b_disabled_value,
};

/// Unship condition under which this Class B scheduler module can be deleted in a single commit.
pub const UNSHIP_TRIGGER: &str = "Remove when af core natively owns global capacity limits, per-provider caps, and cross-project fair scheduling.";

/// Default host-wide concurrent live worker cap.
pub const DEFAULT_MAX_GLOBAL_LIVE_RUNS: usize = 8;

/// Default per-provider concurrent live worker cap (`C_prov`).
pub const DEFAULT_PROVIDER_CAP: usize = 6;

/// Default per-project concurrent live run cap (`max_live_runs`).
pub const DEFAULT_PROJECT_MAX_LIVE_RUNS: usize = 2;

/// Stable `af-board/1` waiting classification governing whether a live run occupies an admission slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    /// Actively running without a waiting blocker; occupies a slot.
    None,
    /// Waiting for controller progression tick; occupies a slot.
    Controller,
    /// Waiting for human input; does not occupy an admission slot (`G3`).
    Human,
    /// Waiting on provider backoff; does not occupy an admission slot (`G3`).
    ProviderBackoff,
    /// Waiting on CI checks; does not occupy an admission slot (`G3`).
    Ci,
}

impl WaitingKind {
    /// Returns true when a live run in this waiting state occupies admission capacity.
    pub fn occupies_capacity(self) -> bool {
        !matches!(self, Self::Human | Self::ProviderBackoff | Self::Ci)
    }
}

/// Health classification for a project's board snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectHealth {
    /// Snapshot is fresh and authoritative.
    Healthy,
    /// Snapshot refresh timed out or failed; slot usage falls back to host `live_children`.
    Stale,
    /// Repository lock is stuck; slot usage falls back to host `live_children`.
    LockStuck,
}

impl ProjectHealth {
    /// Returns true when the project snapshot is degraded and cannot accept new admissions or attaches.
    pub fn is_degraded(self) -> bool {
        matches!(self, Self::Stale | Self::LockStuck)
    }
}

impl From<ProjectSyncHealth> for ProjectHealth {
    fn from(health: ProjectSyncHealth) -> Self {
        match health {
            ProjectSyncHealth::Healthy => Self::Healthy,
            ProjectSyncHealth::Stale => Self::Stale,
            ProjectSyncHealth::LockStuck => Self::LockStuck,
        }
    }
}

/// Configuration for the Class B global fair scheduler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FairLimitsConfig {
    /// Global live run capacity (`0` means unlimited).
    pub max_global_live_runs: usize,
    /// Default per-provider live run capacity (`C_prov`, `0` means unlimited).
    pub default_provider_cap: usize,
    /// Optional per-provider overrides keyed by provider name.
    pub provider_caps: BTreeMap<String, usize>,
    /// Default per-project live run capacity (`max_live_runs`, `0` means unlimited).
    pub default_project_max_live_runs: usize,
    /// Explicit Class B pass-through flag (`0 = unlimited` for Class B caps while keeping Class A hold enforced).
    pub class_b_off: bool,
}

impl Default for FairLimitsConfig {
    fn default() -> Self {
        Self {
            max_global_live_runs: DEFAULT_MAX_GLOBAL_LIVE_RUNS,
            default_provider_cap: DEFAULT_PROVIDER_CAP,
            provider_caps: BTreeMap::new(),
            default_project_max_live_runs: DEFAULT_PROJECT_MAX_LIVE_RUNS,
            class_b_off: false,
        }
    }
}

impl FairLimitsConfig {
    /// Builds configuration reading `AFDESK_B_OFF` from the environment.
    pub fn from_env() -> Self {
        Self {
            class_b_off: is_class_b_disabled(),
            ..Self::default()
        }
    }

    /// Builds configuration from an explicit optional `AFDESK_B_OFF` string value.
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_env_value(raw: Option<&str>) -> Self {
        Self {
            class_b_off: is_class_b_disabled_value(raw),
            ..Self::default()
        }
    }

    /// Returns a copy with `class_b_off` set to `off`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_passthrough(mut self, off: bool) -> Self {
        self.class_b_off = off;
        self
    }

    /// Returns the effective global capacity, or `None` in unlimited pass-through mode.
    pub fn effective_global_cap(&self) -> Option<usize> {
        if self.class_b_off || self.max_global_live_runs == 0 {
            None
        } else {
            Some(self.max_global_live_runs)
        }
    }

    /// Returns the effective per-provider capacity (`C_prov`), or `None` in unlimited pass-through mode.
    pub fn effective_provider_cap(&self, provider: &str) -> Option<usize> {
        if self.class_b_off {
            return None;
        }
        let cap = self
            .provider_caps
            .get(provider)
            .copied()
            .unwrap_or(self.default_provider_cap);
        if cap == 0 { None } else { Some(cap) }
    }

    /// Returns the effective per-project capacity, or `None` in unlimited pass-through mode.
    pub fn effective_project_cap(&self, project_override: Option<usize>) -> Option<usize> {
        if self.class_b_off {
            return None;
        }
        let cap = project_override.unwrap_or(self.default_project_max_live_runs);
        if cap == 0 { None } else { Some(cap) }
    }

    /// Returns the monopoly-prevention Burst Cap `max(1, global_cap / 2)`, or `None` when unlimited.
    #[cfg(any(test, feature = "test-support"))]
    pub fn burst_cap(&self) -> Option<usize> {
        self.effective_global_cap().map(|cap| (cap / 2).max(1))
    }
}

/// Queued slice awaiting global admission for a specific provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedAdmission {
    /// Unique identifier of the approved slice or request.
    pub request_id: String,
    /// Fixed provider assigned to this slice.
    pub provider: String,
}

/// Live run entry reported by a healthy project's board snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveRunSlot {
    /// Run identifier.
    pub run_id: String,
    /// Optional request identifier linking this live run back to its in-flight admission reservation.
    #[serde(default)]
    pub request_id: Option<String>,
    /// Provider running or assigned to this run.
    pub provider: String,
    /// True when a host worker process is currently attached to this run.
    pub attached: bool,
    /// Current waiting classification for admission capacity accounting.
    pub waiting: WaitingKind,
}

/// Live worker child process tracked directly by the host process supervisor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostLiveChild {
    /// Operating system process identifier.
    pub pid: u32,
    /// Provider associated with this live child process.
    pub provider: String,
}

/// Capacity accounting input for a single registered project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCapacitySnapshot {
    /// Unique project identifier.
    pub project_id: String,
    /// Current snapshot health (`Healthy`, `Stale`, or `LockStuck`).
    pub health: ProjectHealth,
    /// Optional per-project `max_live_runs` override.
    pub project_cap_override: Option<usize>,
    /// Ordered queue of approved slices awaiting admission.
    pub queued: Vec<QueuedAdmission>,
    /// Live runs from the latest board snapshot.
    pub live_runs: Vec<LiveRunSlot>,
    /// Live child worker processes currently alive in the host supervisor for this project.
    pub host_live_children: Vec<HostLiveChild>,
    /// Frozen snapshot count preserved for diagnostics only (never authoritative when degraded).
    pub frozen_snapshot_counted: Option<usize>,
}

impl ProjectCapacitySnapshot {
    /// Creates an empty healthy project capacity snapshot.
    pub fn healthy(project_id: impl Into<String>) -> Self {
        Self {
            project_id: project_id.into(),
            health: ProjectHealth::Healthy,
            project_cap_override: None,
            queued: Vec::new(),
            live_runs: Vec::new(),
            host_live_children: Vec::new(),
            frozen_snapshot_counted: None,
        }
    }
}

/// In-flight capacity reservation recorded immediately upon admission until reflected in a snapshot or released.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InFlightReservation {
    /// Unique admitted request identifier.
    pub request_id: String,
    /// Project owning this admitted request.
    pub project_id: String,
    /// Provider reserved for this admitted request.
    pub provider: String,
    /// Monotonic admission sequence assigned at admission time.
    pub admit_seq: u64,
    /// Request and run identifiers under which the board reports this start.
    #[serde(default)]
    pub board_ids: BTreeSet<String>,
    /// True once the start ended and may have left a run behind.
    #[serde(default)]
    pub settled: bool,
    /// True once a board snapshot showed the run of the ended start.
    #[serde(default)]
    pub shown: bool,
    /// Callers that hold this start; the slot returns when the last one drops it.
    #[serde(default)]
    pub holders: usize,
    /// Calls of `af start` whose end was not seen yet; a dropped caller leaves its call here.
    #[serde(default)]
    pub open_calls: usize,
}

impl InFlightReservation {
    fn has_ended(&self) -> bool {
        self.settled && self.holders == 0
    }

    /// Returns true when the board names this start by its request or run identifier.
    pub fn is_run(&self, run_id: &str, request_id: Option<&str>) -> bool {
        self.board_ids.contains(run_id)
            || request_id.is_some_and(|id| id == self.request_id || self.board_ids.contains(id))
    }

    fn live_slot<'a>(&self, snapshots: &'a [ProjectCapacitySnapshot]) -> Option<&'a LiveRunSlot> {
        snapshots
            .iter()
            .filter(|p| p.project_id == self.project_id && !p.health.is_degraded())
            .flat_map(|p| &p.live_runs)
            .find(|run| self.is_run(&run.run_id, run.request_id.as_deref()))
    }
}

type StartKey = (String, String);

fn start_key(project_id: &str, request_id: &str) -> StartKey {
    (project_id.to_string(), request_id.to_string())
}

/// Reason why admission or attach was denied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateDenyReason {
    /// Class A global hold is active (`G5`); enforced even when `AFDESK_B_OFF=1`.
    GlobalHoldActive,
    /// No queued slices exist across any eligible project.
    NoQueuedWork,
    /// Every queued slice is already held as an in-flight admission reservation.
    AllQueuedReserved,
    /// Target project was absent from the authoritative snapshot list (fail-closed).
    UnknownProject,
    /// Target project is `Stale` or `LockStuck` and cannot admit or attach.
    ProjectDegraded,
    /// Global live run capacity (`G1`) is saturated.
    GlobalCapacityFull { used: usize, cap: usize },
    /// Per-provider capacity (`C_prov`) is saturated for all queued providers.
    ProviderCapacityFull {
        provider: String,
        used: usize,
        cap: usize,
    },
    /// Every queued project has reached its per-project `max_live_runs` cap.
    ProjectCapacityFull,
}

/// Result of selecting the next slice to admit across the fleet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmittedSlice {
    /// Selected project identifier.
    pub project_id: String,
    /// Selected queued request identifier.
    pub request_id: String,
    /// Selected provider name.
    pub provider: String,
    /// Monotonic admission sequence assigned to `last_admitted_seq[project_id]`.
    pub admit_seq: u64,
}

/// Outcome of an admission gate evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdmissionDecision {
    /// Next slice selected and reserved for admission.
    Admitted(AdmittedSlice),
    /// No slice may be admitted right now.
    Denied(GateDenyReason),
}

/// Outcome of a worker attach gate evaluation (`G1`, `G5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttachDecision {
    /// Worker attach is permitted.
    Allowed,
    /// Worker attach is denied.
    Denied(GateDenyReason),
}

/// Fleet-wide capacity summary derived by the fair scheduler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetCapacitySummary {
    /// Total admission-counted occupancy across all projects plus unreflected in-flight reservations.
    pub global_usage: usize,
    /// Total currently attached live worker OS processes across all projects (`procs` sum).
    pub live_worker_processes: usize,
    /// Per-provider admission-counted occupancy including unreflected in-flight reservations.
    pub provider_usage: BTreeMap<String, usize>,
    /// Per-provider currently attached live worker OS processes.
    pub provider_live_processes: BTreeMap<String, usize>,
    /// Count of degraded (`Stale` or `LockStuck`) projects accounted via host `live_children`.
    pub degraded_projects: usize,
    /// Number of unreflected in-flight admission reservations currently occupying capacity.
    pub active_reservations: usize,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, Default)]
struct PolicyGuards {
    no_global_cap: bool,
    attach_unchecked: bool,
    stale_counts_as_zero: bool,
    stale_snapshot_counted: bool,
    fifo_order: bool,
    no_burst_cap: bool,
    no_last_seq_tiebreak: bool,
    waiting_non_occupying_holds_slot: bool,
    admit_ignores_hold: bool,
    no_inflight_reservation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackedHostLiveChild {
    token: u64,
    project_id: String,
    request_id: Option<String>,
    child: HostLiveChild,
}

/// Stateful Class B fair scheduler consuming the Class A `GlobalHoldGate` and reserving in-flight admissions.
#[derive(Debug, Clone)]
pub struct FairScheduler {
    config: FairLimitsConfig,
    next_admit_seq: u64,
    next_host_child_token: u64,
    host_live_children: BTreeMap<String, TrackedHostLiveChild>,
    #[cfg(any(test, feature = "test-support"))]
    last_admitted_seq: BTreeMap<String, u64>,
    in_flight_reservations: BTreeMap<StartKey, InFlightReservation>,
    #[cfg(any(test, feature = "test-support"))]
    guards: PolicyGuards,
}

impl FairScheduler {
    /// Creates a new scheduler with the supplied configuration.
    pub fn new(config: FairLimitsConfig) -> Self {
        Self {
            config,
            next_admit_seq: 0,
            next_host_child_token: 0,
            host_live_children: BTreeMap::new(),
            #[cfg(any(test, feature = "test-support"))]
            last_admitted_seq: BTreeMap::new(),
            in_flight_reservations: BTreeMap::new(),
            #[cfg(any(test, feature = "test-support"))]
            guards: PolicyGuards::default(),
        }
    }

    pub fn fill_host_live_children(&self, snapshots: &mut [ProjectCapacitySnapshot]) {
        if self.host_live_children.is_empty() {
            return;
        }
        for project in snapshots {
            if !project.host_live_children.is_empty() {
                continue;
            }
            project.host_live_children.extend(
                self.host_live_children
                    .values()
                    .filter(|entry| entry.project_id == project.project_id)
                    .map(|entry| entry.child.clone()),
            );
        }
    }

    fn register_host_live_child(
        &mut self,
        run_id: String,
        project_id: String,
        request_id: Option<String>,
        pid: u32,
        provider: String,
    ) -> u64 {
        self.next_host_child_token = self.next_host_child_token.saturating_add(1);
        let token = self.next_host_child_token;
        self.host_live_children.insert(
            run_id,
            TrackedHostLiveChild {
                token,
                project_id,
                request_id,
                child: HostLiveChild { pid, provider },
            },
        );
        token
    }

    fn unregister_host_live_child(&mut self, run_id: &str, token: u64) {
        if self
            .host_live_children
            .get(run_id)
            .is_some_and(|entry| entry.token == token)
        {
            self.host_live_children.remove(run_id);
        }
    }

    fn degraded_host_live_child(
        &self,
        snapshots: &[ProjectCapacitySnapshot],
        start: &InFlightReservation,
    ) -> Option<&HostLiveChild> {
        let degraded = snapshots
            .iter()
            .any(|p| p.project_id == start.project_id && p.health.is_degraded());
        if !degraded || self.guard_stale_counts_as_zero() || self.guard_stale_snapshot_counted() {
            return None;
        }
        self.host_live_children
            .iter()
            .find(|(run_id, entry)| {
                entry.project_id == start.project_id
                    && start.is_run(run_id, entry.request_id.as_deref())
            })
            .map(|(_, entry)| &entry.child)
    }

    /// Creates a new scheduler reading `AFDESK_B_OFF` from the environment.
    pub fn from_env() -> Self {
        Self::new(FairLimitsConfig::from_env())
    }

    /// Returns the active scheduler configuration.
    pub fn config(&self) -> &FairLimitsConfig {
        &self.config
    }

    /// Returns the last monotonic admission sequence recorded for `project_id`, or `0` if never admitted.
    #[cfg(any(test, feature = "test-support"))]
    pub fn last_admitted_seq(&self, project_id: &str) -> u64 {
        self.last_admitted_seq.get(project_id).copied().unwrap_or(0)
    }

    /// Returns all currently active in-flight admission reservations keyed by project and request id.
    #[cfg(any(test, feature = "test-support"))]
    pub fn in_flight_reservations(&self) -> &BTreeMap<(String, String), InFlightReservation> {
        &self.in_flight_reservations
    }

    /// Releases an in-flight admission reservation when `af start` fails, cancels, or completes.
    #[cfg(any(test, feature = "test-support"))]
    pub fn release_reservation(
        &mut self,
        project_id: &str,
        request_id: &str,
    ) -> Option<InFlightReservation> {
        self.in_flight_reservations
            .remove(&start_key(project_id, request_id))
    }

    /// Drops in-flight reservations that are now reflected as live runs in healthy project snapshots.
    #[cfg(any(test, feature = "test-support"))]
    pub fn reconcile_reservations(&mut self, snapshots: &[ProjectCapacitySnapshot]) -> usize {
        let observed = observed_healthy_starts(snapshots);
        let before = self.in_flight_reservations.len();
        self.in_flight_reservations
            .retain(|key, _| !observed.contains(key));
        before.saturating_sub(self.in_flight_reservations.len())
    }

    /// Computes fleet-wide admission and live worker process occupancy across all snapshots and unreflected reservations.
    pub fn summarize(&self, snapshots: &[ProjectCapacitySnapshot]) -> FleetCapacitySummary {
        let observed = observed_healthy_starts(snapshots);
        let mut summary = FleetCapacitySummary {
            global_usage: 0,
            live_worker_processes: 0,
            provider_usage: BTreeMap::new(),
            provider_live_processes: BTreeMap::new(),
            degraded_projects: 0,
            active_reservations: 0,
        };

        for project in snapshots {
            let view = self.project_view_usage(project);
            let procs = self.project_live_processes(project);
            summary.global_usage = summary.global_usage.saturating_add(view);
            summary.live_worker_processes = summary.live_worker_processes.saturating_add(procs);

            if project.health.is_degraded() {
                summary.degraded_projects += 1;
                if !self.guard_stale_counts_as_zero() && !self.guard_stale_snapshot_counted() {
                    for child in &project.host_live_children {
                        *summary
                            .provider_usage
                            .entry(child.provider.clone())
                            .or_insert(0) += 1;
                        *summary
                            .provider_live_processes
                            .entry(child.provider.clone())
                            .or_insert(0) += 1;
                    }
                }
            } else {
                for run in &project.live_runs {
                    if self.run_occupies_slot(run) {
                        *summary
                            .provider_usage
                            .entry(run.provider.clone())
                            .or_insert(0) += 1;
                    }
                    if run.attached {
                        *summary
                            .provider_live_processes
                            .entry(run.provider.clone())
                            .or_insert(0) += 1;
                    }
                }
            }
        }

        if !self.guard_no_inflight_reservation() {
            for (key, res) in &self.in_flight_reservations {
                if observed.contains(key) || self.degraded_host_live_child(snapshots, res).is_some()
                {
                    continue;
                }
                summary.active_reservations += 1;
                summary.global_usage = summary.global_usage.saturating_add(1);
                *summary
                    .provider_usage
                    .entry(res.provider.clone())
                    .or_insert(0) += 1;
            }
        }

        summary
    }

    /// Selects and reserves the next fair admission across all projects (`G1`–`G5`, `FL-L1`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn select_next_admission(
        &mut self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> AdmissionDecision {
        if hold_gate.is_active() && !self.guard_admit_ignores_hold() {
            return AdmissionDecision::Denied(GateDenyReason::GlobalHoldActive);
        }

        let summary = self.summarize(snapshots);
        if !self.guard_no_global_cap()
            && let Some(global_cap) = self.config.effective_global_cap()
            && summary.global_usage >= global_cap
        {
            return AdmissionDecision::Denied(GateDenyReason::GlobalCapacityFull {
                used: summary.global_usage,
                cap: global_cap,
            });
        }

        let observed = observed_healthy_starts(snapshots);
        let unreflected_by_project = self.unreflected_reservations_by_project(&observed);

        let mut saw_any_queued = false;
        let mut saw_reserved_skip = false;
        let mut saw_degraded_queued = false;
        let mut saw_project_cap_block = false;
        let mut last_provider_block: Option<(String, usize, usize)> = None;
        let mut base_candidates: Vec<(&ProjectCapacitySnapshot, &QueuedAdmission, usize, usize)> =
            Vec::new();

        for (idx, project) in snapshots.iter().enumerate() {
            if project.queued.is_empty() {
                continue;
            }
            saw_any_queued = true;
            if project.health.is_degraded() {
                saw_degraded_queued = true;
                continue;
            }

            let pending_for_project = unreflected_by_project
                .get(&project.project_id)
                .copied()
                .unwrap_or(0);
            let counted = self
                .project_counted_healthy(project)
                .saturating_add(pending_for_project);

            if let Some(proj_cap) = self
                .config
                .effective_project_cap(project.project_cap_override)
                && counted >= proj_cap
            {
                saw_project_cap_block = true;
                continue;
            }

            let mut chosen_req: Option<&QueuedAdmission> = None;
            for req in &project.queued {
                if !self.guard_no_inflight_reservation()
                    && self
                        .in_flight_reservations
                        .contains_key(&start_key(&project.project_id, &req.request_id))
                {
                    saw_reserved_skip = true;
                    continue;
                }
                if let Some(prov_cap) = self.config.effective_provider_cap(&req.provider) {
                    let prov_used = summary
                        .provider_usage
                        .get(&req.provider)
                        .copied()
                        .unwrap_or(0);
                    if prov_used >= prov_cap {
                        last_provider_block = Some((req.provider.clone(), prov_used, prov_cap));
                        continue;
                    }
                }
                chosen_req = Some(req);
                break;
            }

            if let Some(req) = chosen_req {
                base_candidates.push((project, req, counted, idx));
            }
        }

        if base_candidates.is_empty() {
            if !saw_any_queued {
                return AdmissionDecision::Denied(GateDenyReason::NoQueuedWork);
            }
            if let Some((provider, used, cap)) = last_provider_block {
                return AdmissionDecision::Denied(GateDenyReason::ProviderCapacityFull {
                    provider,
                    used,
                    cap,
                });
            }
            if saw_project_cap_block {
                return AdmissionDecision::Denied(GateDenyReason::ProjectCapacityFull);
            }
            if saw_reserved_skip {
                return AdmissionDecision::Denied(GateDenyReason::AllQueuedReserved);
            }
            if saw_degraded_queued {
                return AdmissionDecision::Denied(GateDenyReason::ProjectDegraded);
            }
            return AdmissionDecision::Denied(GateDenyReason::NoQueuedWork);
        }

        let burst_filtered: Vec<(&ProjectCapacitySnapshot, &QueuedAdmission, usize, usize)> =
            if !self.guard_no_burst_cap()
                && let Some(burst) = self.config.burst_cap()
            {
                let any_under_burst = base_candidates
                    .iter()
                    .any(|(_, _, counted, _)| *counted < burst);
                if any_under_burst {
                    base_candidates
                        .into_iter()
                        .filter(|(_, _, counted, _)| *counted < burst)
                        .collect()
                } else {
                    base_candidates
                }
            } else {
                base_candidates
            };

        let selected = if self.guard_fifo_order() {
            burst_filtered.into_iter().min_by_key(|(_, _, _, idx)| *idx)
        } else {
            burst_filtered
                .into_iter()
                .min_by(|(p_a, _, c_a, idx_a), (p_b, _, c_b, idx_b)| {
                    c_a.cmp(c_b)
                        .then_with(|| {
                            if self.guard_no_last_seq_tiebreak() {
                                idx_a.cmp(idx_b)
                            } else {
                                self.last_admitted_seq(&p_a.project_id)
                                    .cmp(&self.last_admitted_seq(&p_b.project_id))
                            }
                        })
                        .then_with(|| p_a.project_id.cmp(&p_b.project_id))
                })
        };

        let Some((project, req, _, _)) = selected else {
            return AdmissionDecision::Denied(GateDenyReason::NoQueuedWork);
        };

        self.next_admit_seq = self.next_admit_seq.saturating_add(1);
        let admit_seq = self.next_admit_seq;
        let project_id = project.project_id.clone();
        let request_id = req.request_id.clone();
        let provider = req.provider.clone();
        self.last_admitted_seq.insert(project_id.clone(), admit_seq);

        if !self.guard_no_inflight_reservation() {
            self.in_flight_reservations.insert(
                start_key(&project_id, &request_id),
                InFlightReservation {
                    request_id: request_id.clone(),
                    project_id: project_id.clone(),
                    provider: provider.clone(),
                    admit_seq,
                    board_ids: BTreeSet::new(),
                    settled: false,
                    shown: false,
                    holders: 1,
                    open_calls: 0,
                },
            );
        }

        AdmissionDecision::Admitted(AdmittedSlice {
            project_id,
            request_id,
            provider,
            admit_seq,
        })
    }

    /// Validates whether attaching a live worker process for `(project_id, provider)` preserves `G1`, `G5`, and fail-closed project checks.
    pub fn check_attach(
        &self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
        project_id: &str,
        provider: &str,
    ) -> AttachDecision {
        if hold_gate.is_active() {
            return AttachDecision::Denied(GateDenyReason::GlobalHoldActive);
        }

        let Some(project) = snapshots.iter().find(|p| p.project_id == project_id) else {
            return AttachDecision::Denied(GateDenyReason::UnknownProject);
        };

        if project.health.is_degraded() {
            return AttachDecision::Denied(GateDenyReason::ProjectDegraded);
        }

        if self.guard_no_global_cap() || self.guard_attach_unchecked() {
            return AttachDecision::Allowed;
        }

        if let Some(proj_cap) = self
            .config
            .effective_project_cap(project.project_cap_override)
            && self.project_live_processes(project) >= proj_cap
        {
            return AttachDecision::Denied(GateDenyReason::ProjectCapacityFull);
        }

        let summary = self.summarize(snapshots);
        if let Some(global_cap) = self.config.effective_global_cap()
            && summary.live_worker_processes >= global_cap
        {
            return AttachDecision::Denied(GateDenyReason::GlobalCapacityFull {
                used: summary.live_worker_processes,
                cap: global_cap,
            });
        }

        if let Some(prov_cap) = self.config.effective_provider_cap(provider) {
            let used = summary
                .provider_live_processes
                .get(provider)
                .copied()
                .unwrap_or(0);
            if used >= prov_cap {
                return AttachDecision::Denied(GateDenyReason::ProviderCapacityFull {
                    provider: provider.to_string(),
                    used,
                    cap: prov_cap,
                });
            }
        }

        AttachDecision::Allowed
    }

    /// Checks `check_attach` and then the host-wide caps again with every other start that no board snapshot shows yet.
    ///
    /// The per-project cap ignores unfinished starts because `af start` enforces `max_live_runs` itself and keeps the refused request queued.
    pub fn check_start(
        &self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
        project_id: &str,
        request: &QueuedAdmission,
    ) -> AttachDecision {
        let provider = request.provider.as_str();
        let decision = self.check_attach(hold_gate, snapshots, project_id, provider);
        if decision != AttachDecision::Allowed || self.guard_no_inflight_reservation() {
            return decision;
        }
        let summary = self.summarize(snapshots);
        let mut global_used = summary.live_worker_processes;
        let mut provider_used = summary
            .provider_live_processes
            .get(provider)
            .copied()
            .unwrap_or(0);
        for start in self.in_flight_reservations.values() {
            if start.project_id == project_id && start.request_id == request.request_id {
                continue;
            }
            let same_provider = start.provider == provider;
            match start.live_slot(snapshots) {
                None if start.shown => {}
                None => {
                    if let Some(child) = self.degraded_host_live_child(snapshots, start) {
                        provider_used += usize::from(same_provider && child.provider != provider);
                    } else {
                        global_used += 1;
                        provider_used += usize::from(same_provider);
                    }
                }
                Some(run) => {
                    provider_used +=
                        usize::from(same_provider && run.attached && run.provider != provider);
                }
            }
        }
        if let Some(cap) = self.config.effective_global_cap()
            && global_used >= cap
        {
            return AttachDecision::Denied(GateDenyReason::GlobalCapacityFull {
                used: global_used,
                cap,
            });
        }
        if let Some(cap) = self.config.effective_provider_cap(provider)
            && provider_used >= cap
        {
            return AttachDecision::Denied(GateDenyReason::ProviderCapacityFull {
                provider: provider.to_string(),
                used: provider_used,
                cap,
            });
        }
        AttachDecision::Allowed
    }

    /// Hands settled starts that the board now shows under their provider over to the snapshot, runs `check_start`, and records the start or one more holder of it.
    pub fn reserve_start(
        &mut self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
        project_id: &str,
        request: &QueuedAdmission,
    ) -> AttachDecision {
        self.in_flight_reservations.retain(|_, start| {
            if !start.settled {
                return true;
            }
            if let Some(run) = start.live_slot(snapshots) {
                start.shown = true;
                return run.provider != start.provider;
            }
            !start.shown
                || snapshots
                    .iter()
                    .any(|p| p.project_id == start.project_id && p.health.is_degraded())
        });
        let filled;
        let snapshots = if self.host_live_children.is_empty() {
            snapshots
        } else {
            let mut copy = snapshots.to_vec();
            self.fill_host_live_children(&mut copy);
            filled = copy;
            filled.as_slice()
        };
        let decision = self.check_start(hold_gate, snapshots, project_id, request);
        if decision != AttachDecision::Allowed {
            return decision;
        }
        let key = start_key(project_id, &request.request_id);
        if let Some(start) = self.in_flight_reservations.get_mut(&key) {
            start.holders += 1;
            return decision;
        }
        self.next_admit_seq = self.next_admit_seq.saturating_add(1);
        self.in_flight_reservations.insert(
            key,
            InFlightReservation {
                request_id: request.request_id.clone(),
                project_id: project_id.to_string(),
                provider: request.provider.clone(),
                admit_seq: self.next_admit_seq,
                board_ids: BTreeSet::new(),
                settled: false,
                shown: false,
                holders: 1,
                open_calls: 0,
            },
        );
        decision
    }

    /// Records that `af start` is about to be called and the identifier under which the board will report its run.
    pub fn open_start_call(&mut self, project_id: &str, request_id: &str, board_id: &str) {
        let key = start_key(project_id, request_id);
        if let Some(start) = self.in_flight_reservations.get_mut(&key) {
            start.board_ids.insert(board_id.to_string());
            start.open_calls += 1;
        }
    }

    /// Records that one call of `af start` returned, whatever its answer was.
    pub fn close_start_call(&mut self, project_id: &str, request_id: &str) {
        let key = start_key(project_id, request_id);
        if let Some(start) = self.in_flight_reservations.get_mut(&key) {
            start.open_calls = start.open_calls.saturating_sub(1);
        }
    }

    /// Keeps the start counted after it ended, until the board shows its run or shows that no such run is live.
    pub fn settle_start(&mut self, project_id: &str, request_id: &str, run_id: Option<&str>) {
        let key = start_key(project_id, request_id);
        if let Some(start) = self.in_flight_reservations.get_mut(&key) {
            start.settled = true;
            start.board_ids.extend(run_id.map(str::to_string));
        }
    }

    /// Drops one holder of a start, and the start itself when no holder is left and no call of it can have left a run.
    pub fn abandon_start(&mut self, project_id: &str, request_id: &str) {
        let key = start_key(project_id, request_id);
        let Some(start) = self.in_flight_reservations.get_mut(&key) else {
            return;
        };
        start.holders = start.holders.saturating_sub(1);
        if start.holders > 0 {
            return;
        }
        start.settled |= start.open_calls > 0;
        if !start.settled {
            self.in_flight_reservations.remove(&key);
        }
    }

    /// Lists ended starts that nobody is calling again and that no board snapshot has shown yet.
    pub fn settled_starts(&self) -> Vec<InFlightReservation> {
        self.in_flight_reservations
            .values()
            .filter(|start| start.has_ended() && !start.shown)
            .cloned()
            .collect()
    }

    /// Releases an ended start unless it is being called again, and reports whether it did.
    pub fn release_ended_start(&mut self, project_id: &str, request_id: &str) -> bool {
        let key = start_key(project_id, request_id);
        let ended = self
            .in_flight_reservations
            .get(&key)
            .is_some_and(InFlightReservation::has_ended);
        ended && self.in_flight_reservations.remove(&key).is_some()
    }

    #[cfg(any(test, feature = "test-support"))]
    fn unreflected_reservations_by_project(
        &self,
        observed: &BTreeSet<StartKey>,
    ) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        if self.guard_no_inflight_reservation() {
            return counts;
        }
        for (key, res) in &self.in_flight_reservations {
            if observed.contains(key) {
                continue;
            }
            *counts.entry(res.project_id.clone()).or_insert(0) += 1;
        }
        counts
    }

    fn run_occupies_slot(&self, run: &LiveRunSlot) -> bool {
        if self.guard_waiting_non_occupying_holds_slot() {
            true
        } else {
            run.waiting.occupies_capacity()
        }
    }

    fn project_counted_healthy(&self, project: &ProjectCapacitySnapshot) -> usize {
        project
            .live_runs
            .iter()
            .filter(|run| self.run_occupies_slot(run))
            .count()
    }

    fn project_view_usage(&self, project: &ProjectCapacitySnapshot) -> usize {
        if project.health.is_degraded() {
            if self.guard_stale_counts_as_zero() {
                0
            } else if self.guard_stale_snapshot_counted() {
                project
                    .frozen_snapshot_counted
                    .unwrap_or_else(|| self.project_counted_healthy(project))
            } else {
                project.host_live_children.len()
            }
        } else {
            self.project_counted_healthy(project)
        }
    }

    fn project_live_processes(&self, project: &ProjectCapacitySnapshot) -> usize {
        if project.health.is_degraded() {
            if self.guard_stale_counts_as_zero() {
                0
            } else {
                project.host_live_children.len()
            }
        } else {
            project.live_runs.iter().filter(|run| run.attached).count()
        }
    }

    fn guard_no_global_cap(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.no_global_cap
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    fn guard_attach_unchecked(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.attach_unchecked
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    fn guard_stale_counts_as_zero(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.stale_counts_as_zero
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    fn guard_stale_snapshot_counted(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.stale_snapshot_counted
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn guard_fifo_order(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.fifo_order
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn guard_no_burst_cap(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.no_burst_cap
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn guard_no_last_seq_tiebreak(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.no_last_seq_tiebreak
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    fn guard_waiting_non_occupying_holds_slot(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.waiting_non_occupying_holds_slot
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn guard_admit_ignores_hold(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.admit_ignores_hold
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }

    fn guard_no_inflight_reservation(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.guards.no_inflight_reservation
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            false
        }
    }
}

fn observed_healthy_starts(snapshots: &[ProjectCapacitySnapshot]) -> BTreeSet<StartKey> {
    let mut ids = BTreeSet::new();
    for project in snapshots {
        if project.health.is_degraded() {
            continue;
        }
        for run in &project.live_runs {
            ids.insert(start_key(&project.project_id, &run.run_id));
            if let Some(req_id) = &run.request_id {
                ids.insert(start_key(&project.project_id, req_id));
            }
        }
    }
    ids
}

/// Thread-safe handle wrapping `FairScheduler` for concurrent multi-project callers.
#[derive(Debug, Clone)]
pub struct SharedFairScheduler {
    inner: Arc<Mutex<FairScheduler>>,
}

impl SharedFairScheduler {
    /// Creates a new thread-safe fair scheduler handle.
    pub fn new(config: FairLimitsConfig) -> Self {
        Self {
            inner: Arc::new(Mutex::new(FairScheduler::new(config))),
        }
    }

    /// Executes `f` against the synchronized scheduler state.
    pub fn with_scheduler<R>(&self, f: impl FnOnce(&mut FairScheduler) -> R) -> R {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }

    /// Wraps a start recorded by `reserve_start` so that dropping it returns the slot unless the start was settled.
    pub fn start_permit(&self, project_id: &str, request_id: &str) -> StartPermit {
        StartPermit {
            fair: self.clone(),
            project_id: project_id.to_string(),
            request_id: request_id.to_string(),
        }
    }

    pub fn track_host_live_child(
        &self,
        run_id: String,
        project_id: String,
        request_id: Option<String>,
        pid: u32,
        provider: String,
    ) -> HostLiveChildGuard {
        let token = self.with_scheduler(|scheduler| {
            scheduler.register_host_live_child(
                run_id.clone(),
                project_id,
                request_id,
                pid,
                provider,
            )
        });
        HostLiveChildGuard {
            fair: self.clone(),
            run_id,
            token,
        }
    }
}

#[derive(Debug)]
pub struct HostLiveChildGuard {
    fair: SharedFairScheduler,
    run_id: String,
    token: u64,
}

impl Drop for HostLiveChildGuard {
    fn drop(&mut self) {
        self.fair.with_scheduler(|scheduler| {
            scheduler.unregister_host_live_child(&self.run_id, self.token)
        });
    }
}

/// Holds the slot of one start from admission until the start ends.
#[derive(Debug)]
pub struct StartPermit {
    fair: SharedFairScheduler,
    project_id: String,
    request_id: String,
}

impl Drop for StartPermit {
    fn drop(&mut self) {
        self.fair.with_scheduler(|scheduler| {
            scheduler.abandon_start(&self.project_id, &self.request_id)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet_projector::{HoldGateError, HoldMode};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_run(id: &str, provider: &str, attached: bool, waiting: WaitingKind) -> LiveRunSlot {
        LiveRunSlot {
            run_id: id.to_string(),
            request_id: Some(id.to_string()),
            provider: provider.to_string(),
            attached,
            waiting,
        }
    }

    fn make_req(id: &str, provider: &str) -> QueuedAdmission {
        QueuedAdmission {
            request_id: id.to_string(),
            provider: provider.to_string(),
        }
    }

    fn make_child(pid: u32, provider: &str) -> HostLiveChild {
        HostLiveChild {
            pid,
            provider: provider.to_string(),
        }
    }

    fn verify_g1_global_cap(guards: PolicyGuards) -> Result<(), String> {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });
        sched.guards = guards;

        let mut p0 = ProjectCapacitySnapshot::healthy("p0");
        p0.live_runs
            .push(make_run("r0", "claude", true, WaitingKind::None));
        p0.live_runs
            .push(make_run("r1", "claude", true, WaitingKind::None));
        let mut p1 = ProjectCapacitySnapshot::healthy("p1");
        p1.queued.push(make_req("q1", "claude"));

        let snaps = vec![p0, p1];
        if let AdmissionDecision::Admitted(slice) = sched.select_next_admission(&hold, &snaps) {
            return Err(format!(
                "G1 violated: admitted {} while global cap 2/2 full",
                slice.request_id
            ));
        }

        let mut r_p0 = ProjectCapacitySnapshot::healthy("p0");
        r_p0.live_runs
            .push(make_run("r0", "claude", true, WaitingKind::None));
        r_p0.live_runs
            .push(make_run("r1", "claude", true, WaitingKind::None));
        let mut r_p1 = ProjectCapacitySnapshot::healthy("p1");
        r_p1.live_runs
            .push(make_run("r2", "claude", false, WaitingKind::None));
        let attach_snaps = vec![r_p0, r_p1];
        if sched.check_attach(&hold, &attach_snaps, "p1", "claude") == AttachDecision::Allowed {
            return Err(
                "G1 violated: allowed attach while live worker processes 2/2 full".to_string(),
            );
        }

        let mut stale_p0 = ProjectCapacitySnapshot::healthy("p0");
        stale_p0.health = ProjectHealth::Stale;
        stale_p0.host_live_children.push(make_child(1001, "claude"));
        stale_p0.host_live_children.push(make_child(1002, "claude"));
        let mut p2 = ProjectCapacitySnapshot::healthy("p2");
        p2.queued.push(make_req("q2", "claude"));
        let stale_snaps = vec![stale_p0, p2];
        if let AdmissionDecision::Admitted(slice) = sched.select_next_admission(&hold, &stale_snaps)
        {
            return Err(format!(
                "G1 violated: admitted {} ignoring stale project's 2 host live_children",
                slice.request_id
            ));
        }

        let mut repeat_sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });
        repeat_sched.guards = guards;
        let mut q_p0 = ProjectCapacitySnapshot::healthy("p0");
        q_p0.queued.push(make_req("dup-req-1", "claude"));
        q_p0.queued.push(make_req("dup-req-2", "claude"));
        q_p0.queued.push(make_req("dup-req-3", "claude"));
        let repeat_snaps = vec![q_p0];
        let d1 = repeat_sched.select_next_admission(&hold, &repeat_snaps);
        let d2 = repeat_sched.select_next_admission(&hold, &repeat_snaps);
        let d3 = repeat_sched.select_next_admission(&hold, &repeat_snaps);
        match (d1, d2, d3) {
            (
                AdmissionDecision::Admitted(s1),
                AdmissionDecision::Admitted(s2),
                AdmissionDecision::Denied(_),
            ) if s1.request_id != s2.request_id => {}
            other => {
                return Err(format!(
                    "G1 violated between polls: expected 2 distinct reservations then denial, got {other:?}"
                ));
            }
        }

        Ok(())
    }

    fn verify_g2_and_fl_l1_fairness(guards: PolicyGuards) -> Result<(), String> {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 4,
            default_provider_cap: 4,
            default_project_max_live_runs: 4,
            ..FairLimitsConfig::default()
        });
        sched.guards = guards;

        let mut p0 = ProjectCapacitySnapshot::healthy("p0");
        p0.live_runs
            .push(make_run("r0", "claude", true, WaitingKind::None));
        p0.live_runs
            .push(make_run("r1", "claude", true, WaitingKind::None));
        p0.queued.push(make_req("q0", "claude"));

        let mut p1 = ProjectCapacitySnapshot::healthy("p1");
        p1.live_runs
            .push(make_run("r2", "claude", true, WaitingKind::None));
        p1.queued.push(make_req("q1", "claude"));

        let snaps = vec![p0, p1];
        match sched.select_next_admission(&hold, &snaps) {
            AdmissionDecision::Admitted(slice) if slice.project_id == "p1" => {}
            other => {
                return Err(format!(
                    "G2 violated: expected p1 (counted=1 < burst=2), got {other:?}"
                ));
            }
        }

        let mut rr_sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });
        rr_sched.guards = guards;

        let mut a = ProjectCapacitySnapshot::healthy("p0");
        a.queued.push(make_req("qa1", "claude"));
        a.queued.push(make_req("qa2", "claude"));
        let mut b = ProjectCapacitySnapshot::healthy("p1");
        b.queued.push(make_req("qb1", "claude"));
        b.queued.push(make_req("qb2", "claude"));
        let mut c = ProjectCapacitySnapshot::healthy("p2");
        c.queued.push(make_req("qc1", "claude"));

        let first_snaps = vec![a.clone(), b.clone()];
        let d1 = rr_sched.select_next_admission(&hold, &first_snaps);
        let d2 = rr_sched.select_next_admission(&hold, &first_snaps);
        let picked_first_two: Vec<(String, String)> = [d1, d2]
            .into_iter()
            .filter_map(|d| match d {
                AdmissionDecision::Admitted(s) => Some((s.project_id, s.request_id)),
                _ => None,
            })
            .collect();
        if picked_first_two.len() != 2
            || picked_first_two[0].0 != "p0"
            || picked_first_two[1].0 != "p1"
        {
            return Err(format!("FL-L1 violated on round 1: {picked_first_two:?}"));
        }

        if let AdmissionDecision::Admitted(extra) =
            rr_sched.select_next_admission(&hold, &first_snaps)
        {
            return Err(format!(
                "G1 violated: admitted {} when 2/2 slots reserved",
                extra.request_id
            ));
        }

        rr_sched.release_reservation(&picked_first_two[0].0, &picked_first_two[0].1);
        rr_sched.release_reservation(&picked_first_two[1].0, &picked_first_two[1].1);
        a.queued.retain(|q| q.request_id != picked_first_two[0].1);
        b.queued.retain(|q| q.request_id != picked_first_two[1].1);

        let third_snaps = vec![a, b, c];
        match rr_sched.select_next_admission(&hold, &third_snaps) {
            AdmissionDecision::Admitted(slice) if slice.project_id == "p2" => Ok(()),
            other => Err(format!(
                "FL-L1 violated: latecomer p2 (last_seq=0) bypassed by previously admitted project: {other:?}"
            )),
        }
    }

    fn verify_g3_waiting_non_occupancy(guards: PolicyGuards) -> Result<(), String> {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });
        sched.guards = guards;

        for (idx, waiting) in [
            WaitingKind::Human,
            WaitingKind::ProviderBackoff,
            WaitingKind::Ci,
        ]
        .into_iter()
        .enumerate()
        {
            let mut p0 = ProjectCapacitySnapshot::healthy("p0");
            p0.live_runs.push(make_run("r0", "claude", false, waiting));
            p0.live_runs.push(make_run("r1", "claude", false, waiting));
            let mut p1 = ProjectCapacitySnapshot::healthy("p1");
            let req_id = format!("q1-{idx}");
            p1.queued.push(make_req(&req_id, "claude"));

            let snaps = vec![p0, p1];
            match sched.select_next_admission(&hold, &snaps) {
                AdmissionDecision::Admitted(slice) if slice.project_id == "p1" => {
                    sched.release_reservation(&slice.project_id, &slice.request_id);
                }
                other => {
                    return Err(format!(
                        "G3 violated: waiting={waiting:?} blocked admission: {other:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    fn verify_g4_stale_live_children_no_deadlock(guards: PolicyGuards) -> Result<(), String> {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });
        sched.guards = guards;

        let mut stale_p0 = ProjectCapacitySnapshot::healthy("p0");
        stale_p0.health = ProjectHealth::LockStuck;
        stale_p0.frozen_snapshot_counted = Some(2);
        stale_p0
            .live_runs
            .push(make_run("r0", "claude", true, WaitingKind::None));
        stale_p0
            .live_runs
            .push(make_run("r1", "claude", true, WaitingKind::None));
        stale_p0.host_live_children.clear();

        let mut p1 = ProjectCapacitySnapshot::healthy("p1");
        p1.queued.push(make_req("q1", "claude"));

        let snaps = vec![stale_p0, p1];
        match sched.select_next_admission(&hold, &snaps) {
            AdmissionDecision::Admitted(slice) if slice.project_id == "p1" => Ok(()),
            other => Err(format!(
                "G4 violated: stale frozen snapshot deadlocked healthy project p1: {other:?}"
            )),
        }
    }

    fn verify_g5_global_hold_drain(
        guards: PolicyGuards,
        clear_before_drain: bool,
    ) -> Result<(), String> {
        let mut hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        sched.guards = guards;
        hold.activate(1, HoldMode::Cancel)
            .map_err(|e| e.to_string())?;

        let mut p0 = ProjectCapacitySnapshot::healthy("p0");
        p0.queued.push(make_req("q0", "claude"));
        let snaps = vec![p0];

        if let AdmissionDecision::Admitted(slice) = sched.select_next_admission(&hold, &snaps) {
            return Err(format!(
                "G5 violated: admitted {} during active global hold",
                slice.request_id
            ));
        }

        let mut registry = BTreeMap::new();
        registry.insert("p0".to_string(), ProjectSyncHealth::Healthy);
        registry.insert("p1".to_string(), ProjectSyncHealth::Healthy);

        if clear_before_drain {
            hold.force_clear_unchecked_for_test();
        }
        if !hold.is_active() {
            return Err("G5 violated: cleared global hold before all projects drained".to_string());
        }

        if hold.clear(1, &registry).is_ok() {
            return Err("G5 violated: cleared global hold before all projects drained".to_string());
        }

        hold.mark_project_drained(1, "p0", ProjectSyncHealth::Healthy)
            .map_err(|e| e.to_string())?;
        if hold.clear(1, &registry).is_ok() {
            return Err("G5 violated: cleared global hold with p1 still undrained".to_string());
        }

        hold.mark_project_drained(1, "p1", ProjectSyncHealth::Healthy)
            .map_err(|e| e.to_string())?;
        hold.clear(1, &registry)
            .map_err(|e| format!("G5 unexpected clear error after all drained: {e}"))?;
        Ok(())
    }

    #[test]
    fn production_defaults_satisfy_g1_through_g5_and_fl_l1() {
        let clean = PolicyGuards::default();
        verify_g1_global_cap(clean).expect("G1 must pass");
        verify_g2_and_fl_l1_fairness(clean).expect("G2 and FL-L1 must pass");
        verify_g3_waiting_non_occupancy(clean).expect("G3 must pass");
        verify_g4_stale_live_children_no_deadlock(clean).expect("G4 must pass");
        verify_g5_global_hold_drain(clean, false).expect("G5 must pass");
    }

    #[test]
    fn disable_to_fail_mutations_break_expected_invariants() {
        assert!(
            verify_g1_global_cap(PolicyGuards {
                no_global_cap: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g1_global_cap(PolicyGuards {
                attach_unchecked: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g1_global_cap(PolicyGuards {
                stale_counts_as_zero: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g1_global_cap(PolicyGuards {
                no_inflight_reservation: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g2_and_fl_l1_fairness(PolicyGuards {
                fifo_order: true,
                no_burst_cap: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g2_and_fl_l1_fairness(PolicyGuards {
                no_last_seq_tiebreak: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g3_waiting_non_occupancy(PolicyGuards {
                waiting_non_occupying_holds_slot: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g4_stale_live_children_no_deadlock(PolicyGuards {
                stale_snapshot_counted: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g5_global_hold_drain(
                PolicyGuards {
                    admit_ignores_hold: true,
                    ..PolicyGuards::default()
                },
                false,
            )
            .is_err()
        );
        assert!(verify_g5_global_hold_drain(PolicyGuards::default(), true).is_err());
    }

    #[test]
    fn fifty_project_round_robin_fairness_and_latecomer_priority_with_cap_enforcement() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 8,
            default_provider_cap: 6,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });

        let mut projects: Vec<ProjectCapacitySnapshot> = (0..49)
            .map(|i| {
                let mut p = ProjectCapacitySnapshot::healthy(format!("proj-{i:02}"));
                let prov = if i % 2 == 0 { "claude" } else { "codex" };
                p.queued.push(make_req(&format!("req-{i:02}-a"), prov));
                p.queued.push(make_req(&format!("req-{i:02}-b"), prov));
                p
            })
            .collect();

        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut active_wave: Vec<(String, String)> = Vec::new();
        let mut admitted_total = 0usize;

        while admitted_total < 49 {
            match sched.select_next_admission(&hold, &projects) {
                AdmissionDecision::Admitted(slice) => {
                    *counts.entry(slice.project_id.clone()).or_insert(0) += 1;
                    active_wave.push((slice.project_id, slice.request_id));
                    admitted_total += 1;
                    assert!(active_wave.len() <= 8);
                    if active_wave.len() == 8 && admitted_total < 49 {
                        assert!(matches!(
                            sched.select_next_admission(&hold, &projects),
                            AdmissionDecision::Denied(GateDenyReason::GlobalCapacityFull {
                                used: 8,
                                cap: 8,
                            })
                        ));
                        for (pid, rid) in active_wave.drain(..) {
                            sched.release_reservation(&pid, &rid);
                            if let Some(proj) = projects.iter_mut().find(|p| p.project_id == pid) {
                                proj.queued.retain(|q| q.request_id != rid);
                            }
                        }
                    }
                }
                other => panic!("unexpected denial before wave full: {other:?}"),
            }
        }

        for (pid, rid) in active_wave.drain(..) {
            sched.release_reservation(&pid, &rid);
            if let Some(proj) = projects.iter_mut().find(|p| p.project_id == pid) {
                proj.queued.retain(|q| q.request_id != rid);
            }
        }

        assert_eq!(counts.len(), 49);
        assert!(counts.values().all(|&c| c == 1));

        let mut latecomer = ProjectCapacitySnapshot::healthy("proj-49-late");
        latecomer.queued.push(make_req("req-49-late", "claude"));
        projects.push(latecomer);

        match sched.select_next_admission(&hold, &projects) {
            AdmissionDecision::Admitted(slice) => {
                assert_eq!(slice.project_id, "proj-49-late");
                assert_eq!(slice.admit_seq, 50);
            }
            other => panic!("expected latecomer to win immediately, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_request_id_and_reconcile_prevent_over_admission_and_double_counting() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });

        let mut p0 = ProjectCapacitySnapshot::healthy("p0");
        p0.queued.push(make_req("req-only", "claude"));
        let mut snaps = vec![p0];

        let first = sched.select_next_admission(&hold, &snaps);
        assert!(matches!(first, AdmissionDecision::Admitted(_)));
        assert_eq!(
            sched.select_next_admission(&hold, &snaps),
            AdmissionDecision::Denied(GateDenyReason::AllQueuedReserved)
        );
        assert_eq!(sched.summarize(&snaps).global_usage, 1);

        snaps[0].queued.clear();
        snaps[0]
            .live_runs
            .push(make_run("req-only", "claude", true, WaitingKind::None));
        assert_eq!(sched.summarize(&snaps).global_usage, 1);
        assert_eq!(sched.reconcile_reservations(&snaps), 1);
        assert!(sched.in_flight_reservations().is_empty());
    }

    #[test]
    fn attached_waiting_worker_counts_toward_g1_attach_and_unknown_project_fails_closed() {
        let hold = GlobalHoldGate::default();
        let sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });

        let mut p0 = ProjectCapacitySnapshot::healthy("p0");
        p0.live_runs
            .push(make_run("r0", "claude", true, WaitingKind::Human));
        p0.live_runs
            .push(make_run("r1", "claude", true, WaitingKind::ProviderBackoff));
        let p1 = ProjectCapacitySnapshot::healthy("p1");
        let snaps = vec![p0, p1];

        let summary = sched.summarize(&snaps);
        assert_eq!(summary.global_usage, 0);
        assert_eq!(summary.live_worker_processes, 2);
        assert_eq!(
            sched.check_attach(&hold, &snaps, "p1", "claude"),
            AttachDecision::Denied(GateDenyReason::GlobalCapacityFull { used: 2, cap: 2 })
        );
        assert_eq!(
            sched.check_attach(&hold, &snaps, "unregistered-proj", "claude"),
            AttachDecision::Denied(GateDenyReason::UnknownProject)
        );

        let passthrough = FairScheduler::new(FairLimitsConfig::from_env_value(Some("1")));
        assert_eq!(
            passthrough.check_attach(&hold, &snaps, "unregistered-proj", "claude"),
            AttachDecision::Denied(GateDenyReason::UnknownProject)
        );
    }

    #[test]
    fn per_provider_cap_and_non_hol_provider_fallback() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 8,
            default_provider_cap: 6,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });

        let mut snapshots = Vec::new();
        for i in 0..3 {
            let mut p = ProjectCapacitySnapshot::healthy(format!("busy-{i}"));
            p.live_runs
                .push(make_run("r1", "claude", true, WaitingKind::None));
            p.live_runs
                .push(make_run("r2", "claude", true, WaitingKind::None));
            snapshots.push(p);
        }

        let mut mixed = ProjectCapacitySnapshot::healthy("mixed");
        mixed.queued.push(make_req("req-claude", "claude"));
        mixed.queued.push(make_req("req-codex", "codex"));
        snapshots.push(mixed);

        match sched.select_next_admission(&hold, &snapshots) {
            AdmissionDecision::Admitted(slice) => {
                assert_eq!(slice.project_id, "mixed");
                assert_eq!(slice.provider, "codex");
                assert_eq!(slice.request_id, "req-codex");
            }
            other => panic!("expected codex request to bypass saturated claude cap, got {other:?}"),
        }

        assert_eq!(
            sched.check_attach(&hold, &snapshots, "mixed", "claude"),
            AttachDecision::Denied(GateDenyReason::ProviderCapacityFull {
                provider: "claude".to_string(),
                used: 6,
                cap: 6,
            })
        );
        assert_eq!(
            sched.check_attach(&hold, &snapshots, "mixed", "codex"),
            AttachDecision::Allowed
        );
    }

    #[test]
    fn class_b_off_passthrough_bypasses_caps_but_enforces_class_a_hold() {
        assert!(is_class_b_disabled_value(Some("1")));
        assert!(is_class_b_disabled_value(Some(" 1 ")));
        assert!(!is_class_b_disabled_value(Some("0")));
        assert!(!is_class_b_disabled_value(None));

        let cfg = FairLimitsConfig::from_env_value(Some("1"));
        assert!(cfg.class_b_off);
        assert_eq!(cfg.effective_global_cap(), None);
        assert_eq!(cfg.effective_provider_cap("claude"), None);
        assert_eq!(cfg.effective_project_cap(Some(2)), None);
        assert_eq!(cfg.burst_cap(), None);

        let mut hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(cfg);
        let mut p0 = ProjectCapacitySnapshot::healthy("p0");
        for i in 0..12 {
            p0.live_runs.push(make_run(
                &format!("r-{i}"),
                "claude",
                true,
                WaitingKind::None,
            ));
        }
        p0.queued.push(make_req("q-over-cap-1", "claude"));
        p0.queued.push(make_req("q-over-cap-2", "claude"));
        let snaps = vec![p0];

        assert!(matches!(
            sched.select_next_admission(&hold, &snaps),
            AdmissionDecision::Admitted(_)
        ));
        assert_eq!(
            sched.check_attach(&hold, &snaps, "p0", "claude"),
            AttachDecision::Allowed
        );

        hold.activate(42, HoldMode::Cancel).expect("activate hold");
        assert_eq!(
            sched.select_next_admission(&hold, &snaps),
            AdmissionDecision::Denied(GateDenyReason::GlobalHoldActive)
        );
        assert_eq!(
            sched.check_attach(&hold, &snaps, "p0", "claude"),
            AttachDecision::Denied(GateDenyReason::GlobalHoldActive)
        );

        let mut registry = BTreeMap::new();
        registry.insert("p0".to_string(), ProjectSyncHealth::Healthy);
        assert!(matches!(
            hold.clear(42, &registry),
            Err(HoldGateError::UndrainedProjects { .. })
        ));
        hold.mark_project_drained(42, "p0", ProjectSyncHealth::Healthy)
            .expect("drain p0");
        hold.clear(42, &registry).expect("clear after drain");
        assert!(matches!(
            sched.select_next_admission(&hold, &snaps),
            AdmissionDecision::Admitted(_)
        ));
    }

    #[test]
    fn burst_cap_prevents_monopoly_but_remains_work_conserving() {
        let hold = GlobalHoldGate::default();
        let cfg = FairLimitsConfig::default();
        assert_eq!(cfg.burst_cap(), Some(4));

        let mut sched = FairScheduler::new(cfg);
        let mut heavy = ProjectCapacitySnapshot::healthy("heavy");
        for i in 0..4 {
            heavy.live_runs.push(make_run(
                &format!("h-{i}"),
                "claude",
                true,
                WaitingKind::None,
            ));
        }
        heavy.project_cap_override = Some(8);
        heavy.queued.push(make_req("h-next", "codex"));

        let mut light = ProjectCapacitySnapshot::healthy("light");
        light
            .live_runs
            .push(make_run("l-0", "codex", true, WaitingKind::None));
        light.queued.push(make_req("l-next", "codex"));

        let both = vec![heavy.clone(), light];
        match sched.select_next_admission(&hold, &both) {
            AdmissionDecision::Admitted(slice) => {
                assert_eq!(slice.project_id, "light");
                sched.release_reservation(&slice.project_id, &slice.request_id);
            }
            other => panic!("expected light project under burst cap to win, got {other:?}"),
        }

        let alone = vec![heavy];
        match sched.select_next_admission(&hold, &alone) {
            AdmissionDecision::Admitted(slice) => assert_eq!(slice.project_id, "heavy"),
            other => panic!("expected work-conserving admission when alone, got {other:?}"),
        }
    }

    #[test]
    fn concurrent_shared_scheduler_respects_global_cap_even_with_stale_snapshots() {
        let hold = GlobalHoldGate::default();
        let shared = SharedFairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 8,
            default_provider_cap: 8,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });

        let snaps: Arc<Vec<ProjectCapacitySnapshot>> = Arc::new(
            (0..20)
                .map(|i| {
                    let mut p = ProjectCapacitySnapshot::healthy(format!("p-{i:02}"));
                    p.queued.push(make_req(&format!("q-{i:02}"), "claude"));
                    p
                })
                .collect(),
        );
        let admitted_total = Arc::new(AtomicUsize::new(0));
        let seen_ids: Arc<Mutex<BTreeSet<String>>> = Arc::new(Mutex::new(BTreeSet::new()));

        std::thread::scope(|scope| {
            for _ in 0..16 {
                let sched = shared.clone();
                let snaps = Arc::clone(&snaps);
                let counter = Arc::clone(&admitted_total);
                let ids = Arc::clone(&seen_ids);
                let hold_ref = &hold;
                scope.spawn(move || {
                    for _ in 0..4 {
                        let decision =
                            sched.with_scheduler(|s| s.select_next_admission(hold_ref, &snaps));
                        if let AdmissionDecision::Admitted(slice) = decision {
                            counter.fetch_add(1, Ordering::SeqCst);
                            let inserted = ids.lock().expect("ids lock").insert(slice.request_id);
                            assert!(inserted, "duplicate request_id admitted concurrently");
                        }
                    }
                });
            }
        });

        assert_eq!(admitted_total.load(Ordering::SeqCst), 8);
        assert_eq!(seen_ids.lock().expect("ids lock").len(), 8);
        assert!(!UNSHIP_TRIGGER.is_empty());
    }

    #[test]
    fn attach_enforces_project_cap_and_health_conversion() {
        let hold = GlobalHoldGate::default();
        let sched = FairScheduler::new(FairLimitsConfig::default());

        let mut p = ProjectCapacitySnapshot::healthy("p-ok");
        p.live_runs
            .push(make_run("r1", "claude", true, WaitingKind::None));
        p.live_runs
            .push(make_run("r2", "claude", true, WaitingKind::None));
        p.live_runs
            .push(make_run("r3", "codex", false, WaitingKind::None));
        let snaps = vec![p];
        assert_eq!(
            sched.check_attach(&hold, &snaps, "p-ok", "codex"),
            AttachDecision::Denied(GateDenyReason::ProjectCapacityFull)
        );
        assert_eq!(
            ProjectHealth::from(ProjectSyncHealth::Stale),
            ProjectHealth::Stale
        );
    }

    #[test]
    fn degraded_only_queue_returns_project_degraded_not_all_reserved() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig::default());

        for health in [ProjectHealth::Stale, ProjectHealth::LockStuck] {
            let mut p = ProjectCapacitySnapshot::healthy("p-degraded");
            p.health = health;
            p.queued.push(make_req("q-stuck", "claude"));
            let snaps = vec![p];
            assert_eq!(
                sched.select_next_admission(&hold, &snaps),
                AdmissionDecision::Denied(GateDenyReason::ProjectDegraded)
            );
        }
    }

    #[test]
    fn degraded_project_counts_tracked_host_children_without_double_counting_reservations() {
        let hold = GlobalHoldGate::default();
        let fair = SharedFairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });

        let stale = |health| {
            let mut p0 = ProjectCapacitySnapshot::healthy("p0");
            p0.health = health;
            let p1 = ProjectCapacitySnapshot::healthy("p1");
            vec![p0, p1]
        };

        let g1 = fair.track_host_live_child(
            "r-1".to_string(),
            "p0".to_string(),
            None,
            101,
            "claude".to_string(),
        );

        for health in [ProjectHealth::Stale, ProjectHealth::LockStuck] {
            let mut snaps = stale(health);
            fair.with_scheduler(|s| s.fill_host_live_children(&mut snaps));
            assert_eq!(snaps[0].host_live_children.len(), 1);
            let summary = fair.with_scheduler(|s| s.summarize(&snaps));
            assert_eq!(summary.global_usage, 1);
            assert_eq!(summary.live_worker_processes, 1);
            assert_eq!(summary.provider_usage.get("claude"), Some(&1));
            assert_eq!(summary.provider_live_processes.get("claude"), Some(&1));
            assert_eq!(summary.degraded_projects, 1);
        }

        let mut snaps = stale(ProjectHealth::Stale);
        assert_eq!(
            fair.with_scheduler(|s| {
                s.reserve_start(&hold, &snaps, "p0", &make_req("q-1", "claude"))
            }),
            AttachDecision::Denied(GateDenyReason::ProjectDegraded)
        );

        let p0_healthy = ProjectCapacitySnapshot::healthy("p0");
        let p1_healthy = ProjectCapacitySnapshot::healthy("p1");
        assert_eq!(
            fair.with_scheduler(|s| {
                let d = s.reserve_start(
                    &hold,
                    &[p0_healthy, p1_healthy],
                    "p0",
                    &make_req("q-1", "claude"),
                );
                s.open_start_call("p0", "q-1", "r-1");
                d
            }),
            AttachDecision::Allowed
        );
        fair.with_scheduler(|s| s.fill_host_live_children(&mut snaps));
        let dedup_summary = fair.with_scheduler(|s| s.summarize(&snaps));
        assert_eq!(dedup_summary.global_usage, 1);
        assert_eq!(dedup_summary.live_worker_processes, 1);
        assert_eq!(dedup_summary.provider_usage.get("claude"), Some(&1));
        assert_eq!(dedup_summary.active_reservations, 0);
        assert_eq!(
            fair.with_scheduler(|s| s.check_start(&hold, &snaps, "p1", &make_req("q-2", "claude"))),
            AttachDecision::Allowed
        );

        let fair_req = SharedFairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });
        let p0_healthy = ProjectCapacitySnapshot::healthy("p0");
        let p1_healthy = ProjectCapacitySnapshot::healthy("p1");
        assert_eq!(
            fair_req.with_scheduler(|s| {
                let d = s.reserve_start(
                    &hold,
                    &[p0_healthy, p1_healthy],
                    "p0",
                    &make_req("q-req", "claude"),
                );
                s.settle_start("p0", "q-req", None);
                d
            }),
            AttachDecision::Allowed
        );
        let g_req = fair_req.track_host_live_child(
            "r-req-unknown".to_string(),
            "p0".to_string(),
            Some("q-req".to_string()),
            201,
            "claude".to_string(),
        );
        let mut req_snaps = stale(ProjectHealth::Stale);
        fair_req.with_scheduler(|s| s.fill_host_live_children(&mut req_snaps));
        let req_summary = fair_req.with_scheduler(|s| s.summarize(&req_snaps));
        assert_eq!(req_summary.global_usage, 1);
        assert_eq!(req_summary.live_worker_processes, 1);
        assert_eq!(req_summary.provider_usage.get("claude"), Some(&1));
        assert_eq!(req_summary.active_reservations, 0);
        assert_eq!(
            fair_req.with_scheduler(|s| s.check_start(
                &hold,
                &req_snaps,
                "p1",
                &make_req("q-next", "claude")
            )),
            AttachDecision::Allowed
        );
        drop(g_req);

        let g2 = fair.track_host_live_child(
            "r-2".to_string(),
            "p0".to_string(),
            None,
            102,
            "claude".to_string(),
        );
        let mut two_child_snaps = stale(ProjectHealth::Stale);
        fair.with_scheduler(|s| s.fill_host_live_children(&mut two_child_snaps));
        let two_summary = fair.with_scheduler(|s| s.summarize(&two_child_snaps));
        assert_eq!(two_summary.global_usage, 2);
        assert_eq!(two_summary.live_worker_processes, 2);
        assert_eq!(
            fair.with_scheduler(|s| s.check_start(
                &hold,
                &two_child_snaps,
                "p1",
                &make_req("q-2", "claude")
            )),
            AttachDecision::Denied(GateDenyReason::GlobalCapacityFull { used: 2, cap: 2 })
        );

        let replacement = fair.track_host_live_child(
            "r-1".to_string(),
            "p0".to_string(),
            None,
            103,
            "claude".to_string(),
        );
        drop(g1);
        let mut after_old_drop = stale(ProjectHealth::Stale);
        fair.with_scheduler(|s| s.fill_host_live_children(&mut after_old_drop));
        assert_eq!(after_old_drop[0].host_live_children.len(), 2);

        drop(replacement);
        drop(g2);
        let mut after_all_drop = stale(ProjectHealth::Stale);
        fair.with_scheduler(|s| s.fill_host_live_children(&mut after_all_drop));
        assert!(after_all_drop[0].host_live_children.is_empty());
        assert_eq!(
            fair.with_scheduler(|s| s.check_start(
                &hold,
                &after_all_drop,
                "p1",
                &make_req("q-2", "claude")
            )),
            AttachDecision::Allowed
        );
    }
}
