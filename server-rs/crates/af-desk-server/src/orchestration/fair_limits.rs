use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Environment variable disabling Class B global/provider/project capacity caps while preserving Class A global hold enforcement.
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

/// Unship condition under which this Class B scheduler module can be deleted in a single commit.
pub const UNSHIP_TRIGGER: &str = "Remove when af core natively owns global capacity limits, per-provider caps, and cross-project fair scheduling.";

/// Default host-wide concurrent live worker cap.
pub const DEFAULT_MAX_GLOBAL_LIVE_RUNS: usize = 8;

/// Default per-provider concurrent live worker cap (`C_prov`).
pub const DEFAULT_PROVIDER_CAP: usize = 6;

/// Default per-project concurrent live run cap (`max_live_runs`).
pub const DEFAULT_PROJECT_MAX_LIVE_RUNS: usize = 2;

/// Returns true when `raw` enables Class B pass-through mode (`"1"`).
pub fn is_class_b_disabled_value(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| v.trim() == "1")
}

/// Returns true when `AFDESK_B_OFF=1` is set in the process environment.
pub fn is_class_b_disabled() -> bool {
    is_class_b_disabled_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

/// Stable `af-board/1` waiting classification governing whether a live run occupies a capacity slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    /// Actively running without a waiting blocker; occupies a slot.
    None,
    /// Waiting for controller progression tick; occupies a slot.
    Controller,
    /// Waiting for human input; does not occupy a slot (`G3`).
    Human,
    /// Waiting on provider backoff; does not occupy a slot (`G3`).
    ProviderBackoff,
    /// Waiting on CI checks; does not occupy a slot (`G3`).
    Ci,
}

impl WaitingKind {
    /// Returns true when a live run in this waiting state occupies global, provider, and project capacity.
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

impl From<super::fleet_projector::ProjectSyncHealth> for ProjectHealth {
    fn from(health: super::fleet_projector::ProjectSyncHealth) -> Self {
        match health {
            super::fleet_projector::ProjectSyncHealth::Healthy => Self::Healthy,
            super::fleet_projector::ProjectSyncHealth::Stale => Self::Stale,
            super::fleet_projector::ProjectSyncHealth::LockStuck => Self::LockStuck,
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
        Self::from_env_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
    }

    /// Builds configuration from an explicit optional `AFDESK_B_OFF` string value.
    pub fn from_env_value(raw: Option<&str>) -> Self {
        Self {
            class_b_off: is_class_b_disabled_value(raw),
            ..Self::default()
        }
    }

    /// Returns a copy with `class_b_off` set to `off`.
    pub fn with_class_b_off(mut self, off: bool) -> Self {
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
    /// Provider running or assigned to this run.
    pub provider: String,
    /// True when a host worker process is currently attached to this run.
    pub attached: bool,
    /// Current waiting classification for capacity accounting.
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

/// Class A global hold drain gate state (`G5`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GlobalHoldGate {
    active_generation: Option<u64>,
    drained_projects: BTreeSet<String>,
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

    /// Returns the set of projects that have reported `hold.drained` for the active generation.
    pub fn drained_projects(&self) -> &BTreeSet<String> {
        &self.drained_projects
    }
}

/// Errors returned when managing the Class A global hold drain gate (`G5`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HoldGateError {
    /// Attempted to record drain or clear hold when no global hold is active.
    #[error("global hold is not active")]
    HoldNotActive,
    /// Attempted to mark a degraded project as drained while its repository lock/snapshot is stuck.
    #[error("project {project_id} is degraded ({health:?}) and cannot be marked drained")]
    DegradedProject {
        project_id: String,
        health: ProjectHealth,
    },
    /// Attempted to clear a global hold before every registered project emitted `hold.drained`.
    #[error("cannot clear global hold before all projects are drained: {missing:?}")]
    UndrainedProjects { missing: Vec<String> },
}

/// Reason why admission or attach was denied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateDenyReason {
    /// Class A global hold is active (`G5`); enforced even when `AFDESK_B_OFF=1`.
    GlobalHoldActive,
    /// No queued slices exist across any eligible project.
    NoQueuedWork,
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
    /// Next slice selected for admission.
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
    /// Total admission-counted occupancy across all projects (`view` sum).
    pub global_usage: usize,
    /// Total currently attached live worker processes across all projects (`procs` sum).
    pub live_worker_processes: usize,
    /// Per-provider admission-counted occupancy.
    pub provider_usage: BTreeMap<String, usize>,
    /// Per-provider currently attached live worker processes.
    pub provider_live_processes: BTreeMap<String, usize>,
    /// Count of degraded (`Stale` or `LockStuck`) projects accounted via host `live_children`.
    pub degraded_projects: usize,
}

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
    clear_before_drain: bool,
}

/// Stateful Class B fair scheduler with Class A global hold drain enforcement.
#[derive(Debug, Clone)]
pub struct FairScheduler {
    config: FairLimitsConfig,
    next_admit_seq: u64,
    last_admitted_seq: BTreeMap<String, u64>,
    hold_gate: GlobalHoldGate,
    guards: PolicyGuards,
}

impl FairScheduler {
    /// Creates a new scheduler with the supplied configuration.
    pub fn new(config: FairLimitsConfig) -> Self {
        Self {
            config,
            next_admit_seq: 0,
            last_admitted_seq: BTreeMap::new(),
            hold_gate: GlobalHoldGate::default(),
            guards: PolicyGuards::default(),
        }
    }

    /// Creates a new scheduler reading `AFDESK_B_OFF` from the environment.
    pub fn from_env() -> Self {
        Self::new(FairLimitsConfig::from_env())
    }

    /// Returns the active scheduler configuration.
    pub fn config(&self) -> &FairLimitsConfig {
        &self.config
    }

    /// Updates the scheduler configuration while preserving fairness sequence history and hold state.
    pub fn set_config(&mut self, config: FairLimitsConfig) {
        self.config = config;
    }

    /// Returns the Class A global hold gate state.
    pub fn hold_gate(&self) -> &GlobalHoldGate {
        &self.hold_gate
    }

    /// Returns the last monotonic admission sequence recorded for `project_id`, or `0` if never admitted.
    pub fn last_admitted_seq(&self, project_id: &str) -> u64 {
        self.last_admitted_seq.get(project_id).copied().unwrap_or(0)
    }

    /// Activates a Class A global hold generation, resetting per-project drain confirmations (`G5`).
    pub fn activate_global_hold(&mut self, generation: u64) {
        self.hold_gate.active_generation = Some(generation);
        self.hold_gate.drained_projects.clear();
    }

    /// Marks `project_id` as drained for the active global hold generation (`hold.drained`).
    pub fn mark_project_drained(
        &mut self,
        project_id: impl Into<String>,
        health: ProjectHealth,
    ) -> Result<(), HoldGateError> {
        if !self.hold_gate.is_active() {
            return Err(HoldGateError::HoldNotActive);
        }
        let pid = project_id.into();
        if health.is_degraded() {
            return Err(HoldGateError::DegradedProject {
                project_id: pid,
                health,
            });
        }
        self.hold_gate.drained_projects.insert(pid);
        Ok(())
    }

    /// Returns true only when a global hold is active and every registered project has reported `hold.drained`.
    pub fn all_projects_drained<'a, I>(&self, registered_projects: I) -> bool
    where
        I: IntoIterator<Item = &'a str>,
    {
        if !self.hold_gate.is_active() {
            return false;
        }
        registered_projects
            .into_iter()
            .all(|pid| self.hold_gate.drained_projects.contains(pid))
    }

    /// Clears the active Class A global hold only after every registered project has reported `hold.drained` (`G5`).
    pub fn clear_global_hold<'a, I>(&mut self, registered_projects: I) -> Result<(), HoldGateError>
    where
        I: IntoIterator<Item = &'a str>,
    {
        if !self.hold_gate.is_active() {
            return Err(HoldGateError::HoldNotActive);
        }
        if !self.guards.clear_before_drain {
            let missing: Vec<String> = registered_projects
                .into_iter()
                .filter(|pid| !self.hold_gate.drained_projects.contains(*pid))
                .map(ToOwned::to_owned)
                .collect();
            if !missing.is_empty() {
                return Err(HoldGateError::UndrainedProjects { missing });
            }
        }
        self.hold_gate.active_generation = None;
        self.hold_gate.drained_projects.clear();
        Ok(())
    }

    /// Computes fleet-wide admission and attach occupancy across all project snapshots.
    pub fn summarize(&self, snapshots: &[ProjectCapacitySnapshot]) -> FleetCapacitySummary {
        let mut summary = FleetCapacitySummary {
            global_usage: 0,
            live_worker_processes: 0,
            provider_usage: BTreeMap::new(),
            provider_live_processes: BTreeMap::new(),
            degraded_projects: 0,
        };

        for project in snapshots {
            let view = self.project_view_usage(project);
            let procs = self.project_live_processes(project);
            summary.global_usage = summary.global_usage.saturating_add(view);
            summary.live_worker_processes = summary.live_worker_processes.saturating_add(procs);

            if project.health.is_degraded() {
                summary.degraded_projects += 1;
                if !self.guards.stale_counts_as_zero && !self.guards.stale_snapshot_counted {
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
                    if run.attached && self.run_occupies_slot(run) {
                        *summary
                            .provider_live_processes
                            .entry(run.provider.clone())
                            .or_insert(0) += 1;
                    }
                }
            }
        }

        summary
    }

    /// Selects and records the next fair admission across all projects (`G1`–`G5`, `FL-L1`).
    pub fn select_next_admission(
        &mut self,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> AdmissionDecision {
        if self.hold_gate.is_active() && !self.guards.admit_ignores_hold {
            return AdmissionDecision::Denied(GateDenyReason::GlobalHoldActive);
        }

        let summary = self.summarize(snapshots);
        if !self.guards.no_global_cap
            && let Some(global_cap) = self.config.effective_global_cap()
            && summary.global_usage >= global_cap
        {
            return AdmissionDecision::Denied(GateDenyReason::GlobalCapacityFull {
                used: summary.global_usage,
                cap: global_cap,
            });
        }

        let mut saw_any_queued = false;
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
                continue;
            }
            let counted = self.project_counted_healthy(project);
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
            return AdmissionDecision::Denied(GateDenyReason::ProjectDegraded);
        }

        let burst_filtered: Vec<(&ProjectCapacitySnapshot, &QueuedAdmission, usize, usize)> =
            if !self.guards.no_burst_cap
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

        let selected = if self.guards.fifo_order {
            burst_filtered.into_iter().min_by_key(|(_, _, _, idx)| *idx)
        } else {
            burst_filtered
                .into_iter()
                .min_by(|(p_a, _, c_a, idx_a), (p_b, _, c_b, idx_b)| {
                    c_a.cmp(c_b)
                        .then_with(|| {
                            if self.guards.no_last_seq_tiebreak {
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
        self.last_admitted_seq
            .insert(project.project_id.clone(), admit_seq);

        AdmissionDecision::Admitted(AdmittedSlice {
            project_id: project.project_id.clone(),
            request_id: req.request_id.clone(),
            provider: req.provider.clone(),
            admit_seq,
        })
    }

    /// Validates whether attaching a live worker process for `(project_id, provider)` preserves `G1` and `G5`.
    pub fn check_attach(
        &self,
        snapshots: &[ProjectCapacitySnapshot],
        project_id: &str,
        provider: &str,
    ) -> AttachDecision {
        if self.hold_gate.is_active() {
            return AttachDecision::Denied(GateDenyReason::GlobalHoldActive);
        }

        if let Some(project) = snapshots.iter().find(|p| p.project_id == project_id) {
            if project.health.is_degraded() {
                return AttachDecision::Denied(GateDenyReason::ProjectDegraded);
            }
            if !self.guards.no_global_cap
                && !self.guards.attach_unchecked
                && let Some(proj_cap) = self
                    .config
                    .effective_project_cap(project.project_cap_override)
                && self.project_live_processes(project) >= proj_cap
            {
                return AttachDecision::Denied(GateDenyReason::ProjectCapacityFull);
            }
        }

        if self.guards.no_global_cap || self.guards.attach_unchecked {
            return AttachDecision::Allowed;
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

    fn run_occupies_slot(&self, run: &LiveRunSlot) -> bool {
        if self.guards.waiting_non_occupying_holds_slot {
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
            if self.guards.stale_counts_as_zero {
                0
            } else if self.guards.stale_snapshot_counted {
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
            if self.guards.stale_counts_as_zero {
                0
            } else {
                project.host_live_children.len()
            }
        } else {
            project
                .live_runs
                .iter()
                .filter(|run| run.attached && self.run_occupies_slot(run))
                .count()
        }
    }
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_run(id: &str, provider: &str, attached: bool, waiting: WaitingKind) -> LiveRunSlot {
        LiveRunSlot {
            run_id: id.to_string(),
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
        if let AdmissionDecision::Admitted(slice) = sched.select_next_admission(&snaps) {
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
        if sched.check_attach(&attach_snaps, "p1", "claude") == AttachDecision::Allowed {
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
        if let AdmissionDecision::Admitted(slice) = sched.select_next_admission(&stale_snaps) {
            return Err(format!(
                "G1 violated: admitted {} ignoring stale project's 2 host live_children",
                slice.request_id
            ));
        }
        Ok(())
    }

    fn verify_g2_and_fl_l1_fairness(guards: PolicyGuards) -> Result<(), String> {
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
        match sched.select_next_admission(&snaps) {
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
        let mut c = ProjectCapacitySnapshot::healthy("p2");
        c.queued.push(make_req("qc1", "claude"));

        let first_snaps = vec![a.clone(), b.clone()];
        let d1 = rr_sched.select_next_admission(&first_snaps);
        let d2 = rr_sched.select_next_admission(&first_snaps);
        let picked_first_two: Vec<String> = [d1, d2]
            .into_iter()
            .filter_map(|d| match d {
                AdmissionDecision::Admitted(s) => Some(s.project_id),
                _ => None,
            })
            .collect();
        if picked_first_two != vec!["p0".to_string(), "p1".to_string()] {
            return Err(format!("FL-L1 violated on round 1: {picked_first_two:?}"));
        }

        let third_snaps = vec![a, b, c];
        match rr_sched.select_next_admission(&third_snaps) {
            AdmissionDecision::Admitted(slice) if slice.project_id == "p2" => Ok(()),
            other => Err(format!(
                "FL-L1 violated: latecomer p2 (last_seq=0) bypassed by previously admitted project: {other:?}"
            )),
        }
    }

    fn verify_g3_waiting_non_occupancy(guards: PolicyGuards) -> Result<(), String> {
        let mut sched = FairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 2,
            default_provider_cap: 2,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });
        sched.guards = guards;

        for waiting in [
            WaitingKind::Human,
            WaitingKind::ProviderBackoff,
            WaitingKind::Ci,
        ] {
            let mut p0 = ProjectCapacitySnapshot::healthy("p0");
            p0.live_runs.push(make_run("r0", "claude", false, waiting));
            p0.live_runs.push(make_run("r1", "claude", false, waiting));
            let mut p1 = ProjectCapacitySnapshot::healthy("p1");
            p1.queued.push(make_req("q1", "claude"));

            let snaps = vec![p0, p1];
            match sched.select_next_admission(&snaps) {
                AdmissionDecision::Admitted(slice) if slice.project_id == "p1" => {}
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
        match sched.select_next_admission(&snaps) {
            AdmissionDecision::Admitted(slice) if slice.project_id == "p1" => Ok(()),
            other => Err(format!(
                "G4 violated: stale frozen snapshot deadlocked healthy project p1: {other:?}"
            )),
        }
    }

    fn verify_g5_global_hold_drain(guards: PolicyGuards) -> Result<(), String> {
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        sched.guards = guards;
        sched.activate_global_hold(1);

        let mut p0 = ProjectCapacitySnapshot::healthy("p0");
        p0.queued.push(make_req("q0", "claude"));
        let snaps = vec![p0];

        if let AdmissionDecision::Admitted(slice) = sched.select_next_admission(&snaps) {
            return Err(format!(
                "G5 violated: admitted {} during active global hold",
                slice.request_id
            ));
        }

        if sched.clear_global_hold(["p0", "p1"]).is_ok() {
            return Err("G5 violated: cleared global hold before all projects drained".to_string());
        }

        sched
            .mark_project_drained("p0", ProjectHealth::Healthy)
            .map_err(|e| e.to_string())?;
        if sched.clear_global_hold(["p0", "p1"]).is_ok() {
            return Err("G5 violated: cleared global hold with p1 still undrained".to_string());
        }

        sched
            .mark_project_drained("p1", ProjectHealth::Healthy)
            .map_err(|e| e.to_string())?;
        sched
            .clear_global_hold(["p0", "p1"])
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
        verify_g5_global_hold_drain(clean).expect("G5 must pass");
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
            verify_g5_global_hold_drain(PolicyGuards {
                admit_ignores_hold: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
        assert!(
            verify_g5_global_hold_drain(PolicyGuards {
                clear_before_drain: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
    }

    #[test]
    fn fifty_project_round_robin_fairness_and_latecomer_priority() {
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
        for _ in 0..49 {
            match sched.select_next_admission(&projects) {
                AdmissionDecision::Admitted(slice) => {
                    *counts.entry(slice.project_id).or_insert(0) += 1;
                }
                other => panic!("expected admission for 49-project sweep, got {other:?}"),
            }
        }
        assert_eq!(counts.len(), 49);
        assert!(counts.values().all(|&c| c == 1));

        let mut latecomer = ProjectCapacitySnapshot::healthy("proj-49-late");
        latecomer.queued.push(make_req("req-49-late", "claude"));
        projects.push(latecomer);

        match sched.select_next_admission(&projects) {
            AdmissionDecision::Admitted(slice) => {
                assert_eq!(slice.project_id, "proj-49-late");
                assert_eq!(slice.admit_seq, 50);
            }
            other => panic!("expected latecomer to win immediately, got {other:?}"),
        }
    }

    #[test]
    fn per_provider_cap_and_non_hol_provider_fallback() {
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

        match sched.select_next_admission(&snapshots) {
            AdmissionDecision::Admitted(slice) => {
                assert_eq!(slice.project_id, "mixed");
                assert_eq!(slice.provider, "codex");
                assert_eq!(slice.request_id, "req-codex");
            }
            other => panic!("expected codex request to bypass saturated claude cap, got {other:?}"),
        }

        assert_eq!(
            sched.check_attach(&snapshots, "mixed", "claude"),
            AttachDecision::Denied(GateDenyReason::ProviderCapacityFull {
                provider: "claude".to_string(),
                used: 6,
                cap: 6,
            })
        );
        assert_eq!(
            sched.check_attach(&snapshots, "mixed", "codex"),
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
        p0.queued.push(make_req("q-over-cap", "claude"));
        let snaps = vec![p0];

        assert!(matches!(
            sched.select_next_admission(&snaps),
            AdmissionDecision::Admitted(_)
        ));
        assert_eq!(
            sched.check_attach(&snaps, "p0", "claude"),
            AttachDecision::Allowed
        );

        sched.activate_global_hold(42);
        assert_eq!(
            sched.select_next_admission(&snaps),
            AdmissionDecision::Denied(GateDenyReason::GlobalHoldActive)
        );
        assert_eq!(
            sched.check_attach(&snaps, "p0", "claude"),
            AttachDecision::Denied(GateDenyReason::GlobalHoldActive)
        );
        assert!(matches!(
            sched.clear_global_hold(["p0"]),
            Err(HoldGateError::UndrainedProjects { .. })
        ));
        sched
            .mark_project_drained("p0", ProjectHealth::Healthy)
            .expect("drain p0");
        sched.clear_global_hold(["p0"]).expect("clear after drain");
        assert!(matches!(
            sched.select_next_admission(&snaps),
            AdmissionDecision::Admitted(_)
        ));
    }

    #[test]
    fn burst_cap_prevents_monopoly_but_remains_work_conserving() {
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
        match sched.select_next_admission(&both) {
            AdmissionDecision::Admitted(slice) => assert_eq!(slice.project_id, "light"),
            other => panic!("expected light project under burst cap to win, got {other:?}"),
        }

        let alone = vec![heavy];
        match sched.select_next_admission(&alone) {
            AdmissionDecision::Admitted(slice) => assert_eq!(slice.project_id, "heavy"),
            other => panic!("expected work-conserving admission when alone, got {other:?}"),
        }
    }

    #[test]
    fn concurrent_shared_scheduler_respects_global_cap() {
        let shared = SharedFairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 8,
            default_provider_cap: 8,
            default_project_max_live_runs: 2,
            ..FairLimitsConfig::default()
        });

        let fleet: Arc<Mutex<Vec<ProjectCapacitySnapshot>>> = Arc::new(Mutex::new(
            (0..20)
                .map(|i| {
                    let mut p = ProjectCapacitySnapshot::healthy(format!("p-{i:02}"));
                    p.queued.push(make_req(&format!("q-{i:02}"), "claude"));
                    p
                })
                .collect(),
        ));
        let admitted_total = Arc::new(AtomicUsize::new(0));

        std::thread::scope(|scope| {
            for _ in 0..16 {
                let sched = shared.clone();
                let fleet = Arc::clone(&fleet);
                let counter = Arc::clone(&admitted_total);
                scope.spawn(move || {
                    for _ in 0..4 {
                        let decision = sched.with_scheduler(|s| {
                            let mut snaps = fleet.lock().expect("fleet lock");
                            let d = s.select_next_admission(&snaps);
                            if let AdmissionDecision::Admitted(ref slice) = d
                                && let Some(p) =
                                    snaps.iter_mut().find(|p| p.project_id == slice.project_id)
                            {
                                p.queued.retain(|q| q.request_id != slice.request_id);
                                p.live_runs.push(make_run(
                                    &slice.request_id,
                                    &slice.provider,
                                    true,
                                    WaitingKind::None,
                                ));
                            }
                            d
                        });
                        if matches!(decision, AdmissionDecision::Admitted(_)) {
                            counter.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
        });

        assert_eq!(admitted_total.load(Ordering::SeqCst), 8);
        let snaps = fleet.lock().expect("fleet lock");
        let total_live: usize = snaps.iter().map(|p| p.live_runs.len()).sum();
        assert_eq!(total_live, 8);
        assert!(!UNSHIP_TRIGGER.is_empty());
    }

    #[test]
    fn hold_gate_rejects_degraded_drain_and_attach_enforces_project_cap() {
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        sched.activate_global_hold(7);
        assert!(matches!(
            sched.mark_project_drained("p-stuck", ProjectHealth::LockStuck),
            Err(HoldGateError::DegradedProject {
                health: ProjectHealth::LockStuck,
                ..
            })
        ));
        sched
            .mark_project_drained("p-ok", ProjectHealth::Healthy)
            .expect("healthy drain");
        sched.clear_global_hold(["p-ok"]).expect("clear hold");

        let mut p = ProjectCapacitySnapshot::healthy("p-ok");
        p.live_runs
            .push(make_run("r1", "claude", true, WaitingKind::None));
        p.live_runs
            .push(make_run("r2", "claude", true, WaitingKind::None));
        p.live_runs
            .push(make_run("r3", "codex", false, WaitingKind::None));
        let snaps = vec![p];
        assert_eq!(
            sched.check_attach(&snaps, "p-ok", "codex"),
            AttachDecision::Denied(GateDenyReason::ProjectCapacityFull)
        );
        assert_eq!(
            ProjectHealth::from(super::super::fleet_projector::ProjectSyncHealth::Stale),
            ProjectHealth::Stale
        );
    }
}
