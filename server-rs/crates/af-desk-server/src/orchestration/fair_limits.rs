use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::fleet_projector::GlobalHoldGate;
use crate::features::af_cli::attach_plan::{BoardProject, BoardSnapshot};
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
    /// The project cannot be read now; slot usage falls back to host `live_children`.
    Stale,
    /// The project was never read, so its live worker count is unknown and blocks every new admission.
    Unknown,
}

impl ProjectHealth {
    /// Returns true when the project snapshot is degraded and cannot accept new admissions or attaches.
    pub fn is_degraded(self) -> bool {
        !matches!(self, Self::Healthy)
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
    #[cfg(test)]
    pub fn from_env_value(raw: Option<&str>) -> Self {
        Self {
            class_b_off: is_class_b_disabled_value(raw),
            ..Self::default()
        }
    }

    /// Returns a copy with `class_b_off` set to `off`.
    #[cfg(test)]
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

impl LiveRunSlot {
    /// Creates the slot of a run whose worker is alive on this host.
    pub fn attached(run_id: &str, provider: &str) -> Self {
        Self {
            run_id: run_id.to_string(),
            request_id: None,
            provider: provider.to_string(),
            attached: true,
            waiting: WaitingKind::None,
        }
    }
}

/// Live worker child process tracked directly by the host process supervisor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostLiveChild {
    /// Project owning the attached run.
    pub project_id: String,
    /// Run the worker is attached to.
    pub run_id: String,
    /// Provider associated with this live child process.
    pub provider: String,
}

const UNATTRIBUTED_PROVIDER: &str = "unattributed";

fn board_live_runs(project: &BoardProject, children: &[HostLiveChild]) -> Vec<LiveRunSlot> {
    let mut slots: Vec<LiveRunSlot> = project
        .runs
        .iter()
        .filter(|run| run.desired.as_deref().is_none_or(|d| d == "live"))
        .filter(|run| !run.releases_lease() && !run.is_done())
        .map(|run| {
            let card = project
                .cards
                .iter()
                .find(|card| card.run.as_deref() == Some(run.run.as_str()));
            let card_state = card
                .map(|card| card.card_state.as_str())
                .or(run.card_state.as_deref())
                .unwrap_or_default();
            let child_provider = children
                .iter()
                .find(|child| child.run_id == run.run)
                .map(|child| child.provider.clone());
            LiveRunSlot {
                run_id: run.run.clone(),
                request_id: card.and_then(|card| card.request_id.clone()),
                provider: run
                    .provider
                    .clone()
                    .or_else(|| card.and_then(|card| card.provider.clone()))
                    .or(child_provider)
                    .unwrap_or_else(|| UNATTRIBUTED_PROVIDER.to_string()),
                attached: card_state == "WORKING"
                    || children.iter().any(|child| child.run_id == run.run),
                waiting: match run.waiting_kind.as_deref() {
                    Some("human") => WaitingKind::Human,
                    Some("provider_backoff") => WaitingKind::ProviderBackoff,
                    Some("ci") => WaitingKind::Ci,
                    _ if card_state == "NEEDS_YOU" => WaitingKind::Human,
                    _ => WaitingKind::None,
                },
            }
        })
        .collect();
    for child in children {
        if !slots.iter().any(|slot| slot.run_id == child.run_id) {
            slots.push(LiveRunSlot::attached(&child.run_id, &child.provider));
        }
    }
    slots
}

/// Capacity accounting input for a single registered project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCapacitySnapshot {
    /// Unique project identifier.
    pub project_id: String,
    /// Current snapshot health (`Healthy`, `Stale`, or `Unknown`).
    pub health: ProjectHealth,
    /// Optional per-project `max_live_runs` override.
    pub project_cap_override: Option<usize>,
    /// Ordered queue of approved slices awaiting admission.
    pub queued: Vec<QueuedAdmission>,
    /// Live runs from the latest board snapshot.
    pub live_runs: Vec<LiveRunSlot>,
    /// Live child worker processes currently alive in the host supervisor for this project.
    pub host_live_children: Vec<HostLiveChild>,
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
    /// True once the start attempt ended; the next board read then reports the outcome and releases it.
    #[serde(default)]
    pub settled: bool,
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
    /// Target project cannot be read and cannot admit or attach.
    ProjectDegraded,
    /// A project was never read, so the number of live workers is unknown.
    CapacityUnknown { project_id: String },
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

/// Fleet-wide capacity summary derived by the fair scheduler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetCapacitySummary {
    /// Total admission-counted occupancy across all projects plus unreflected in-flight reservations.
    pub global_usage: usize,
    /// Per-provider admission-counted occupancy including unreflected in-flight reservations.
    pub provider_usage: BTreeMap<String, usize>,
    /// Count of degraded (`Stale` or `Unknown`) projects accounted via host `live_children`.
    pub degraded_projects: usize,
    /// Number of unreflected in-flight admission reservations currently occupying capacity.
    pub active_reservations: usize,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, Default)]
struct PolicyGuards {
    no_global_cap: bool,
    stale_counts_as_zero: bool,
    unknown_counts_as_zero: bool,
    stale_snapshot_counted: bool,
    fifo_order: bool,
    no_burst_cap: bool,
    no_last_seq_tiebreak: bool,
    waiting_non_occupying_holds_slot: bool,
    admit_ignores_hold: bool,
    no_inflight_reservation: bool,
}

/// Stateful Class B fair scheduler consuming the Class A `GlobalHoldGate` and reserving in-flight admissions.
#[derive(Debug, Clone)]
pub struct FairScheduler {
    config: FairLimitsConfig,
    next_admit_seq: u64,
    last_admitted_seq: BTreeMap<String, u64>,
    in_flight_reservations: BTreeMap<String, InFlightReservation>,
    workers_at_last_read: BTreeMap<String, Vec<HostLiveChild>>,
    #[cfg(test)]
    guards: PolicyGuards,
}

impl FairScheduler {
    /// Creates a new scheduler with the supplied configuration.
    pub fn new(config: FairLimitsConfig) -> Self {
        Self {
            config,
            next_admit_seq: 0,
            last_admitted_seq: BTreeMap::new(),
            in_flight_reservations: BTreeMap::new(),
            workers_at_last_read: BTreeMap::new(),
            #[cfg(test)]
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

    /// Returns the last monotonic admission sequence recorded for `project_id`, or `0` if never admitted.
    pub fn last_admitted_seq(&self, project_id: &str) -> u64 {
        self.last_admitted_seq.get(project_id).copied().unwrap_or(0)
    }

    /// Returns all currently active in-flight admission reservations keyed by `request_id`.
    #[cfg(test)]
    pub fn in_flight_reservations(&self) -> &BTreeMap<String, InFlightReservation> {
        &self.in_flight_reservations
    }

    /// Releases an in-flight admission reservation when `af start` fails, cancels, or completes.
    pub fn release_reservation(&mut self, request_id: &str) -> Option<InFlightReservation> {
        self.in_flight_reservations.remove(request_id)
    }

    /// Drops in-flight reservations that are now reflected as live runs in healthy project snapshots.
    pub fn reconcile_reservations(&mut self, snapshots: &[ProjectCapacitySnapshot]) -> usize {
        let observed = observed_healthy_request_ids(snapshots);
        let before = self.in_flight_reservations.len();
        self.in_flight_reservations
            .retain(|req_id, _| !observed.contains(req_id));
        before.saturating_sub(self.in_flight_reservations.len())
    }

    /// Lists reservations whose start attempt already ended, to be released after a board read that begins now.
    pub fn settled_reservations(&self) -> Vec<String> {
        self.in_flight_reservations
            .values()
            .filter(|res| res.settled)
            .map(|res| res.request_id.clone())
            .collect()
    }

    /// Turns one `af status --all --board` read and this host's attached workers into capacity input.
    ///
    /// `settled` must come from `settled_reservations` before the read started. A project that cannot be read keeps the workers seen at its last good read; a project that was never read is `Unknown`.
    pub fn snapshots_from_board(
        &mut self,
        settled: &[String],
        board: &BoardSnapshot,
        children: &[HostLiveChild],
    ) -> Vec<ProjectCapacitySnapshot> {
        for request_id in settled {
            self.release_reservation(request_id);
        }
        self.workers_at_last_read
            .retain(|id, _| board.projects.iter().any(|project| project.id == *id));
        let mut snapshots: Vec<ProjectCapacitySnapshot> = Vec::new();
        for project in &board.projects {
            let own: Vec<HostLiveChild> = children
                .iter()
                .filter(|child| child.project_id == project.id)
                .cloned()
                .collect();
            let mut snapshot = ProjectCapacitySnapshot::healthy(project.id.clone());
            snapshot.project_cap_override = project.max_live_runs;
            if project.unreadable {
                snapshot.health = ProjectHealth::Unknown;
                snapshot.host_live_children = own;
                if let Some(seen) = self.workers_at_last_read.get(&project.id) {
                    snapshot.health = ProjectHealth::Stale;
                    snapshot.host_live_children.extend(
                        seen.iter()
                            .filter(|w| !children.iter().any(|child| child.run_id == w.run_id))
                            .cloned(),
                    );
                }
            } else {
                snapshot.live_runs = board_live_runs(project, &own);
                let elsewhere = snapshot
                    .live_runs
                    .iter()
                    .filter(|run| run.attached && !own.iter().any(|c| c.run_id == run.run_id))
                    .map(|run| HostLiveChild {
                        project_id: project.id.clone(),
                        run_id: run.run_id.clone(),
                        provider: run.provider.clone(),
                    })
                    .collect();
                self.workers_at_last_read
                    .insert(project.id.clone(), elsewhere);
            }
            snapshots.push(snapshot);
        }
        for child in children {
            if board.projects.iter().any(|p| p.id == child.project_id) {
                continue;
            }
            let mut snapshot = ProjectCapacitySnapshot::healthy(child.project_id.clone());
            snapshot.health = ProjectHealth::Stale;
            snapshot.host_live_children.push(child.clone());
            snapshots.push(snapshot);
        }
        self.reconcile_reservations(&snapshots);
        snapshots
    }

    /// Computes fleet-wide admission occupancy across all snapshots and unreflected reservations.
    pub fn summarize(&self, snapshots: &[ProjectCapacitySnapshot]) -> FleetCapacitySummary {
        let observed = observed_healthy_request_ids(snapshots);
        let mut summary = FleetCapacitySummary {
            global_usage: 0,
            provider_usage: BTreeMap::new(),
            degraded_projects: 0,
            active_reservations: 0,
        };

        for project in snapshots {
            let view = self.project_view_usage(project);
            summary.global_usage = summary.global_usage.saturating_add(view);

            if project.health.is_degraded() {
                summary.degraded_projects += 1;
                if !self.guard_stale_counts_as_zero() && !self.guard_stale_snapshot_counted() {
                    for child in &project.host_live_children {
                        *summary
                            .provider_usage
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
                }
            }
        }

        if !self.guard_no_inflight_reservation() {
            for res in self.in_flight_reservations.values() {
                if observed.contains(&res.request_id) {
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

    /// Selects and reserves the next fair admission across all projects (`G1`–`G5`, `FL-L1`) and moves its project to the back of the line.
    pub fn select_next_admission(
        &mut self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> AdmissionDecision {
        let decision = self.admit_without_turn(hold_gate, snapshots);
        if let AdmissionDecision::Admitted(slice) = &decision {
            self.next_admit_seq = slice.admit_seq;
            self.last_admitted_seq
                .insert(slice.project_id.clone(), slice.admit_seq);
        }
        decision
    }

    pub fn can_admit(
        &self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> AdmissionDecision {
        self.evaluate_admission(hold_gate, snapshots)
    }

    /// Applies the same decision and reservation as `select_next_admission` without using up the project's turn.
    pub fn admit_without_turn(
        &mut self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> AdmissionDecision {
        let decision = self.evaluate_admission(hold_gate, snapshots);
        if let AdmissionDecision::Admitted(slice) = &decision
            && !self.guard_no_inflight_reservation()
            && !self.config.class_b_off
        {
            self.in_flight_reservations.insert(
                slice.request_id.clone(),
                InFlightReservation {
                    request_id: slice.request_id.clone(),
                    project_id: slice.project_id.clone(),
                    provider: slice.provider.clone(),
                    settled: false,
                },
            );
        }
        decision
    }

    fn evaluate_admission(
        &self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> AdmissionDecision {
        if hold_gate.is_active() && !self.guard_admit_ignores_hold() {
            return AdmissionDecision::Denied(GateDenyReason::GlobalHoldActive);
        }
        if !self.config.class_b_off
            && !self.guard_unknown_counts_as_zero()
            && let Some(unknown) = snapshots
                .iter()
                .find(|project| project.health == ProjectHealth::Unknown)
        {
            return AdmissionDecision::Denied(GateDenyReason::CapacityUnknown {
                project_id: unknown.project_id.clone(),
            });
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

        let observed = observed_healthy_request_ids(snapshots);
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
                    && self.in_flight_reservations.contains_key(&req.request_id)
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

        let admit_seq = self.next_admit_seq.saturating_add(1);
        let project_id = project.project_id.clone();
        let request_id = req.request_id.clone();
        let provider = req.provider.clone();

        AdmissionDecision::Admitted(AdmittedSlice {
            project_id,
            request_id,
            provider,
            admit_seq,
        })
    }

    fn unreflected_reservations_by_project(
        &self,
        observed: &BTreeSet<String>,
    ) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        if self.guard_no_inflight_reservation() {
            return counts;
        }
        for res in self.in_flight_reservations.values() {
            if observed.contains(&res.request_id) {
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
            run.attached || run.waiting.occupies_capacity()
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
                self.project_counted_healthy(project)
            } else {
                project.host_live_children.len()
            }
        } else {
            self.project_counted_healthy(project)
        }
    }

    fn guard_no_global_cap(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.no_global_cap
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_stale_counts_as_zero(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.stale_counts_as_zero
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_unknown_counts_as_zero(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.unknown_counts_as_zero
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_stale_snapshot_counted(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.stale_snapshot_counted
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_fifo_order(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.fifo_order
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_no_burst_cap(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.no_burst_cap
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_no_last_seq_tiebreak(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.no_last_seq_tiebreak
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_waiting_non_occupying_holds_slot(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.waiting_non_occupying_holds_slot
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_admit_ignores_hold(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.admit_ignores_hold
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn guard_no_inflight_reservation(&self) -> bool {
        #[cfg(test)]
        {
            self.guards.no_inflight_reservation
        }
        #[cfg(not(test))]
        {
            false
        }
    }
}

fn observed_healthy_request_ids(snapshots: &[ProjectCapacitySnapshot]) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for project in snapshots {
        if project.health.is_degraded() {
            continue;
        }
        for run in &project.live_runs {
            ids.insert(run.run_id.clone());
            if let Some(req_id) = &run.request_id {
                ids.insert(req_id.clone());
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

    pub fn check_requested(
        &self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> Result<(), GateDenyReason> {
        match self.with_scheduler(|s| s.can_admit(hold_gate, snapshots)) {
            AdmissionDecision::Admitted(_) => Ok(()),
            AdmissionDecision::Denied(reason) => Err(reason),
        }
    }

    /// Admits one requested start and holds its slot until the returned permit is dropped.
    pub fn admit_requested(
        &self,
        hold_gate: &GlobalHoldGate,
        snapshots: &[ProjectCapacitySnapshot],
    ) -> Result<AdmissionPermit, GateDenyReason> {
        match self.with_scheduler(|s| s.admit_without_turn(hold_gate, snapshots)) {
            AdmissionDecision::Admitted(slice) => Ok(AdmissionPermit {
                scheduler: self.clone(),
                request_id: slice.request_id,
                released: false,
            }),
            AdmissionDecision::Denied(reason) => Err(reason),
        }
    }
}

/// Slot held while one admitted start is in progress.
#[derive(Debug)]
pub struct AdmissionPermit {
    scheduler: SharedFairScheduler,
    request_id: String,
    released: bool,
}

impl AdmissionPermit {
    pub fn release(mut self) {
        self.released = true;
        self.scheduler
            .with_scheduler(|scheduler| scheduler.release_reservation(&self.request_id));
    }
}

impl Drop for AdmissionPermit {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.scheduler.with_scheduler(|scheduler| {
            if let Some(res) = scheduler.in_flight_reservations.get_mut(&self.request_id) {
                res.settled = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::fleet_projector::HoldMode;
    use super::*;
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

    fn make_child(project_id: &str, run_id: &str, provider: &str) -> HostLiveChild {
        HostLiveChild {
            project_id: project_id.to_string(),
            run_id: run_id.to_string(),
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
            .push(make_run("r1", "codex", true, WaitingKind::None));
        let mut p1 = ProjectCapacitySnapshot::healthy("p1");
        p1.queued.push(make_req("q1", "claude"));

        let snaps = vec![p0, p1];
        if let AdmissionDecision::Admitted(slice) = sched.select_next_admission(&hold, &snaps) {
            return Err(format!(
                "G1 violated: admitted {} while global cap 2/2 full",
                slice.request_id
            ));
        }

        let mut unknown_p0 = ProjectCapacitySnapshot::healthy("p0");
        unknown_p0.health = ProjectHealth::Unknown;
        let mut waiting = ProjectCapacitySnapshot::healthy("p1");
        waiting.queued.push(make_req("q-unknown", "claude"));
        let unknown_snaps = vec![unknown_p0, waiting];
        if sched.select_next_admission(&hold, &unknown_snaps)
            != AdmissionDecision::Denied(GateDenyReason::CapacityUnknown {
                project_id: "p0".to_string(),
            })
        {
            return Err("G1 violated: admitted while p0's live run count is unknown".to_string());
        }

        let mut stale_p0 = ProjectCapacitySnapshot::healthy("p0");
        stale_p0.health = ProjectHealth::Stale;
        stale_p0
            .host_live_children
            .push(make_child("p0", "s-1", "claude"));
        stale_p0
            .host_live_children
            .push(make_child("p0", "s-2", "claude"));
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

        rr_sched.release_reservation(&picked_first_two[0].1);
        rr_sched.release_reservation(&picked_first_two[1].1);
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
                    sched.release_reservation(&slice.request_id);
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
        stale_p0.health = ProjectHealth::Stale;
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

    fn verify_g5_global_hold(guards: PolicyGuards) -> Result<(), String> {
        let mut hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        sched.guards = guards;
        hold.activate(1, HoldMode::Pause { estop_epoch: 1 })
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
        if hold.release_pause(1).is_ok() {
            return Err("G5 violated: a stale release lifted the hold".to_string());
        }
        hold.release_pause(2).map_err(|e| e.to_string())?;
        match sched.select_next_admission(&hold, &snaps) {
            AdmissionDecision::Admitted(_) => Ok(()),
            other => Err(format!(
                "G5 over-blocked: denied after the release: {other:?}"
            )),
        }
    }

    #[test]
    fn production_defaults_satisfy_g1_through_g5_and_fl_l1() {
        let clean = PolicyGuards::default();
        verify_g1_global_cap(clean).expect("G1 must pass");
        verify_g2_and_fl_l1_fairness(clean).expect("G2 and FL-L1 must pass");
        verify_g3_waiting_non_occupancy(clean).expect("G3 must pass");
        verify_g4_stale_live_children_no_deadlock(clean).expect("G4 must pass");
        verify_g5_global_hold(clean).expect("G5 must pass");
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
                unknown_counts_as_zero: true,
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
            verify_g5_global_hold(PolicyGuards {
                admit_ignores_hold: true,
                ..PolicyGuards::default()
            })
            .is_err()
        );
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
                            sched.release_reservation(&rid);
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
            sched.release_reservation(&rid);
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
    fn attached_worker_holds_its_slot_even_while_its_run_waits() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig {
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
        let mut p1 = ProjectCapacitySnapshot::healthy("p1");
        p1.queued.push(make_req("q1", "claude"));
        let snaps = vec![p0, p1];

        assert_eq!(sched.summarize(&snaps).global_usage, 2);
        assert_eq!(
            sched.select_next_admission(&hold, &snaps),
            AdmissionDecision::Denied(GateDenyReason::GlobalCapacityFull { used: 2, cap: 2 })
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
            sched.select_next_admission(&hold, &snapshots),
            AdmissionDecision::Denied(GateDenyReason::ProviderCapacityFull {
                provider: "claude".to_string(),
                used: 6,
                cap: 6,
            })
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

        hold.activate(42, HoldMode::Pause { estop_epoch: 1 })
            .expect("activate hold");
        assert_eq!(
            sched.select_next_admission(&hold, &snaps),
            AdmissionDecision::Denied(GateDenyReason::GlobalHoldActive)
        );
        hold.release_pause(2).expect("release after the hold");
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
                sched.release_reservation(&slice.request_id);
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
    fn a_lowered_project_cap_stops_new_work_but_keeps_the_workers_counted() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig::default());

        let mut p = ProjectCapacitySnapshot::healthy("p-ok");
        p.live_runs
            .push(make_run("r1", "claude", true, WaitingKind::None));
        p.live_runs
            .push(make_run("r2", "claude", true, WaitingKind::None));
        p.queued.push(make_req("r3", "codex"));
        let mut snaps = vec![p];
        for cap in [None, Some(1)] {
            snaps[0].project_cap_override = cap;
            assert_eq!(
                sched.select_next_admission(&hold, &snaps),
                AdmissionDecision::Denied(GateDenyReason::ProjectCapacityFull)
            );
            assert_eq!(sched.summarize(&snaps).global_usage, 2);
        }
        snaps[0].project_cap_override = Some(3);
        assert!(matches!(
            sched.select_next_admission(&hold, &snaps),
            AdmissionDecision::Admitted(_)
        ));
    }

    fn board(raw: serde_json::Value) -> BoardSnapshot {
        crate::features::af_cli::attach_plan::parse_all_board_snapshot(&raw.to_string())
            .expect("board")
    }

    fn board_project(id: &str, runs: &[(&str, &str, &str, &str)]) -> serde_json::Value {
        serde_json::json!({"id": id, "path": format!("/{id}"), "board": {
            "runs": runs.iter().map(|(run, provider, waiting, _)| serde_json::json!({
                "run": run, "desired": "live", "provider": provider, "waiting": {"kind": waiting},
            })).collect::<Vec<_>>(),
            "cards": runs.iter().map(|(run, _, _, state)| serde_json::json!({
                "key": format!("card:{run}"), "run": run, "card_state": state,
                "request_id": format!("rq-{run}"),
            })).collect::<Vec<_>>(),
            "capacity": {"max_live_runs": 5, "counted": runs.len()},
        }})
    }

    #[test]
    fn board_runs_hold_slots_by_worker_and_waiting_state() {
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        let board = board(serde_json::json!({"projects": [board_project("p1", &[
            ("r-work", "codex", "none", "WORKING"),
            ("r-idle", "claude", "none", "IDLE"),
            ("r-human", "claude", "human", "NEEDS_YOU"),
            ("r-ending", "claude", "human", "NEEDS_YOU"),
        ])]}));
        let children = [make_child("p1", "r-ending", "claude")];
        let snaps = sched.snapshots_from_board(&[], &board, &children);
        assert_eq!(snaps[0].project_cap_override, Some(5));
        let summary = sched.summarize(&snaps);
        assert_eq!(summary.global_usage, 3);
        assert_eq!(
            summary.provider_usage,
            BTreeMap::from([("claude".to_string(), 2), ("codex".to_string(), 1)])
        );
    }

    #[test]
    fn unreadable_project_keeps_its_last_seen_workers_and_is_unknown_before_any_read() {
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        let broken = board(serde_json::json!({"projects": [
            {"id": "p1", "path": "/p1", "error": "cannot read"},
        ]}));
        let first = sched.snapshots_from_board(&[], &broken, &[]);
        assert_eq!(first[0].health, ProjectHealth::Unknown);

        let children = [make_child("p1", "r-ours", "claude")];
        let readable = board(serde_json::json!({"projects": [board_project("p1", &[
            ("r-ours", "claude", "none", "WORKING"),
            ("r-terminal", "codex", "none", "WORKING"),
        ])]}));
        sched.snapshots_from_board(&[], &readable, &children);

        let stale = sched.snapshots_from_board(&[], &broken, &children);
        assert_eq!(stale[0].health, ProjectHealth::Stale);
        assert_eq!(sched.summarize(&stale).global_usage, 2);
        let after_exit = sched.snapshots_from_board(&[], &broken, &[]);
        assert_eq!(
            sched.summarize(&after_exit).provider_usage,
            BTreeMap::from([("codex".to_string(), 1)])
        );
    }

    #[test]
    fn worker_of_a_project_missing_from_the_board_still_counts() {
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        let snaps = sched.snapshots_from_board(
            &[],
            &board(serde_json::json!({"projects": []})),
            &[make_child("p-gone", "r1", "claude")],
        );
        assert_eq!(sched.summarize(&snaps).global_usage, 1);
    }

    #[test]
    fn dropped_permit_frees_its_slot_only_after_a_later_board_read() {
        let hold = GlobalHoldGate::default();
        let shared = SharedFairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 1,
            ..FairLimitsConfig::default()
        });
        let empty = board(serde_json::json!({"projects": [board_project("p1", &[])]}));
        let read_started_before = shared.with_scheduler(|s| s.settled_reservations());
        let ask = |settled: &[String], request: &str| {
            let mut snaps = shared.with_scheduler(|s| s.snapshots_from_board(settled, &empty, &[]));
            snaps[0].queued.push(make_req(request, "claude"));
            shared.admit_requested(&hold, &snaps)
        };
        let full = Some(GateDenyReason::GlobalCapacityFull { used: 1, cap: 1 });

        let permit = ask(&[], "first").expect("first start");
        assert_eq!(ask(&[], "second").err(), full);
        drop(permit);
        assert_eq!(ask(&read_started_before, "second").err(), full);
        let settled = shared.with_scheduler(|s| s.settled_reservations());
        assert_eq!(settled, ["first"]);
        assert!(ask(&settled, "second").is_ok());
    }

    #[test]
    fn requested_admission_does_not_use_up_the_projects_turn() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        let mut p1 = ProjectCapacitySnapshot::healthy("p1");
        p1.queued.push(make_req("q1", "claude"));
        let snaps = vec![p1];
        assert!(matches!(
            sched.admit_without_turn(&hold, &snaps),
            AdmissionDecision::Admitted(_)
        ));
        assert_eq!(sched.last_admitted_seq("p1"), 0);
        sched.release_reservation("q1");
        sched.select_next_admission(&hold, &snaps);
        assert_eq!(sched.last_admitted_seq("p1"), 1);
    }

    #[test]
    fn degraded_only_queue_returns_project_degraded_not_all_reserved() {
        let hold = GlobalHoldGate::default();
        let mut sched = FairScheduler::new(FairLimitsConfig::default());

        let mut p = ProjectCapacitySnapshot::healthy("p-degraded");
        p.health = ProjectHealth::Stale;
        p.queued.push(make_req("q-stuck", "claude"));
        assert_eq!(
            sched.select_next_admission(&hold, &[p]),
            AdmissionDecision::Denied(GateDenyReason::ProjectDegraded)
        );
    }

    #[test]
    fn missing_provider_stays_unattributed_and_does_not_charge_named_provider_cap() {
        let mut sched = FairScheduler::new(FairLimitsConfig::default());
        let raw = board(serde_json::json!({"projects": [{
            "id": "p1",
            "path": "/p1",
            "board": {
                "runs": [
                    {"run": "r-bare", "desired": "live", "waiting": {"kind": "none"}},
                    {"run": "r-child", "desired": "live", "waiting": {"kind": "none"}}
                ],
                "cards": [
                    {"key": "card:r-bare", "run": "r-bare", "card_state": "WORKING"},
                    {"key": "card:r-child", "run": "r-child", "card_state": "WORKING"}
                ]
            }
        }]}));
        let children = [make_child("p1", "r-child", "codex")];
        let snaps = sched.snapshots_from_board(&[], &raw, &children);
        let summary = sched.summarize(&snaps);
        assert_eq!(summary.global_usage, 2);
        assert_eq!(
            summary.provider_usage,
            BTreeMap::from([
                ("codex".to_string(), 1),
                (UNATTRIBUTED_PROVIDER.to_string(), 1),
            ])
        );
    }

    #[test]
    fn preview_check_and_explicit_permit_release_leave_no_reservation() {
        let hold = GlobalHoldGate::default();
        let shared = SharedFairScheduler::new(FairLimitsConfig {
            max_global_live_runs: 1,
            ..FairLimitsConfig::default()
        });
        let mut p1 = ProjectCapacitySnapshot::healthy("p1");
        p1.queued.push(make_req("plan-preview", "claude"));
        let snaps = vec![p1];
        assert!(shared.check_requested(&hold, &snaps).is_ok());
        assert!(shared.with_scheduler(|s| s.in_flight_reservations().is_empty()));

        let permit = shared.admit_requested(&hold, &snaps).expect("admitted");
        assert_eq!(
            shared.with_scheduler(|s| s.in_flight_reservations().len()),
            1
        );
        permit.release();
        assert!(shared.with_scheduler(|s| s.in_flight_reservations().is_empty()));
        assert!(shared.admit_requested(&hold, &snaps).is_ok());
    }
}
