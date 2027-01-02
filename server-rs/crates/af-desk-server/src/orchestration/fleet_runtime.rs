use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
#[cfg(test)]
use af_desk_db::pm_wake::BoardWake;
use af_desk_db::pm_wake::{BoardNotice, BoardWakes, PM_WAKE_NOT_NOW, PmWakeMark, PmWakeReadiness};
use af_factory_core::WaitingKind;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::watch;

#[cfg(test)]
use super::fair_limits::{AdmissionDecision, AdmittedSlice, FairLimitsConfig};
use super::fair_limits::{
    AttachDecision, GateDenyReason, ProjectCapacitySnapshot, QueuedAdmission, StartPermit,
};
#[cfg(test)]
use super::fleet_projector::{FleetProjectorConfig, TriagePageRequest};
use super::fleet_projector::{
    HoldMode, LiveRunRef, ProjectBoardSnapshot, ProjectExceptionItem, ProjectFetchError,
    ProjectSnapshotFetcher, SharedFleetProjector, TriageCategory, truncate_utf8_with_ellipsis,
};
use super::pm_work::RETRY_LATER;
use super::pm_work_wake::NOT_STARTED;
use super::role_wake::{
    RoleTarget, RoleWakePort, WakeProvenance, WakeRequest as RoleWakeRequest, wake_role,
};
#[cfg(test)]
use super::wake_coalesce::WakeCoalesceConfig;
use super::wake_coalesce::{
    CoalescedWake, DEFAULT_SUMMARY_MAX_BYTES, SharedWakeCoalescer, TransitionEvent, WakeAction,
    WakeProvenance as CoalesceProvenance, WakeRequest as CoalesceRequest,
    format_transition_summary,
};
use crate::event_hub::try_read_db_change_token;
use crate::factory::af_port::parse_board_snapshot;
use crate::factory::ports::{BoardRunDesired, BoardSnapshot};
use crate::features::af_cli::cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};
use crate::http_primitives::run_db;
pub use crate::session_extensions::{
    OrchestrationRuntime, apply_estop_observation, home_counter_line, home_triage_page,
    sync_global_hold_with_estop, triage_label,
};

const FLEET_POLL_TICK: Duration = Duration::from_secs(1);
const EXCEPTION_SUMMARY_MAX_BYTES: usize = 120;

#[cfg(any(test, feature = "test-support"))]
fn test_fleet_poll_tick_from_env() -> Option<Duration> {
    let raw = std::env::var("AFDESK_TEST_FLEET_POLL_TICK_MS").ok()?;
    let ms = raw.trim().parse::<u64>().ok()?;
    Some(Duration::from_millis(ms.max(20)))
}

/// Outcome of a PM slice admission check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmissionVerdict {
    /// The slice may start.
    Allowed,
    /// The slice must not start for the stated reason.
    Denied(GateDenyReason),
}

impl AdmissionVerdict {
    /// Returns true when the slice may start.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }
}

fn hold_gate_denial(rt: &OrchestrationRuntime) -> Option<GateDenyReason> {
    rt.fleet
        .with_projector(|p| p.hold_gate().is_active())
        .then_some(GateDenyReason::GlobalHoldActive)
}

/// Checks whether one PM slice for `(project_id, provider)` may attach: Class A hold gate first, then fair limits (passthrough when Class B is off).
pub fn admit_pm_slice(
    rt: &OrchestrationRuntime,
    snapshots: &[ProjectCapacitySnapshot],
    project_id: &str,
    provider: &str,
) -> AdmissionVerdict {
    if let Some(reason) = hold_gate_denial(rt) {
        return AdmissionVerdict::Denied(reason);
    }
    let gate = rt.fleet.with_projector(|p| p.hold_gate().clone());
    rt.fair.with_scheduler(|scheduler| {
        if scheduler.config().class_b_off {
            return AdmissionVerdict::Allowed;
        }
        match scheduler.check_attach(&gate, snapshots, project_id, provider) {
            AttachDecision::Allowed => AdmissionVerdict::Allowed,
            AttachDecision::Denied(reason) => AdmissionVerdict::Denied(reason),
        }
    })
}

/// Admits one PM start and holds its slot: like `admit_pm_slice`, but starts that no board snapshot shows yet also count toward the host-wide caps.
pub fn reserve_pm_start(
    rt: &OrchestrationRuntime,
    project_id: &str,
    request: &QueuedAdmission,
    snapshots: impl FnOnce() -> Vec<ProjectCapacitySnapshot>,
) -> (AdmissionVerdict, Option<StartPermit>) {
    if let Some(reason) = hold_gate_denial(rt) {
        return (AdmissionVerdict::Denied(reason), None);
    }
    let (decision, reserved) = rt.fair.with_scheduler(|scheduler| {
        if scheduler.config().class_b_off {
            return (AttachDecision::Allowed, false);
        }
        let gate = rt.fleet.with_projector(|p| p.hold_gate().clone());
        (
            scheduler.reserve_start(&gate, &snapshots(), project_id, request),
            true,
        )
    });
    match decision {
        AttachDecision::Allowed => (
            AdmissionVerdict::Allowed,
            reserved.then(|| rt.fair.start_permit(project_id, &request.request_id)),
        ),
        AttachDecision::Denied(reason) => (AdmissionVerdict::Denied(reason), None),
    }
}

/// Selects and reserves the next queued slice fleet-wide: Class A hold gate first, then fair scheduling (passthrough when Class B is off).
#[cfg(test)]
pub fn select_next_pm_admission(
    rt: &OrchestrationRuntime,
    snapshots: &[ProjectCapacitySnapshot],
) -> Result<AdmittedSlice, GateDenyReason> {
    if let Some(reason) = hold_gate_denial(rt) {
        return Err(reason);
    }
    let gate = rt.fleet.with_projector(|p| p.hold_gate().clone());
    match rt
        .fair
        .with_scheduler(|scheduler| scheduler.select_next_admission(&gate, snapshots))
    {
        AdmissionDecision::Admitted(slice) => Ok(slice),
        AdmissionDecision::Denied(reason) => Err(reason),
    }
}

fn board_argv(project_id: &str) -> Vec<String> {
    vec![
        "status".to_string(),
        "--project".to_string(),
        project_id.to_string(),
        "--board".to_string(),
    ]
}

fn exception(category: TriageCategory, run_id: &str, summary: &str) -> ProjectExceptionItem {
    ProjectExceptionItem {
        category,
        run_id: run_id.to_string(),
        summary: truncate_utf8_with_ellipsis(summary, EXCEPTION_SUMMARY_MAX_BYTES),
    }
}

pub(super) fn board_notice_labels(
    is_unfinished: bool,
    waiting_human: bool,
    card_state: &str,
    is_done: bool,
    has_open_pr: bool,
) -> Vec<&'static str> {
    let mut labels = Vec::new();
    if is_unfinished && waiting_human {
        labels.push("needs_you");
    } else if card_state.eq_ignore_ascii_case("conflict") {
        labels.push("conflict");
    } else if card_state.eq_ignore_ascii_case("failed")
        || card_state.eq_ignore_ascii_case("blocked")
    {
        labels.push("blocked");
    }
    if is_done && has_open_pr {
        labels.push("ready_to_merge");
    }
    labels
}

/// Projects one parsed `af-board/1` board into the fleet projector snapshot shape.
pub fn project_snapshot_from_board(
    project_id: &str,
    board: &BoardSnapshot,
) -> ProjectBoardSnapshot {
    let live_run_refs: Vec<LiveRunRef> = board
        .runs
        .iter()
        .filter(|run| run.desired == BoardRunDesired::Live)
        .map(|run| LiveRunRef {
            run_id: run.run.0.clone(),
            request_id: run.request_id.clone(),
            waiting: run.waiting,
        })
        .collect();
    let queued_runs = board
        .requests
        .iter()
        .filter(|req| req.state == "queued")
        .count();
    let mut exceptions = Vec::new();
    let mut run_identities: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for run in &board.runs {
        let run_id = run.run.0.as_str();
        run_identities.insert(
            run_id.to_string(),
            (run.origin.clone(), run.request_id.clone()),
        );
        for label in board_notice_labels(
            run.is_unfinished(),
            run.waiting == WaitingKind::Human,
            &run.card_state,
            run.is_done(),
            board.prs.iter().any(|pr| pr.run == run.run && !pr.merged),
        ) {
            let (category, summary) = match label {
                "needs_you" => (
                    TriageCategory::NeedsYou,
                    format!("{} waiting on human", run.card_state),
                ),
                "conflict" => (TriageCategory::Conflict, "merge conflict".to_string()),
                "blocked" => (
                    TriageCategory::Blocked,
                    format!("card {}", run.card_state.to_ascii_lowercase()),
                ),
                "ready_to_merge" => (
                    TriageCategory::ReadyToMerge,
                    "done with open pull request".to_string(),
                ),
                _ => continue,
            };
            exceptions.push(exception(category, run_id, &summary));
        }
    }
    for req in &board.requests {
        run_identities.insert(
            req.request_id.clone(),
            (req.origin.clone(), Some(req.request_id.clone())),
        );
        if req.state == "queued"
            && let Some(refused) = &req.refused
        {
            exceptions.push(exception(
                TriageCategory::Blocked,
                &req.request_id,
                &format!("request refused: {refused}"),
            ));
        }
    }
    ProjectBoardSnapshot {
        project_id: project_id.to_string(),
        live_runs: live_run_refs.len(),
        queued_runs,
        live_run_refs,
        exceptions,
        run_identities,
    }
}

/// Parses `af status --project <id> --board` stdout into a fleet projector snapshot.
pub fn parse_project_board(
    project_id: &str,
    stdout: &str,
) -> Result<ProjectBoardSnapshot, ProjectFetchError> {
    let board = parse_board_snapshot(stdout)
        .map_err(|err| ProjectFetchError::CommandFailed(err.to_string()))?;
    Ok(project_snapshot_from_board(project_id, &board))
}

/// Fleet snapshot fetcher reading each project's board through the `af` CLI read path only.
pub struct AfBoardFetcher {
    db: Arc<DeskDb>,
    home_dir: PathBuf,
    timeout: Duration,
}

impl AfBoardFetcher {
    /// Creates a fetcher bounded by the per-project `timeout`.
    pub fn new(db: Arc<DeskDb>, home_dir: PathBuf, timeout: Duration) -> Self {
        Self {
            db,
            home_dir,
            timeout,
        }
    }

    async fn fetch(&self, project_id: String) -> Result<ProjectBoardSnapshot, ProjectFetchError> {
        let lookup_id = project_id.clone();
        let project = run_db(&self.db, move |db| db.get_project(&lookup_id))
            .await
            .map_err(|err| ProjectFetchError::CommandFailed(err.to_string()))?;
        let cwd = PathBuf::from(&project.path);
        if !cwd.is_dir() {
            return Err(ProjectFetchError::CommandFailed(
                "project directory is unavailable".to_string(),
            ));
        }
        let argv = board_argv(&project_id);
        let out = invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.home_dir,
            cwd: &cwd,
            argv: &argv,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: Some(self.timeout),
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        })
        .await
        .map_err(|err| {
            ProjectFetchError::CommandFailed(format!("{}: {}", err.code, err.message))
        })?;
        if out.timed_out {
            return Err(ProjectFetchError::CommandFailed(
                "af status --board timed out".to_string(),
            ));
        }
        if out.code != Some(0) {
            let detail =
                truncate_utf8_with_ellipsis(out.stderr.trim(), EXCEPTION_SUMMARY_MAX_BYTES);
            return Err(ProjectFetchError::CommandFailed(format!(
                "af status --board exited with code {:?}: {detail}",
                out.code
            )));
        }
        parse_project_board(&project_id, &out.stdout)
    }
}

impl ProjectSnapshotFetcher for AfBoardFetcher {
    fn fetch_project_snapshot<'a>(
        &'a self,
        project_id: String,
    ) -> Pin<Box<dyn Future<Output = Result<ProjectBoardSnapshot, ProjectFetchError>> + Send + 'a>>
    {
        Box::pin(self.fetch(project_id))
    }
}

#[derive(Default)]
struct FleetDbSyncState {
    last_db_token: Option<(u64, i64)>,
    last_hold_mode: Option<HoldMode>,
    last_projects: BTreeSet<String>,
}

async fn sync_fleet_db_if_changed(
    db: &Arc<DeskDb>,
    fleet: &SharedFleetProjector,
    state: &mut FleetDbSyncState,
) -> bool {
    let (cur_mode, projects_match) = fleet.with_projector(|p| {
        let mode = p.hold_gate().mode();
        let matches = state.last_projects.len() == p.projects().len()
            && p.projects().keys().all(|k| state.last_projects.contains(k));
        (mode, matches)
    });
    if cur_mode != state.last_hold_mode || !projects_match {
        state.last_db_token = None;
    }
    let pre_token = if let Some(prev) = state.last_db_token {
        match run_db(db, try_read_db_change_token).await {
            Ok(Some(cur)) if cur == prev => {
                state.last_hold_mode = cur_mode;
                return false;
            }
            Ok(Some(cur)) => Some(cur),
            Ok(None) | Err(_) => None,
        }
    } else {
        None
    };
    let use_inner_pre_token = state.last_db_token.is_none();
    let Ok((inner_pre, estop_res, projects_res, post_token)) = run_db(db, move |d| {
        let inner_pre = if use_inner_pre_token {
            try_read_db_change_token(d).ok().flatten()
        } else {
            None
        };
        let estop = d.get_estop_state();
        let projects = d.list_projects(false);
        let post_token = try_read_db_change_token(d).ok().flatten();
        Ok((inner_pre, estop, projects, post_token))
    })
    .await
    else {
        state.last_db_token = None;
        state.last_hold_mode = fleet.with_projector(|p| p.hold_gate().mode());
        return false;
    };
    let pre_token = if use_inner_pre_token {
        inner_pre
    } else {
        pre_token
    };
    let estop_ok = match estop_res {
        Ok((active, _, epoch)) => {
            let epoch = u64::try_from(epoch).unwrap_or(0);
            fleet.with_projector(|projector| apply_estop_observation(projector, active, epoch));
            true
        }
        Err(err) => {
            eprintln!("E-STOP hold sync could not read the flag: {err}");
            false
        }
    };
    let projects_ok = match projects_res {
        Ok(projects) => {
            let now = Instant::now();
            fleet.with_projector(|projector| {
                let active: BTreeSet<&str> = projects.iter().map(|p| p.id.as_str()).collect();
                let stale: Vec<String> = projector
                    .projects()
                    .keys()
                    .filter(|id| !active.contains(id.as_str()))
                    .cloned()
                    .collect();
                for id in stale {
                    projector.unregister_project(&id);
                }
                for project in &projects {
                    projector.register_project(project.id.clone(), now);
                }
            });
            true
        }
        Err(err) => {
            eprintln!("fleet project sync could not list projects: {err}");
            false
        }
    };
    let (post_mode, post_projects) = fleet.with_projector(|p| {
        (
            p.hold_gate().mode(),
            p.projects().keys().cloned().collect::<BTreeSet<String>>(),
        )
    });
    state.last_hold_mode = post_mode;
    state.last_projects = post_projects;
    state.last_db_token = if estop_ok && projects_ok {
        pre_token.filter(|pre| post_token == Some(*pre))
    } else {
        None
    };
    estop_ok && projects_ok
}

fn notice_category(category: TriageCategory) -> Option<&'static str> {
    match category {
        TriageCategory::Stale | TriageCategory::LockStuck => None,
        notice => Some(triage_label(notice)),
    }
}

type NoticeId = (String, String);

fn snapshot_notices(snapshot: &ProjectBoardSnapshot) -> Vec<BoardNotice> {
    snapshot
        .exceptions
        .iter()
        .filter_map(|item| {
            let label = notice_category(item.category)?;
            let (origin, request_id) = snapshot
                .run_identities
                .get(&item.run_id)
                .cloned()
                .unwrap_or_default();
            Some(BoardNotice {
                label: label.to_owned(),
                run_id: item.run_id.clone(),
                origin,
                request_id,
            })
        })
        .collect()
}

#[derive(Default)]
struct TransitionDetector {
    unowned_seen: BTreeMap<String, BTreeSet<NoticeId>>,
}

impl TransitionDetector {
    fn retry_unowned(&mut self, project: &str, ids: impl IntoIterator<Item = NoticeId>) {
        if let Some(seen) = self.unowned_seen.get_mut(project) {
            for id in ids {
                seen.remove(&id);
            }
        }
    }

    fn requests(
        &mut self,
        snapshot: &ProjectBoardSnapshot,
        now: Instant,
        eligible: &BoardWakes,
        unowned: BTreeSet<NoticeId>,
    ) -> Vec<CoalesceRequest> {
        let previous = self
            .unowned_seen
            .insert(snapshot.project_id.clone(), unowned);
        snapshot
            .exceptions
            .iter()
            .filter_map(|item| {
                let label = notice_category(item.category)?;
                let id = (label.to_owned(), item.run_id.clone());
                let wake = eligible.get(&id)?;
                if wake.owner.is_none() && previous.as_ref().is_none_or(|seen| seen.contains(&id)) {
                    return None;
                }
                let (origin, request_id) = snapshot
                    .run_identities
                    .get(&item.run_id)
                    .cloned()
                    .unwrap_or_default();
                Some(CoalesceRequest {
                    project_id: snapshot.project_id.clone(),
                    provenance: CoalesceProvenance::TransitionNotice,
                    event: Some(TransitionEvent {
                        run_id: item.run_id.clone(),
                        from_state: None,
                        to_state: label.to_string(),
                        detail: item.summary.clone(),
                        observed_at: now,
                        origin,
                        request_id,
                    }),
                    user_message_id: None,
                    received_at: now,
                })
            })
            .collect()
    }

    #[cfg(test)]
    fn observe(&mut self, snapshot: &ProjectBoardSnapshot, now: Instant) -> Vec<CoalesceRequest> {
        let eligible: BoardWakes = snapshot_notices(snapshot)
            .into_iter()
            .map(|n| {
                (
                    (n.label, n.run_id),
                    BoardWake {
                        owner: None,
                        key: String::new(),
                    },
                )
            })
            .collect();
        self.requests(snapshot, now, &eligible, eligible.keys().cloned().collect())
    }
}

fn healthy(fleet: &SharedFleetProjector, project: &str) -> bool {
    fleet.with_projector(|p| {
        p.project_state(project).is_some_and(|s| {
            s.health == super::fleet_projector::ProjectSyncHealth::Healthy
                && s.snapshot.is_some()
                && !s.in_flight
        })
    })
}

#[derive(Default)]
struct DeliveryBackoff(BTreeMap<String, (Instant, u64)>);

impl DeliveryBackoff {
    fn ready(&self, id: &str) -> bool {
        self.0
            .get(id)
            .is_none_or(|(until, _)| Instant::now() >= *until)
    }

    fn record(&mut self, id: String, transient: bool) {
        if transient {
            let seconds = self.0.get(&id).map_or(15, |(_, secs)| (secs * 2).min(60));
            self.0
                .insert(id, (Instant::now() + Duration::from_secs(seconds), seconds));
        } else {
            self.0.remove(&id);
        }
    }
}

async fn collect_board_notices(
    db: &Arc<DeskDb>,
    detector: &mut TransitionDetector,
    fleet: &SharedFleetProjector,
    coalescer: &SharedWakeCoalescer,
    refreshed: Vec<String>,
    backoff: &mut DeliveryBackoff,
) -> (Vec<CoalescedWake>, bool) {
    let mut changed = false;
    let mut ready = Vec::new();
    for project in refreshed {
        let Some(snapshot) = fleet.with_projector(|p| {
            p.project_state(&project)
                .filter(|s| s.health == super::fleet_projector::ProjectSyncHealth::Healthy)?
                .snapshot
                .clone()
        }) else {
            continue;
        };
        let notices = snapshot_notices(&snapshot);
        let id = project.clone();
        let result = run_db(db, move |db| {
            let enabled = crate::capability::pm_work_tasks_enabled_for_data_dir(db.data_dir());
            db.reconcile_board_wakes(&id, &notices, enabled)
        })
        .await;
        let af_desk_db::pm_wake::ReconciledBoard {
            eligible,
            unowned,
            pending_changed,
        } = match result {
            Ok(result) => result,
            Err(err) => {
                eprintln!("PM board reconciliation failed for {project}: {err}");
                backoff.record(project.clone(), true);
                let discarded = coalescer.with_coalescer(|c| c.discard_project(&project));
                detector.retry_unowned(&project, discarded);
                continue;
            }
        };
        changed |= pending_changed;
        let requests = if backoff.ready(&project) {
            detector.requests(&snapshot, Instant::now(), &eligible, unowned)
        } else {
            if let Some(seen) = detector.unowned_seen.get_mut(&project) {
                seen.retain(|id| unowned.contains(id));
            }
            Vec::new()
        };
        coalescer.with_coalescer(|c| {
            c.retain_transitions(&project, |event| {
                eligible.contains_key(&(event.to_state.clone(), event.run_id.clone()))
            });
            for request in requests {
                if request
                    .event
                    .as_ref()
                    .is_some_and(|event| c.contains_transition(&project, event))
                {
                    continue;
                }
                if let WakeAction::Immediate(wake) = c.submit(request) {
                    ready.push(wake);
                }
            }
        });
    }
    let healthy_projects: BTreeSet<_> = fleet.with_projector(|p| {
        p.projects()
            .iter()
            .filter(|(_, s)| {
                s.health == super::fleet_projector::ProjectSyncHealth::Healthy
                    && s.snapshot.is_some()
                    && !s.in_flight
            })
            .map(|(id, _)| id.clone())
            .collect()
    });
    ready.extend(coalescer.with_coalescer(|c| {
        c.flush_due_if(Instant::now(), |id| {
            healthy_projects.contains(id) && backoff.ready(id)
        })
    }));
    (ready, changed)
}

#[derive(Default)]
struct RecipientNoticeGroup {
    events: Vec<TransitionEvent>,
    overflow_runs: Vec<String>,
    transition_count: usize,
    pending: Vec<String>,
    marks: Vec<PmWakeMark>,
    unowned: Vec<NoticeId>,
    ready_to_merge: bool,
}

#[cfg(test)]
fn collect_due_notices(
    detector: &mut TransitionDetector,
    fleet: &SharedFleetProjector,
    coalescer: &SharedWakeCoalescer,
    now: Instant,
) -> Vec<CoalescedWake> {
    let requests: Vec<CoalesceRequest> = fleet.with_projector(|projector| {
        detector
            .unowned_seen
            .retain(|id, _| projector.projects().contains_key(id));
        projector
            .projects()
            .values()
            .filter_map(|state| state.snapshot.as_ref())
            .flat_map(|snapshot| detector.observe(snapshot, now))
            .collect()
    });
    coalescer.with_coalescer(|coalescer| {
        let mut ready = Vec::new();
        for request in requests {
            if let WakeAction::Immediate(wake) = coalescer.submit(request) {
                ready.push(wake);
            }
        }
        ready.extend(coalescer.flush_due(now));
        ready
    })
}

fn format_recipient_group_summary(group: &RecipientNoticeGroup) -> String {
    if group.overflow_runs.is_empty() {
        return format_transition_summary(
            group.transition_count,
            &group.events,
            DEFAULT_SUMMARY_MAX_BYTES,
        );
    }
    let total_runs = group.events.len() + group.overflow_runs.len();
    let mut parts = Vec::with_capacity(total_runs);
    for ev in &group.events {
        if let Some(prev) = &ev.from_state {
            parts.push(format!("{}({prev}->{})", ev.run_id, ev.to_state));
        } else {
            parts.push(format!("{}(->{})", ev.run_id, ev.to_state));
        }
    }
    for run_id in &group.overflow_runs {
        parts.push(run_id.clone());
    }
    let rendered = format!(
        "{} transition(s) across {total_runs} run(s): {}",
        group.transition_count,
        parts.join(", ")
    );
    truncate_utf8_with_ellipsis(&rendered, DEFAULT_SUMMARY_MAX_BYTES)
}

fn wake_notices(wake: &CoalescedWake) -> Vec<BoardNotice> {
    wake.latest_events
        .iter()
        .chain(wake.overflow_latest.values())
        .map(|ev| {
            let (origin, request_id) = wake
                .run_identities
                .get(&ev.run_id)
                .cloned()
                .unwrap_or_default();
            BoardNotice {
                label: ev.to_state.clone(),
                run_id: ev.run_id.clone(),
                origin: ev.origin.clone().or(origin),
                request_id: ev.request_id.clone().or(request_id),
            }
        })
        .collect()
}

fn group_notices(
    wake: &CoalescedWake,
    active_pm: Option<String>,
    eligible: BoardWakes,
) -> BTreeMap<String, RecipientNoticeGroup> {
    let mut groups = BTreeMap::<String, RecipientNoticeGroup>::new();
    let mut by_run = BTreeMap::<String, Vec<_>>::new();
    for ((label, run), board) in eligible {
        if board.owner.is_some() || wake.transition_ids.contains(&(label.clone(), run.clone())) {
            by_run.entry(run).or_default().push((label, board));
        }
    }
    for event in wake
        .latest_events
        .iter()
        .chain(wake.overflow_latest.values())
    {
        let Some(notices) = by_run.remove(&event.run_id) else {
            continue;
        };
        let mut labels = Vec::new();
        let Some(parent) = notices
            .first()
            .and_then(|(_, board)| board.owner.as_ref())
            .map(|(_, parent)| parent)
            .or(active_pm.as_ref())
        else {
            continue;
        };
        let group = groups.entry(parent.clone()).or_default();
        for (label, board) in notices {
            group.ready_to_merge |= label == "ready_to_merge";
            if let Some((slice, _)) = board.owner {
                group.marks.push(PmWakeMark {
                    task_id: slice,
                    keys: vec![board.key.clone()],
                });
            } else {
                group.unowned.push((label.clone(), event.run_id.clone()));
            }
            group.pending.push(board.key);
            labels.push(label);
        }
        let mut event = event.clone();
        event.to_state = labels.join("+");
        group.transition_count = group.transition_count.saturating_add(
            wake.run_event_counts
                .get(&event.run_id)
                .copied()
                .unwrap_or(1),
        );
        if wake.overflow_latest.contains_key(&event.run_id) {
            group.overflow_runs.push(event.run_id.clone());
        } else {
            group.events.push(event);
        }
    }
    if wake.latest_events.is_empty()
        && wake.overflow_runs.is_empty()
        && let Some(parent) = active_pm
    {
        groups.entry(parent).or_default();
    }
    groups
}

#[cfg(test)]
async fn deliver_transition_notices<P: RoleWakePort + Sync>(
    port: &P,
    db: &Arc<DeskDb>,
    wakes: Vec<CoalescedWake>,
) -> usize
where
    P::Error: std::fmt::Debug,
{
    let mut count = 0;
    for wake in wakes {
        db.reconcile_board_wakes(
            &wake.project_id,
            &wake_notices(&wake),
            crate::capability::pm_work_tasks_enabled_for_data_dir(db.data_dir()),
        )
        .expect("reconcile");
        count += deliver_board_notice(port, db, wake, None, &mut TransitionDetector::default())
            .await
            .0;
    }
    count
}

async fn deliver_board_notice<P: RoleWakePort + Sync>(
    port: &P,
    db: &Arc<DeskDb>,
    wake: CoalescedWake,
    fleet: Option<&SharedFleetProjector>,
    detector: &mut TransitionDetector,
) -> (usize, bool)
where
    P::Error: std::fmt::Debug,
{
    let project = &wake.project_id;
    let id = project.clone();
    let notices = fleet
        .and_then(|f| {
            f.with_projector(|p| {
                let snapshot = p.project_state(project)?.snapshot.as_ref()?;
                Some(
                    snapshot_notices(snapshot)
                        .into_iter()
                        .filter(|notice| wake.run_event_counts.contains_key(&notice.run_id))
                        .collect(),
                )
            })
        })
        .unwrap_or_else(|| wake_notices(&wake));
    let loaded = run_db(db, move |db| {
        let enabled = crate::capability::pm_work_tasks_enabled_for_data_dir(db.data_dir());
        Ok((
            db.active_role_session_id("pm", Some(&id))?,
            db.board_wakes_for_delivery(&id, &notices, enabled)?,
        ))
    })
    .await;
    let Ok((active, eligible)) = loaded else {
        detector.retry_unowned(project, wake.transition_ids);
        return (0, true);
    };
    let mut delivered = 0;
    let mut transient = false;
    for (parent, group) in group_notices(&wake, active, eligible) {
        let sid = parent.clone();
        let only_failures = !group.ready_to_merge;
        let readiness = run_db(db, move |db| db.pm_wake_readiness(&sid, only_failures)).await;
        if fleet.is_some_and(|f| !healthy(f, project)) {
            detector.retry_unowned(project, group.unowned);
            continue;
        }
        let mut capped = matches!(readiness, Ok(PmWakeReadiness::Capped));
        if readiness.is_err() {
            transient = true;
        }
        if matches!(readiness, Ok(PmWakeReadiness::Ready)) {
            let summary = if group.pending.is_empty() {
                wake.summary.clone()
            } else {
                format_recipient_group_summary(&group)
            };
            let request = RoleWakeRequest {
                target: RoleTarget::Pm(project.clone()),
                session_id: Some(parent.clone()),
                provenance: WakeProvenance::TransitionNotice,
                binding_id: None,
                raw_sha256: None,
                shared_turn: false,
                pm_wake_only_failures: only_failures,
                body: json!({"input":{"text":format!("[Worker transition] {summary}")}}),
            };
            match wake_role(port, db, request).await {
                Ok(outcome) => {
                    delivered += 1;
                    if !group.marks.is_empty()
                        && let Some(turn) = outcome
                            .delivery
                            .get("turnId")
                            .and_then(serde_json::Value::as_str)
                    {
                        let turn = turn.to_owned();
                        let id = project.clone();
                        if let Err(err) = run_db(db, move |db| {
                            db.claim_board_wake_keys(&id, &parent, &turn, None, &group.marks)
                        })
                        .await
                        {
                            eprintln!("PM board claim failed: {err}");
                            transient = true;
                        }
                    }
                    continue;
                }
                Err(err) => {
                    if P::is_role_session_archived_error(&err) {
                        detector.retry_unowned(project, group.unowned);
                        continue;
                    }
                    if let Some((code, message)) = P::wake_error_pair(&err) {
                        if code == PM_WAKE_NOT_NOW {
                            capped = true;
                        } else if RETRY_LATER.contains(&code.as_str())
                            || NOT_STARTED.contains(&code.as_str())
                        {
                            transient = true;
                        } else {
                            let message = af_redact::redact_sensitive_text(&message);
                            let sid = parent.clone();
                            if let Err(err) = run_db(db, move |db| {
                                db.record_failed_pm_wake(&sid, &code, &message)
                            })
                            .await
                            {
                                eprintln!("PM wake failure could not be recorded: {err}");
                                transient = true;
                            }
                        }
                    } else {
                        eprintln!("PM board notice failed: {err:?}");
                        transient = true;
                    }
                }
            }
        }
        if capped {
            match run_db(db, move |db| {
                db.record_pm_pending_wake_keys(&parent, &group.pending)
            })
            .await
            {
                Ok(true) => {
                    port.notify_db_changed();
                    continue;
                }
                Ok(false) => {}
                Err(_) => transient = true,
            }
        }
        detector.retry_unowned(project, group.unowned);
    }
    (delivered, transient)
}

/// Starts the fleet poll loop: mirrors E-STOP onto the hold gate, registers active projects, polls due ones through `af`, and delivers coalesced transition notices to project PMs through `notice_port`.
pub fn spawn_fleet_poll_loop<P>(
    db: Arc<DeskDb>,
    home_dir: PathBuf,
    runtime: &OrchestrationRuntime,
    notice_port: P,
    mut shutdown_rx: watch::Receiver<bool>,
) where
    P: RoleWakePort + Send + Sync + 'static,
    P::Error: std::fmt::Debug + Send,
{
    let fleet = runtime.fleet.clone();
    let coalescer = runtime.coalescer.clone();
    let timeout = fleet.with_projector(|p| p.config().project_timeout);
    let fetcher = AfBoardFetcher::new(Arc::clone(&db), home_dir, timeout);
    tokio::spawn(async move {
        let mut detector = TransitionDetector::default();
        let mut backoff = DeliveryBackoff::default();
        let mut db_sync = FleetDbSyncState::default();
        #[cfg(any(test, feature = "test-support"))]
        let tick_interval = test_fleet_poll_tick_from_env().unwrap_or(FLEET_POLL_TICK);
        #[cfg(not(any(test, feature = "test-support")))]
        let tick_interval = FLEET_POLL_TICK;
        let mut ticker = tokio::time::interval(tick_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    sync_fleet_db_if_changed(&db, &fleet, &mut db_sync).await;
                    let registered: BTreeSet<String> = fleet.with_projector(|p| {
                        p.projects().keys().cloned().collect()
                    });
                    coalescer.with_coalescer(|c| c.retain_projects(|id| registered.contains(id)));
                    detector.unowned_seen.retain(|id, _| registered.contains(id));
                    backoff.0.retain(|id, _| registered.contains(id));
                    let report = tokio::select! {
                        report = fleet.poll_due_projects(&fetcher, Instant::now()) => report,
                        changed = shutdown_rx.changed() => {
                            if changed.is_err() || *shutdown_rx.borrow() {
                                break;
                            }
                            continue;
                        }
                    };
                    let (wakes, changed) = collect_board_notices(
                        &db, &mut detector, &fleet, &coalescer, report.refreshed, &mut backoff,
                    ).await;
                    if changed {
                        notice_port.notify_db_changed();
                    }
                    for wake in wakes {
                        let id = wake.project_id.clone();
                        let (_, transient) = deliver_board_notice(
                            &notice_port, &db, wake, Some(&fleet), &mut detector,
                        ).await;
                        backoff.record(id, transient);
                    }
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::fair_limits::{HostLiveChild, LiveRunSlot, WaitingKind as FairWaiting};
    use super::super::fleet_projector::ProjectPollResult;
    use super::*;

    const BOARD: &str = r#"{
        "schema": "af-board/1",
        "runs": [
            {"run": "r-live", "desired": "live", "waiting": {"kind": "none"}, "card_state": "WORKING"},
            {"run": "r-human", "desired": "live", "waiting": {"kind": "human"}, "card_state": "WORKING"},
            {"run": "r-conflict", "desired": "live", "waiting": {"kind": "none"}, "card_state": "CONFLICT"},
            {"run": "r-failed", "desired": "paused", "waiting": {"kind": "none"}, "card_state": "FAILED"},
            {"run": "r-done", "desired": "done", "waiting": {"kind": "none"}, "card_state": "DONE"},
            {"run": "r-merged", "desired": "done", "waiting": {"kind": "none"}, "card_state": "DONE"}
        ],
        "requests": [
            {"request_id": "q1", "state": "queued"},
            {"request_id": "q2", "state": "queued", "refused": "capacity"},
            {"request_id": "q3", "state": "cancelled"}
        ],
        "prs": [
            {"run": "r-done", "sha": "a", "url": "u", "number": 1, "merged": false},
            {"run": "r-merged", "sha": "b", "url": "u", "number": 2, "merged": true}
        ]
    }"#;

    fn categories(snap: &ProjectBoardSnapshot) -> Vec<(TriageCategory, &str)> {
        snap.exceptions
            .iter()
            .map(|e| (e.category, e.run_id.as_str()))
            .collect()
    }

    #[test]
    fn board_argv_scopes_to_one_project_read_only() {
        assert_eq!(
            board_argv("p1"),
            ["status", "--project", "p1", "--board"].map(String::from)
        );
    }

    #[test]
    fn parser_projects_counts_and_exceptions() {
        let snap = parse_project_board("p1", BOARD).expect("snapshot");
        assert_eq!(snap.project_id, "p1");
        assert_eq!(snap.live_runs, 3);
        assert_eq!(snap.queued_runs, 2);
        assert_eq!(
            categories(&snap),
            vec![
                (TriageCategory::NeedsYou, "r-human"),
                (TriageCategory::Conflict, "r-conflict"),
                (TriageCategory::Blocked, "r-failed"),
                (TriageCategory::ReadyToMerge, "r-done"),
                (TriageCategory::Blocked, "q2"),
            ]
        );
        assert!(snap.is_active());
    }

    #[test]
    fn parser_rejects_foreign_schema_and_garbage() {
        assert!(
            parse_project_board(
                "p1",
                r#"{"schema":"other/1","runs":[],"requests":[],"prs":[]}"#
            )
            .is_err()
        );
        for raw in [
            "not json",
            "",
            r#"{"schema":"af-board/1","runs":["#,
            r#"{"schema":"af-board/1","requests":[],"prs":[]}"#,
        ] {
            assert!(parse_project_board("p1", raw).is_err());
        }
    }

    #[test]
    fn parser_reports_idle_board_as_inactive() {
        let idle = r#"{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}"#;
        let snap = parse_project_board("p1", idle).expect("snapshot");
        assert!(!snap.is_active());
    }

    fn runtime(class_b_off: bool) -> OrchestrationRuntime {
        OrchestrationRuntime::new(
            FairLimitsConfig::default().with_passthrough(class_b_off),
            WakeCoalesceConfig::default().with_passthrough(class_b_off),
            FleetProjectorConfig::default(),
        )
    }

    fn full_snapshots() -> Vec<ProjectCapacitySnapshot> {
        let mut p = ProjectCapacitySnapshot::healthy("p1");
        p.project_cap_override = Some(1);
        p.host_live_children = vec![HostLiveChild {
            pid: 7,
            provider: "claude".to_string(),
        }];
        p.live_runs = vec![LiveRunSlot {
            run_id: "r1".to_string(),
            request_id: Some("r1".to_string()),
            provider: "claude".to_string(),
            attached: true,
            waiting: FairWaiting::None,
        }];
        vec![p]
    }

    #[test]
    fn hold_gate_denies_even_when_class_b_is_off() {
        for off in [false, true] {
            let rt = runtime(off);
            let snaps = vec![ProjectCapacitySnapshot::healthy("p1")];
            assert!(admit_pm_slice(&rt, &snaps, "p1", "claude").is_allowed());
            rt.fleet
                .with_projector(|p| p.activate_global_hold(1, HoldMode::Cancel))
                .expect("hold");
            assert_eq!(
                admit_pm_slice(&rt, &snaps, "p1", "claude"),
                AdmissionVerdict::Denied(GateDenyReason::GlobalHoldActive)
            );
            assert_eq!(
                select_next_pm_admission(&rt, &snaps),
                Err(GateDenyReason::GlobalHoldActive)
            );
        }
    }

    #[test]
    fn fair_limits_apply_unless_class_b_is_off() {
        let snaps = full_snapshots();
        assert_eq!(
            admit_pm_slice(&runtime(false), &snaps, "p1", "claude"),
            AdmissionVerdict::Denied(GateDenyReason::ProjectCapacityFull)
        );
        assert_eq!(
            admit_pm_slice(&runtime(true), &snaps, "p1", "claude"),
            AdmissionVerdict::Allowed
        );
        assert_eq!(
            admit_pm_slice(&runtime(false), &[], "missing", "claude"),
            AdmissionVerdict::Denied(GateDenyReason::UnknownProject)
        );
    }

    #[test]
    fn triage_page_reads_projected_exceptions_from_runtime() {
        let rt = runtime(false);
        let snap = parse_project_board("p1", BOARD).expect("snapshot");
        rt.fleet.with_projector(|p| {
            p.register_project("p1", Instant::now());
            let now = Instant::now();
            let _ = p.claim_due_projects(now);
            p.apply_poll_result("p1", ProjectPollResult::Ok(snap), now);
        });
        let page = home_triage_page(&rt, &TriagePageRequest::default()).expect("page");
        assert_eq!(page.total, 5);
        assert_eq!(page.rows[0].category, TriageCategory::Conflict);
    }

    #[test]
    fn home_counter_line_names_the_most_severe_triage_row() {
        let rt = runtime(false);
        assert!(home_counter_line(&rt).is_none());
        notice_fleet(&rt, &[]);
        let quiet = home_counter_line(&rt).expect("line");
        assert!(!quiet.contains("top="), "{quiet}");
        let snap = parse_project_board("p1", BOARD).expect("snapshot");
        rt.fleet.with_projector(|p| {
            let now = Instant::now();
            let _ = p.claim_due_projects(now);
            p.apply_poll_result("p1", ProjectPollResult::Ok(snap), now);
        });
        let line = home_counter_line(&rt).expect("line");
        assert!(line.ends_with("top=conflict:p1"), "{line}");
        assert!(line.len() <= crate::orchestration::fleet_projector::HOME_COUNTER_MAX_BYTES);
    }

    use super::super::role_wake::WakeGrant;
    use af_desk_db::DbError;

    fn live_board(runs: &[(&str, &str, &str)]) -> BoardSnapshot {
        let entries: Vec<String> = runs
            .iter()
            .map(|(run, desired, waiting)| {
                format!(
                    r#"{{"run": "{run}", "desired": "{desired}", "waiting": {{"kind": "{waiting}"}}, "card_state": "WORKING"}}"#
                )
            })
            .collect();
        let raw = format!(
            r#"{{"schema": "af-board/1", "runs": [{}], "requests": [], "prs": []}}"#,
            entries.join(",")
        );
        parse_board_snapshot(&raw).expect("board")
    }

    #[test]
    fn snapshot_keeps_live_runs_with_waiting_state_for_exact_attribution() {
        let board = live_board(&[
            ("r-a", "live", "none"),
            ("r-b", "live", "human"),
            ("r-gone", "done", "none"),
        ]);
        let snap = project_snapshot_from_board("p1", &board);
        assert_eq!(snap.live_runs, 2);
        assert_eq!(
            snap.live_run_refs,
            vec![
                LiveRunRef {
                    run_id: "r-a".to_string(),
                    request_id: None,
                    waiting: WaitingKind::None,
                },
                LiveRunRef {
                    run_id: "r-b".to_string(),
                    request_id: None,
                    waiting: WaitingKind::Human,
                },
            ]
        );
    }

    fn notice_fleet(rt: &OrchestrationRuntime, exceptions: &[(TriageCategory, &str)]) {
        let now = Instant::now();
        rt.fleet.with_projector(|p| {
            p.register_project("p1", now);
            let _ = p.claim_due_projects(now);
            p.apply_poll_result(
                "p1",
                ProjectPollResult::Ok(ProjectBoardSnapshot {
                    project_id: "p1".to_string(),
                    live_runs: 0,
                    queued_runs: 0,
                    live_run_refs: Vec::new(),
                    exceptions: exceptions
                        .iter()
                        .map(|(category, run)| exception(*category, run, "summary"))
                        .collect(),
                    run_identities: BTreeMap::new(),
                }),
                now,
            );
        });
    }

    #[test]
    fn detector_notices_only_new_exceptions_after_a_baseline_and_coalesces_the_burst() {
        let rt = runtime(false);
        let mut detector = TransitionDetector::default();
        let start = Instant::now();
        notice_fleet(&rt, &[(TriageCategory::NeedsYou, "r-old")]);
        assert!(collect_due_notices(&mut detector, &rt.fleet, &rt.coalescer, start).is_empty());

        notice_fleet(
            &rt,
            &[
                (TriageCategory::NeedsYou, "r-old"),
                (TriageCategory::Conflict, "r-1"),
                (TriageCategory::ReadyToMerge, "r-2"),
                (TriageCategory::Stale, "r-3"),
            ],
        );
        assert!(collect_due_notices(&mut detector, &rt.fleet, &rt.coalescer, start).is_empty());
        assert_eq!(
            rt.coalescer.with_coalescer(|c| c.buffered_project_count()),
            1
        );

        let later = start + WakeCoalesceConfig::default().window + Duration::from_secs(1);
        let wakes = collect_due_notices(&mut detector, &rt.fleet, &rt.coalescer, later);
        assert_eq!(wakes.len(), 1);
        assert_eq!(wakes[0].project_id, "p1");
        assert_eq!(wakes[0].event_count, 2);
        assert!(collect_due_notices(&mut detector, &rt.fleet, &rt.coalescer, later).is_empty());
    }

    #[test]
    fn detector_notices_pass_through_immediately_when_class_b_is_off() {
        let rt = runtime(true);
        let mut detector = TransitionDetector::default();
        let now = Instant::now();
        notice_fleet(&rt, &[]);
        assert!(collect_due_notices(&mut detector, &rt.fleet, &rt.coalescer, now).is_empty());
        notice_fleet(&rt, &[(TriageCategory::Blocked, "r-1")]);
        let wakes = collect_due_notices(&mut detector, &rt.fleet, &rt.coalescer, now);
        assert_eq!(wakes.len(), 1);
        assert_eq!(wakes[0].event_count, 1);
        assert_eq!(
            rt.coalescer.with_coalescer(|c| c.buffered_project_count()),
            0
        );
    }

    struct RecordingPort {
        session_id: String,
        deliveries: std::sync::Mutex<Vec<(String, WakeProvenance, bool, String)>>,
    }

    impl RecordingPort {
        pub fn new(session_id: String) -> Self {
            Self {
                session_id,
                deliveries: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    impl RoleWakePort for RecordingPort {
        type Error = DbError;

        fn is_role_session_archived_error(err: &Self::Error) -> bool {
            matches!(
                err,
                DbError::Conflict {
                    code: "role_session_archived",
                    ..
                }
            )
        }

        fn ensure_role_session(
            &self,
            _target: &RoleTarget,
        ) -> impl Future<Output = Result<String, Self::Error>> + Send {
            let id = self.session_id.clone();
            async move { Ok(id) }
        }

        fn deliver_wake(
            &self,
            session_id: String,
            grant: &WakeGrant,
            body: serde_json::Value,
        ) -> impl Future<Output = Result<serde_json::Value, Self::Error>> + Send {
            let text = body["input"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            self.deliveries.lock().unwrap().push((
                session_id,
                grant.provenance(),
                grant.may_start_sessions(),
                text,
            ));
            async move { Ok(serde_json::json!({})) }
        }

        fn host_mode(&self) -> af_protocol::host_mode::HostMode {
            af_protocol::host_mode::HostMode::Normal
        }
    }

    fn db_with_pm(project_name: &str) -> (Arc<DeskDb>, String, String) {
        let dir = std::env::temp_dir().join(format!(
            "af-fleet-notice-{project_name}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = Arc::new(
            DeskDb::open(
                &dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("db"),
        );
        let (record, _) = db
            .create_project(&serde_json::json!({
                "name": project_name,
                "path": dir.to_string_lossy(),
            }))
            .expect("project");
        let (pm_session, _, _) = db
            .ensure_role_session_with_archived(
                "pm",
                Some(&record.id),
                false,
                &serde_json::json!({}),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("pm session");
        (db, record.id, pm_session.id)
    }

    fn notice_wake(project_id: &str) -> CoalescedWake {
        let now = Instant::now();
        CoalescedWake {
            project_id: project_id.to_string(),
            provenance: CoalesceProvenance::TransitionNotice,
            event_count: 1,
            events: Vec::new(),
            latest_events: Vec::new(),
            transition_ids: BTreeSet::new(),
            overflow_runs: Vec::new(),
            overflow_latest: BTreeMap::new(),
            run_event_counts: BTreeMap::new(),
            run_identities: BTreeMap::new(),
            summary: "r-1 -> conflict".to_string(),
            first_observed_at: now,
            last_observed_at: now,
            user_message_id: None,
        }
    }

    #[tokio::test]
    async fn coalesced_notices_reach_only_existing_project_pms_as_transition_notices() {
        let (db, project_id, pm_session_id) = db_with_pm("notice-pm");
        let port = RecordingPort::new(pm_session_id.clone());
        let delivered = deliver_transition_notices(
            &port,
            &db,
            vec![notice_wake(&project_id), notice_wake("no-such-project")],
        )
        .await;
        assert_eq!(delivered, 1);
        {
            let deliveries = port.deliveries.lock().unwrap();
            assert_eq!(deliveries.len(), 1);
            assert_eq!(deliveries[0].0, pm_session_id);
            assert_eq!(deliveries[0].1, WakeProvenance::TransitionNotice);
            assert!(!deliveries[0].2);
            assert!(deliveries[0].3.contains("r-1 -> conflict"));
        }
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let mut detector = TransitionDetector::default();
        let mut snapshot = project_snapshot_from_board(&project_id, &BoardSnapshot::default());
        assert!(detector.observe(&snapshot, start).is_empty());
        snapshot.exceptions = vec![
            exception(TriageCategory::Conflict, "run-1", "conflict"),
            exception(TriageCategory::ReadyToMerge, "run-1", "ready"),
        ];
        let mut window =
            super::super::wake_coalesce::WakeCoalescer::new(WakeCoalesceConfig::default());
        let requests = detector.observe(&snapshot, start);
        for request in &requests {
            window.submit(request.clone());
        }
        assert_eq!(requests.len(), 2);
        for request in &requests {
            assert!(window.contains_transition(&project_id, request.event.as_ref().unwrap()));
        }
        let before = deadline - Duration::from_secs(1);
        assert!(window.flush_due(before).is_empty());
        snapshot.exceptions.pop();
        assert!(detector.observe(&snapshot, before).is_empty());
        window.retain_transitions(&project_id, |event| event.to_state == "conflict");
        assert_eq!(window.next_deadline(), Some(deadline));
        let wakes = window.flush_due(deadline);
        assert_eq!(wakes.len(), 1);
        assert_eq!(wakes[0].event_count, 1);
        assert_eq!(deliver_transition_notices(&port, &db, wakes).await, 1);
        let deliveries = port.deliveries.lock().unwrap();
        assert_eq!(deliveries.len(), 2);
        assert_eq!(deliveries[1].0, pm_session_id);
        assert!(deliveries[1].3.contains("run-1(->conflict)"));
        assert!(!deliveries[1].3.contains("ready_to_merge"));
    }

    #[tokio::test]
    async fn coalesced_notices_are_refused_while_estop_is_active() {
        let (db, project_id, pm_session_id) = db_with_pm("notice-estop");
        db.set_estop(true).expect("estop");
        let port = RecordingPort::new(pm_session_id);
        let delivered =
            deliver_transition_notices(&port, &db, vec![notice_wake(&project_id)]).await;
        assert_eq!(delivered, 0);
        assert!(port.deliveries.lock().unwrap().is_empty());
    }

    fn set_pm_work_tasks_flag(db: &DeskDb, enabled: bool) {
        let dir = db.data_dir().expect("data dir");
        std::fs::write(
            dir.join("settings.json"),
            serde_json::json!({ "sessions": { "pmWorkTasks": enabled } }).to_string(),
        )
        .expect("write settings");
    }

    fn two_pms(db: &DeskDb, project_id: &str, first_pm: String) -> (String, String) {
        let (second, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": project_id,
                    "role": "pm",
                    "provider": "claude",
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("second pm");
        let active = db
            .active_role_session_id("pm", Some(project_id))
            .expect("active pm lookup")
            .expect("active pm");
        let other = if active == first_pm {
            second.id
        } else {
            first_pm
        };
        assert_ne!(other, active);
        (other, active)
    }

    fn seed_parent_work_runs(
        db: &DeskDb,
        project_id: &str,
        parent_session_id: &str,
        plan_id: &str,
        slices: &[(&str, Option<&str>)],
    ) {
        let plan_sha = format!("sha-{plan_id}");
        let tasks: Vec<af_desk_db::NewPmWorkTask> = slices
            .iter()
            .enumerate()
            .map(|(idx, (slice_id, _))| {
                let slice_ref = format!("s{idx}");
                af_desk_db::NewPmWorkTask {
                    slice: af_desk_db::NewPmSwarmSlice {
                        slice_id: (*slice_id).to_string(),
                        project_id: project_id.to_string(),
                        mode: af_desk_db::SliceMode::Plan,
                        provenance: af_desk_db::SliceProvenance::User,
                        declared_owned_paths_json: "[]".to_string(),
                        plan_id: Some(plan_id.to_string()),
                        plan_sha: Some(plan_sha.clone()),
                        authorized_estop_epoch: 0,
                        request_id: af_desk_db::plan_slice_request_id(plan_id, &slice_ref, 0),
                        pinned_provider: "claude".to_string(),
                        pinned_model: "model-x".to_string(),
                        pinned_effort: None,
                    },
                    completion: af_desk_db::WorkCompletion::Checks,
                    kind: None,
                    title: Some(format!("task {idx}")),
                    depends_on: Vec::new(),
                }
            })
            .collect();
        db.create_pm_work_plan(&af_desk_db::PmWorkPlanInput {
            parent_session_id,
            project_id,
            plan_id,
            plan_sha: &plan_sha,
            body_json: "{}",
            tasks: &tasks,
        })
        .expect("plan");
        db.decide_pm_batch(project_id, plan_id, &plan_sha, true, |_, _| Ok(()))
            .expect("approve");
        for (slice_id, run_id) in slices {
            db.claim_pm_work_run(slice_id, &[]).expect("claim");
            if let Some(run_id) = run_id {
                db.record_pm_swarm_slice_run(slice_id, run_id)
                    .expect("record run");
            }
        }
    }

    fn notice_wake_with_events(project_id: &str, transitions: &[(&str, &str)]) -> CoalescedWake {
        let now = Instant::now();
        let events: Vec<TransitionEvent> = transitions
            .iter()
            .map(|(run_id, to_state)| TransitionEvent {
                run_id: (*run_id).to_string(),
                from_state: None,
                to_state: (*to_state).to_string(),
                detail: (*to_state).to_string(),
                observed_at: now,
                origin: None,
                request_id: None,
            })
            .collect();
        let mut latest_by_run: BTreeMap<String, TransitionEvent> = BTreeMap::new();
        let mut run_event_counts: BTreeMap<String, usize> = BTreeMap::new();
        for ev in &events {
            latest_by_run.insert(ev.run_id.clone(), ev.clone());
            run_event_counts
                .entry(ev.run_id.clone())
                .and_modify(|count| *count = count.saturating_add(1))
                .or_insert(1);
        }
        let latest_events: Vec<TransitionEvent> = latest_by_run.into_values().collect();
        let summary = format_transition_summary(events.len(), &events, DEFAULT_SUMMARY_MAX_BYTES);
        CoalescedWake {
            project_id: project_id.to_string(),
            provenance: CoalesceProvenance::TransitionNotice,
            event_count: events.len(),
            transition_ids: events
                .iter()
                .map(|e| (e.to_state.clone(), e.run_id.clone()))
                .collect(),
            events,
            latest_events,
            overflow_runs: Vec::new(),
            overflow_latest: BTreeMap::new(),
            run_event_counts,
            run_identities: BTreeMap::new(),
            summary,
            first_observed_at: now,
            last_observed_at: now,
            user_message_id: None,
        }
    }

    #[tokio::test]
    async fn transition_notice_routes_to_live_parent_pm_and_respects_work_tasks_flag() {
        let (db, project_id, pm_a) = db_with_pm("notice-parent");
        let dir = db.data_dir().map(std::path::Path::to_path_buf);
        let (pm_old, pm_new) = two_pms(&db, &project_id, pm_a);
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_old,
            "plan-1",
            &[("slice-owned", Some("r-owned")), ("slice-refused", None)],
        );

        set_pm_work_tasks_flag(&db, false);
        let port_off = RecordingPort::new(pm_new.clone());
        let delivered_off = deliver_transition_notices(
            &port_off,
            &db,
            vec![notice_wake_with_events(
                &project_id,
                &[("r-owned", "needs_you")],
            )],
        )
        .await;
        assert_eq!(delivered_off, 1);
        let off_deliveries = port_off.deliveries.lock().unwrap().clone();
        assert_eq!(off_deliveries.len(), 1);
        assert_eq!(off_deliveries[0].0, pm_new);

        set_pm_work_tasks_flag(&db, true);
        let port_on = RecordingPort::new(pm_new.clone());
        let delivered_on = deliver_transition_notices(
            &port_on,
            &db,
            vec![
                notice_wake_with_events(&project_id, &[("r-owned", "needs_you")]),
                notice_wake_with_events(&project_id, &[("slice-refused", "blocked")]),
            ],
        )
        .await;
        assert_eq!(delivered_on, 2);
        let on_deliveries = port_on.deliveries.lock().unwrap().clone();
        assert_eq!(on_deliveries.len(), 2);
        assert_eq!(on_deliveries[0].0, pm_old);
        assert_eq!(on_deliveries[0].1, WakeProvenance::TransitionNotice);
        assert!(!on_deliveries[0].2);
        assert!(on_deliveries[0].3.contains("r-owned"));
        assert_eq!(on_deliveries[1].0, pm_old);
        assert!(on_deliveries[1].3.contains("slice-refused"));

        drop(db);
        if let Some(dir) = dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn transition_notice_falls_back_to_active_pm_when_parent_missing_or_archived() {
        let (db, project_id, pm_a) = db_with_pm("notice-fallback");
        let dir = db.data_dir().map(std::path::Path::to_path_buf);
        let (pm_old, pm_new) = two_pms(&db, &project_id, pm_a);
        set_pm_work_tasks_flag(&db, true);
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_old,
            "plan-2",
            &[("slice-a", Some("r-owned")), ("slice-b", Some("r-owned-2"))],
        );

        let port = RecordingPort::new(pm_new.clone());
        let delivered_untracked = deliver_transition_notices(
            &port,
            &db,
            vec![notice_wake_with_events(
                &project_id,
                &[("r-untracked", "conflict")],
            )],
        )
        .await;
        assert_eq!(delivered_untracked, 1);

        db.set_session_archived(&pm_old, true)
            .expect("archive parent");
        let delivered_archived = deliver_transition_notices(
            &port,
            &db,
            vec![notice_wake_with_events(
                &project_id,
                &[("r-owned", "blocked")],
            )],
        )
        .await;
        assert_eq!(delivered_archived, 0);

        let deliveries = port.deliveries.lock().unwrap().clone();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].0, pm_new);
        assert!(deliveries[0].3.contains("r-untracked"));

        let err = wake_role(
            &port,
            &db,
            RoleWakeRequest {
                target: RoleTarget::Pm(project_id.clone()),
                session_id: Some(pm_old.clone()),
                provenance: WakeProvenance::TransitionNotice,
                binding_id: None,
                raw_sha256: None,
                shared_turn: false,
                pm_wake_only_failures: false,
                body: serde_json::json!({ "input": { "text": "archived" } }),
            },
        )
        .await
        .expect_err("archived target session must be rejected");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "role_session_archived",
                    ..
                }
            ),
            "{err:?}"
        );

        let (worker, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": project_id,
                    "role": "worker",
                    "provider": "claude",
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("worker session");
        let role_err = wake_role(
            &port,
            &db,
            RoleWakeRequest {
                target: RoleTarget::Pm(project_id.clone()),
                session_id: Some(worker.id),
                provenance: WakeProvenance::TransitionNotice,
                binding_id: None,
                raw_sha256: None,
                shared_turn: false,
                pm_wake_only_failures: false,
                body: serde_json::json!({ "input": { "text": "wrong role" } }),
            },
        )
        .await
        .expect_err("wrong role target session must be rejected");
        assert!(
            matches!(
                role_err,
                DbError::Conflict {
                    code: "role_session_mismatch",
                    ..
                }
            ),
            "{role_err:?}"
        );

        let other_dir = std::env::temp_dir().join(format!(
            "af-fleet-notice-other-project-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&other_dir).expect("other dir");
        let (other_project, _) = db
            .create_project(&serde_json::json!({
                "name": "other-project",
                "path": other_dir.to_string_lossy(),
            }))
            .expect("other project");
        let (other_pm, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": other_project.id,
                    "role": "pm",
                    "provider": "claude",
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("other pm");
        let project_err = wake_role(
            &port,
            &db,
            RoleWakeRequest {
                target: RoleTarget::Pm(project_id.clone()),
                session_id: Some(other_pm.id),
                provenance: WakeProvenance::TransitionNotice,
                binding_id: None,
                raw_sha256: None,
                shared_turn: false,
                pm_wake_only_failures: false,
                body: serde_json::json!({ "input": { "text": "wrong project" } }),
            },
        )
        .await
        .expect_err("wrong project target session must be rejected");
        assert!(
            matches!(
                project_err,
                DbError::Conflict {
                    code: "role_session_mismatch",
                    ..
                }
            ),
            "{project_err:?}"
        );
        let _ = std::fs::remove_dir_all(&other_dir);

        drop(db);
        if let Some(dir) = dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn coalesced_transitions_split_by_recipient_and_merge_same_recipient() {
        let (db, project_id, pm_a) = db_with_pm("notice-split");
        let dir = db.data_dir().map(std::path::Path::to_path_buf);
        let (pm_old, pm_new) = two_pms(&db, &project_id, pm_a);
        let (pm_arch_rec, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": project_id,
                    "role": "pm",
                    "provider": "claude",
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("arch pm");
        let pm_arch = pm_arch_rec.id;
        set_pm_work_tasks_flag(&db, true);
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_old,
            "plan-old",
            &[
                ("slice-old-1", Some("r-old-1")),
                ("slice-old-2", Some("r-old-2")),
            ],
        );
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_arch,
            "plan-arch",
            &[
                ("slice-arch-1", Some("r-arch")),
                ("slice-arch-2", Some("r-arch-2")),
            ],
        );
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_new,
            "plan-new",
            &[
                ("slice-new-1", Some("r-new")),
                ("slice-new-2", Some("r-new-2")),
            ],
        );
        db.set_session_archived(&pm_arch, true)
            .expect("archive third pm");
        assert_eq!(
            db.active_role_session_id("pm", Some(&project_id))
                .expect("active")
                .as_deref(),
            Some(pm_new.as_str())
        );

        let port = RecordingPort::new(pm_new.clone());
        let split_wake = notice_wake_with_events(
            &project_id,
            &[
                ("r-old-1", "needs_you"),
                ("r-arch", "blocked"),
                ("r-old-2", "ready_to_merge"),
                ("r-orphan", "conflict"),
            ],
        );
        let delivered = deliver_transition_notices(&port, &db, vec![split_wake]).await;
        assert_eq!(delivered, 2);
        let by_session: BTreeMap<String, String> = port
            .deliveries
            .lock()
            .unwrap()
            .iter()
            .map(|(sid, _, _, text)| (sid.clone(), text.clone()))
            .collect();
        assert_eq!(by_session.len(), 2);
        let old_text = by_session.get(&pm_old).expect("pm_old notice");
        assert!(
            old_text.contains("r-old-1") && old_text.contains("r-old-2"),
            "{old_text}"
        );
        assert!(
            !old_text.contains("r-arch") && !old_text.contains("r-orphan"),
            "{old_text}"
        );
        let new_text = by_session.get(&pm_new).expect("pm_new notice");
        assert!(new_text.contains("r-orphan"), "{new_text}");
        assert!(
            !new_text.contains("r-arch")
                && !new_text.contains("r-old-1")
                && !new_text.contains("r-old-2"),
            "{new_text}"
        );

        let port_merge = RecordingPort::new(pm_new.clone());
        let merged_wake = notice_wake_with_events(
            &project_id,
            &[("r-new", "needs_you"), ("r-orphan", "conflict")],
        );
        let delivered_merged =
            deliver_transition_notices(&port_merge, &db, vec![merged_wake]).await;
        assert_eq!(delivered_merged, 1);
        let merged_deliveries = port_merge.deliveries.lock().unwrap();
        assert_eq!(merged_deliveries.len(), 1);
        assert_eq!(merged_deliveries[0].0, pm_new);
        assert!(
            merged_deliveries[0].3.contains("r-new") && merged_deliveries[0].3.contains("r-orphan"),
            "{}",
            merged_deliveries[0].3
        );
        drop(merged_deliveries);

        drop(db);
        if let Some(dir) = dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn burst_over_64_events_routes_from_latest_by_run_without_cross_pm_leak() {
        let (db, project_id, pm_a) = db_with_pm("notice-burst");
        let dir = db.data_dir().map(std::path::Path::to_path_buf);
        let (pm_old, pm_new) = two_pms(&db, &project_id, pm_a);
        set_pm_work_tasks_flag(&db, true);

        let a_ids: Vec<String> = (0..63).map(|i| format!("a{i:02}")).collect();
        let a_slices: Vec<(&str, Option<&str>)> = a_ids
            .iter()
            .map(|id| (id.as_str(), Some(id.as_str())))
            .collect();
        seed_parent_work_runs(&db, &project_id, &pm_old, "plan-a", &a_slices);
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_new,
            "plan-b",
            &[("b00", Some("b00")), ("b01", Some("b01"))],
        );

        let now = Instant::now();
        let mut coalescer = super::super::wake_coalesce::WakeCoalescer::new(WakeCoalesceConfig {
            window: Duration::from_secs(30),
            ..WakeCoalesceConfig::default()
        });
        for id in &a_ids {
            coalescer.submit(CoalesceRequest {
                project_id: project_id.clone(),
                provenance: CoalesceProvenance::TransitionNotice,
                event: Some(TransitionEvent {
                    run_id: id.clone(),
                    from_state: None,
                    to_state: "b".to_string(),
                    detail: "b".to_string(),
                    observed_at: now,
                    origin: None,
                    request_id: None,
                }),
                user_message_id: None,
                received_at: now,
            });
        }
        coalescer.submit(CoalesceRequest {
            project_id: project_id.clone(),
            provenance: CoalesceProvenance::TransitionNotice,
            event: Some(TransitionEvent {
                run_id: "b00".to_string(),
                from_state: None,
                to_state: "b".to_string(),
                detail: "b".to_string(),
                observed_at: now,
                origin: None,
                request_id: None,
            }),
            user_message_id: None,
            received_at: now,
        });
        coalescer.submit(CoalesceRequest {
            project_id: project_id.clone(),
            provenance: CoalesceProvenance::TransitionNotice,
            event: Some(TransitionEvent {
                run_id: "a00".to_string(),
                from_state: Some("b".to_string()),
                to_state: "c".to_string(),
                detail: "c".to_string(),
                observed_at: now,
                origin: None,
                request_id: None,
            }),
            user_message_id: None,
            received_at: now,
        });
        let mut wakes = coalescer.flush_all();
        assert_eq!(wakes.len(), 1);
        let wake = wakes.pop().expect("wake");
        assert_eq!(wake.event_count, 65);
        assert!(wake.events.iter().all(|ev| ev.run_id != "b00"));
        assert!(wake.latest_events.iter().any(|ev| ev.run_id == "b00"));
        assert!(wake.summary.contains("b00"), "{}", wake.summary);

        let port = RecordingPort::new(pm_new.clone());
        let delivered = deliver_transition_notices(&port, &db, vec![wake]).await;
        assert_eq!(delivered, 2);
        let by_session: BTreeMap<String, String> = port
            .deliveries
            .lock()
            .unwrap()
            .iter()
            .map(|(sid, _, _, text)| (sid.clone(), text.clone()))
            .collect();
        assert_eq!(by_session.len(), 2);
        let a_text = by_session.get(&pm_old).expect("pm_old notice");
        assert!(
            a_text.contains("64 transition(s) across 63 run(s):"),
            "{a_text}"
        );
        assert!(a_text.contains("a00(b->c)"), "{a_text}");
        assert!(!a_text.contains("b00"), "{a_text}");
        let b_text = by_session.get(&pm_new).expect("pm_new notice");
        assert!(
            b_text.contains("1 transition(s) across 1 run(s): b00(->b)"),
            "{b_text}"
        );
        assert!(!b_text.contains("a00"), "{b_text}");
        assert!(a_ids.iter().all(|id| !b_text.contains(id)), "{b_text}");

        drop(db);
        if let Some(dir) = dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn burst_over_64_distinct_runs_delivers_overflow_run_to_owner_pm_without_leak() {
        let (db, project_id, pm_a) = db_with_pm("notice-overflow");
        let dir = db.data_dir().map(std::path::Path::to_path_buf);
        let (pm_old, pm_new) = two_pms(&db, &project_id, pm_a);
        set_pm_work_tasks_flag(&db, true);

        let a_ids: Vec<String> = (0..64).map(|i| format!("a{i:02}")).collect();
        let a_slices: Vec<(&str, Option<&str>)> = a_ids
            .iter()
            .map(|id| (id.as_str(), Some(id.as_str())))
            .collect();
        seed_parent_work_runs(&db, &project_id, &pm_old, "plan-a", &a_slices);
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_new,
            "plan-b",
            &[("b00", Some("b00")), ("b01", Some("b01"))],
        );

        let now = Instant::now();
        let mut coalescer = super::super::wake_coalesce::WakeCoalescer::new(WakeCoalesceConfig {
            window: Duration::from_secs(30),
            ..WakeCoalesceConfig::default()
        });
        for id in &a_ids {
            coalescer.submit(CoalesceRequest {
                project_id: project_id.clone(),
                provenance: CoalesceProvenance::TransitionNotice,
                event: Some(TransitionEvent {
                    run_id: id.clone(),
                    from_state: None,
                    to_state: "b".to_string(),
                    detail: "b".to_string(),
                    observed_at: now,
                    origin: None,
                    request_id: None,
                }),
                user_message_id: None,
                received_at: now,
            });
        }
        coalescer.submit(CoalesceRequest {
            project_id: project_id.clone(),
            provenance: CoalesceProvenance::TransitionNotice,
            event: Some(TransitionEvent {
                run_id: "b00".to_string(),
                from_state: None,
                to_state: "b".to_string(),
                detail: "b".to_string(),
                observed_at: now,
                origin: None,
                request_id: None,
            }),
            user_message_id: None,
            received_at: now,
        });
        let mut wakes = coalescer.flush_all();
        assert_eq!(wakes.len(), 1);
        let wake = wakes.pop().expect("wake");
        assert_eq!(wake.event_count, 65);
        assert_eq!(wake.latest_events.len(), 64);
        assert_eq!(wake.overflow_runs, vec!["b00".to_string()]);
        assert_eq!(wake.run_event_counts.get("b00"), Some(&1));

        let port = RecordingPort::new(pm_new.clone());
        let delivered = deliver_transition_notices(&port, &db, vec![wake]).await;
        assert_eq!(delivered, 2);
        let by_session: BTreeMap<String, String> = port
            .deliveries
            .lock()
            .unwrap()
            .iter()
            .map(|(sid, _, _, text)| (sid.clone(), text.clone()))
            .collect();
        assert_eq!(by_session.len(), 2);
        let a_text = by_session.get(&pm_old).expect("pm_old notice");
        assert!(
            a_text.contains("64 transition(s) across 64 run(s):"),
            "{a_text}"
        );
        assert!(a_text.contains("a00(->b)"), "{a_text}");
        assert!(!a_text.contains("b00"), "{a_text}");
        let b_text = by_session.get(&pm_new).expect("pm_new notice");
        assert!(
            b_text.contains("1 transition(s) across 1 run(s): b00"),
            "{b_text}"
        );
        assert!(a_ids.iter().all(|id| !b_text.contains(id)), "{b_text}");

        drop(db);
        if let Some(dir) = dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn repeated_run_transitions_preserve_exact_per_recipient_count() {
        let (db, project_id, pm_a) = db_with_pm("notice-counts");
        let dir = db.data_dir().map(std::path::Path::to_path_buf);
        let (pm_old, pm_new) = two_pms(&db, &project_id, pm_a);
        set_pm_work_tasks_flag(&db, true);

        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_old,
            "plan-a",
            &[("r-a", Some("r-a")), ("r-a2", Some("r-a2"))],
        );
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_new,
            "plan-b",
            &[("r-b", Some("r-b")), ("r-b2", Some("r-b2"))],
        );

        let now = Instant::now();
        let mut coalescer = super::super::wake_coalesce::WakeCoalescer::new(WakeCoalesceConfig {
            window: Duration::from_secs(30),
            ..WakeCoalesceConfig::default()
        });
        for (run_id, from_state, to_state) in [
            ("r-a", Some("a"), "b"),
            ("r-b", Some("x"), "y"),
            ("r-a", Some("b"), "c"),
        ] {
            coalescer.submit(CoalesceRequest {
                project_id: project_id.clone(),
                provenance: CoalesceProvenance::TransitionNotice,
                event: Some(TransitionEvent {
                    run_id: run_id.to_string(),
                    from_state: from_state.map(str::to_string),
                    to_state: to_state.to_string(),
                    detail: to_state.to_string(),
                    observed_at: now,
                    origin: None,
                    request_id: None,
                }),
                user_message_id: None,
                received_at: now,
            });
        }
        let wakes = coalescer.flush_all();
        assert_eq!(wakes.len(), 1);
        assert_eq!(wakes[0].event_count, 3);
        assert_eq!(wakes[0].run_event_counts.get("r-a"), Some(&2));
        assert_eq!(wakes[0].run_event_counts.get("r-b"), Some(&1));

        let port = RecordingPort::new(pm_new.clone());
        let delivered = deliver_transition_notices(&port, &db, wakes).await;
        assert_eq!(delivered, 2);
        let by_session: BTreeMap<String, String> = port
            .deliveries
            .lock()
            .unwrap()
            .iter()
            .map(|(sid, _, _, text)| (sid.clone(), text.clone()))
            .collect();
        let a_text = by_session.get(&pm_old).expect("pm_old notice");
        assert!(
            a_text.contains("2 transition(s) across 1 run(s): r-a(b->c)"),
            "{a_text}"
        );
        let b_text = by_session.get(&pm_new).expect("pm_new notice");
        assert!(
            b_text.contains("1 transition(s) across 1 run(s): r-b(x->y)"),
            "{b_text}"
        );

        drop(db);
        if let Some(dir) = dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn role_wake_without_data_dir_fails_as_data_dir_unavailable_not_provider_disabled() {
        let dir =
            std::env::temp_dir().join(format!("af-role-wake-no-dir-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        assert!(db.data_dir().is_none());
        let (record, _) = db
            .create_project(&serde_json::json!({
                "name": "no-data-dir",
                "path": dir.to_string_lossy(),
            }))
            .expect("project");
        let (pm_session, _, _) = db
            .ensure_role_session_with_archived(
                "pm",
                Some(&record.id),
                false,
                &serde_json::json!({}),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("pm session");
        let port = RecordingPort::new(pm_session.id);
        let request = RoleWakeRequest {
            target: RoleTarget::Pm(record.id.clone()),
            session_id: None,
            provenance: WakeProvenance::TransitionNotice,
            binding_id: None,
            raw_sha256: None,
            shared_turn: false,
            pm_wake_only_failures: false,
            body: serde_json::json!({ "input": { "text": "wake" } }),
        };
        let err = wake_role(&port, &db, request)
            .await
            .expect_err("wake without data dir must fail closed");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "data_dir_unavailable",
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(port.deliveries.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn poll_live(rt: &OrchestrationRuntime, project_id: &str, live: usize) {
        let now = Instant::now();
        rt.fleet.with_projector(|p| {
            p.register_project(project_id, now);
            p.apply_poll_result(
                project_id,
                ProjectPollResult::Ok(ProjectBoardSnapshot {
                    project_id: project_id.to_string(),
                    live_runs: live,
                    queued_runs: 0,
                    live_run_refs: (0..live)
                        .map(|index| LiveRunRef {
                            run_id: format!("r-{index}"),
                            request_id: None,
                            waiting: WaitingKind::None,
                        })
                        .collect(),
                    exceptions: Vec::new(),
                    run_identities: BTreeMap::new(),
                }),
                now,
            );
        });
    }

    #[tokio::test]
    async fn estop_flag_drives_the_global_hold_gate_in_both_directions() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        let snaps = vec![ProjectCapacitySnapshot::healthy("p1")];
        poll_live(&rt, "p1", 0);
        assert!(admit_pm_slice(&rt, &snaps, "p1", "claude").is_allowed());
        db.set_estop(true).expect("engage");
        sync_global_hold_with_estop(&db, &rt.fleet).await;
        assert_eq!(
            admit_pm_slice(&rt, &snaps, "p1", "claude"),
            AdmissionVerdict::Denied(GateDenyReason::GlobalHoldActive)
        );
        poll_live(&rt, "p1", 0);
        db.set_estop(false).expect("release");
        sync_global_hold_with_estop(&db, &rt.fleet).await;
        assert!(admit_pm_slice(&rt, &snaps, "p1", "claude").is_allowed());
    }

    #[tokio::test]
    async fn released_estop_lifts_the_pause_hold_despite_live_runs_and_degraded_projects() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        let snaps = vec![ProjectCapacitySnapshot::healthy("p1")];
        poll_live(&rt, "p1", 1);
        let now = Instant::now();
        rt.fleet.with_projector(|p| {
            p.register_project("p-not-af", now);
            p.apply_poll_result("p-not-af", ProjectPollResult::TimedOut, now);
        });
        db.set_estop(true).expect("engage");
        sync_global_hold_with_estop(&db, &rt.fleet).await;
        assert_eq!(
            admit_pm_slice(&rt, &snaps, "p1", "claude"),
            AdmissionVerdict::Denied(GateDenyReason::GlobalHoldActive)
        );
        db.set_estop(false).expect("release");
        sync_global_hold_with_estop(&db, &rt.fleet).await;
        assert!(admit_pm_slice(&rt, &snaps, "p1", "claude").is_allowed());
    }

    #[tokio::test]
    async fn re_engaging_estop_before_a_sync_activates_a_newer_hold_generation() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        db.set_estop(true).expect("engage");
        sync_global_hold_with_estop(&db, &rt.fleet).await;
        let first = rt
            .fleet
            .with_projector(|p| p.hold_gate().generation())
            .expect("first hold");
        sync_global_hold_with_estop(&db, &rt.fleet).await;
        assert_eq!(
            rt.fleet.with_projector(|p| p.hold_gate().generation()),
            Some(first)
        );
        db.set_estop(false).expect("release");
        db.set_estop(true).expect("re-engage");
        sync_global_hold_with_estop(&db, &rt.fleet).await;
        let second = rt
            .fleet
            .with_projector(|p| p.hold_gate().generation())
            .expect("second hold");
        assert!(second > first, "{second} must exceed {first}");
    }

    #[test]
    fn stale_release_reading_never_lifts_a_newer_pause_hold() {
        let rt = runtime(false);
        rt.fleet.with_projector(|p| {
            apply_estop_observation(p, true, 5);
            assert_eq!(
                p.hold_gate().mode(),
                Some(HoldMode::Pause { estop_epoch: 5 })
            );
            apply_estop_observation(p, false, 4);
            assert!(p.hold_gate().is_active(), "stale release must be ignored");
            apply_estop_observation(p, false, 5);
            assert!(
                p.hold_gate().is_active(),
                "same-epoch release must be ignored"
            );
            apply_estop_observation(p, false, 6);
            assert!(
                !p.hold_gate().is_active(),
                "newer release lifts the pause hold"
            );
        });
    }

    #[test]
    fn estop_release_keeps_a_cancel_hold_for_its_drain_verified_clear() {
        let rt = runtime(false);
        let snaps = vec![ProjectCapacitySnapshot::healthy("p1")];
        rt.fleet.with_projector(|p| {
            p.activate_global_hold(1, HoldMode::Cancel)
                .expect("cancel hold");
            apply_estop_observation(p, true, 3);
            assert_eq!(p.hold_gate().mode(), Some(HoldMode::Cancel));
            apply_estop_observation(p, false, 4);
            assert_eq!(p.hold_gate().mode(), Some(HoldMode::Cancel));
        });
        assert_eq!(
            admit_pm_slice(&rt, &snaps, "p1", "claude"),
            AdmissionVerdict::Denied(GateDenyReason::GlobalHoldActive)
        );
    }

    #[test]
    fn stale_active_reading_never_re_activates_a_released_hold_and_cancel_clear_reapplies_live_estop()
     {
        let rt = runtime(false);
        rt.fleet.with_projector(|p| {
            apply_estop_observation(p, true, 5);
            assert!(p.hold_gate().is_active());
            apply_estop_observation(p, false, 6);
            assert!(!p.hold_gate().is_active());
            apply_estop_observation(p, true, 5);
            assert!(
                !p.hold_gate().is_active(),
                "stale active=true reading after newer release must never re-activate hold"
            );
            apply_estop_observation(p, true, 6);
            assert!(
                !p.hold_gate().is_active(),
                "same-epoch active=true after release at epoch 6 must be ignored"
            );
            apply_estop_observation(p, true, 7);
            assert_eq!(
                p.hold_gate().mode(),
                Some(HoldMode::Pause { estop_epoch: 7 })
            );
        });

        let cold_rt = runtime(false);
        cold_rt.fleet.with_projector(|p| {
            apply_estop_observation(p, false, 6);
            apply_estop_observation(p, true, 5);
            assert!(
                !p.hold_gate().is_active(),
                "stale active=true after cold release observation must be ignored"
            );
        });

        let cancel_rt = runtime(false);
        let now = Instant::now();
        cancel_rt.fleet.with_projector(|p| {
            p.register_project("p1", now);
            p.activate_global_hold(1, HoldMode::Cancel)
                .expect("cancel hold");
            apply_estop_observation(p, true, 3);
            assert_eq!(p.hold_gate().mode(), Some(HoldMode::Cancel));
            p.mark_project_drained(1, "p1").expect("drain p1");
            p.clear_global_hold(1).expect("clear cancel hold");
            assert!(!p.hold_gate().is_active());
            apply_estop_observation(p, true, 3);
            assert_eq!(
                p.hold_gate().mode(),
                Some(HoldMode::Pause { estop_epoch: 3 }),
                "unchanged active E-STOP must re-apply as Pause after Cancel hold clears"
            );
        });
    }

    #[tokio::test]
    async fn unknown_slice_without_af_run_id_routes_or_suppresses_by_board_origin_and_request_id() {
        let (db, project_id, pm_a) = db_with_pm("notice-unknown-id");
        let dir = db.data_dir().map(std::path::Path::to_path_buf);
        let (pm_old, pm_new) = two_pms(&db, &project_id, pm_a);
        let (pm_arch_rec, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": project_id,
                    "role": "pm",
                    "provider": "claude",
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("arch pm");
        let pm_arch = pm_arch_rec.id;
        set_pm_work_tasks_flag(&db, true);

        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_old,
            "plan-live",
            &[("slice-lost-live", None), ("slice-live-pad", None)],
        );
        seed_parent_work_runs(
            &db,
            &project_id,
            &pm_arch,
            "plan-arch",
            &[("slice-lost-arch", None), ("slice-arch-pad", None)],
        );
        let arch_req_id = db
            .get_pm_work_task("slice-lost-arch")
            .expect("get arch slice")
            .expect("arch slice")
            .slice
            .request_id;
        for sid in ["slice-lost-live", "slice-lost-arch"] {
            db.transition_pm_swarm_slice(
                sid,
                af_desk_db::SliceState::Submitting,
                af_desk_db::SliceState::Unknown,
            )
            .expect("to unknown");
        }
        db.set_session_archived(&pm_arch, true)
            .expect("archive pm_arch");

        let baseline_json = serde_json::json!({
            "schema": "af-board/1",
            "runs": [],
            "requests": [],
            "prs": []
        })
        .to_string();
        let next_json = serde_json::json!({
            "schema": "af-board/1",
            "runs": [
                {
                    "run": "r-lost-live",
                    "origin": "card:slice-lost-live",
                    "desired": "live",
                    "waiting": { "kind": "none" },
                    "card_state": "BLOCKED"
                },
                {
                    "run": "r-lost-arch",
                    "request_id": arch_req_id,
                    "desired": "live",
                    "waiting": { "kind": "none" },
                    "card_state": "FAILED"
                },
                {
                    "run": "r-orphan",
                    "desired": "live",
                    "waiting": { "kind": "none" },
                    "card_state": "CONFLICT"
                }
            ],
            "requests": [],
            "prs": []
        })
        .to_string();
        let baseline = parse_project_board(&project_id, &baseline_json).expect("baseline");
        let next = parse_project_board(&project_id, &next_json).expect("next");
        let now = Instant::now();
        let mut detector = TransitionDetector::default();
        assert!(detector.observe(&baseline, now).is_empty());
        let requests = detector.observe(&next, now);
        let mut coalescer = super::super::wake_coalesce::WakeCoalescer::new(WakeCoalesceConfig {
            window: Duration::from_secs(30),
            ..WakeCoalesceConfig::default()
        });
        for req in requests {
            coalescer.submit(req);
        }
        let wakes = coalescer.flush_all();
        let port = RecordingPort::new(pm_new.clone());
        let delivered = deliver_transition_notices(&port, &db, wakes).await;
        assert_eq!(delivered, 2);
        let by_session: BTreeMap<String, String> = port
            .deliveries
            .lock()
            .unwrap()
            .iter()
            .map(|(sid, _, _, text)| (sid.clone(), text.clone()))
            .collect();
        let old_text = by_session.get(&pm_old).expect("pm_old notice");
        assert!(old_text.contains("r-lost-live"), "{old_text}");
        assert!(
            !old_text.contains("r-lost-arch") && !old_text.contains("r-orphan"),
            "{old_text}"
        );
        let new_text = by_session.get(&pm_new).expect("pm_new notice");
        assert!(new_text.contains("r-orphan"), "{new_text}");
        assert!(
            !new_text.contains("r-lost-live") && !new_text.contains("r-lost-arch"),
            "{new_text}"
        );

        drop(db);
        if let Some(dir) = dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn fleet_db_sync_skips_idle_ticks_and_preserves_idle_millis() {
        use std::sync::atomic::{AtomicU64, Ordering};

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        let mut state = FleetDbSyncState::default();
        let selects = Arc::new(AtomicU64::new(0));
        db.handle()
            .set_select_counter(Some(Arc::clone(&selects)))
            .expect("set select counter");

        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        let after_initial = selects.load(Ordering::Relaxed);
        assert!(after_initial > 0, "initial sync must query DB");
        assert!(state.last_db_token.is_some());

        tokio::time::sleep(Duration::from_millis(30)).await;
        let idle_before = db.idle_millis();
        assert!(idle_before >= 20, "idle_before={idle_before}");
        for _ in 0..5 {
            assert!(!sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        }
        let after_idle = selects.load(Ordering::Relaxed);
        let idle_after = db.idle_millis();

        assert_eq!(after_idle, after_initial);
        assert!(
            idle_after >= idle_before,
            "idle_before={idle_before} idle_after={idle_after}"
        );

        db.handle().set_select_counter(None).expect("clear counter");
    }

    #[tokio::test]
    async fn fleet_db_sync_detects_estop_and_project_changes_immediately() {
        let dir = std::env::temp_dir().join(format!("af-fleet-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        let mut state = FleetDbSyncState::default();

        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(!rt.fleet.with_projector(|p| p.hold_gate().is_active()));
        assert!(rt.fleet.with_projector(|p| p.projects().is_empty()));

        db.set_estop(true).expect("engage estop");
        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(rt.fleet.with_projector(|p| p.hold_gate().is_active()));

        let (project, _) = db
            .create_project(&serde_json::json!({
                "name": "sync-proj",
                "path": dir.to_string_lossy(),
            }))
            .expect("create project");
        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(
            rt.fleet
                .with_projector(|p| p.projects().contains_key(&project.id))
        );

        db.set_estop(false).expect("release estop");
        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(!rt.fleet.with_projector(|p| p.hold_gate().is_active()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn fleet_db_sync_waits_for_writer_lock_and_applies_estop() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        let mut state = FleetDbSyncState::default();

        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(state.last_db_token.is_some());

        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let db_writer = Arc::clone(&db);
        let writer = std::thread::spawn(move || {
            let guard = db_writer.handle().lock_raw().expect("lock raw");
            locked_tx.send(()).expect("signal locked");
            release_rx.recv().expect("wait release");
            guard
                .execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', 'true', 1) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    [],
                )
                .expect("write estop");
            guard
                .execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '1', 1) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    [],
                )
                .expect("write estop_epoch");
        });

        locked_rx.recv().expect("writer holds lock");
        let db_sync = Arc::clone(&db);
        let fleet_sync = rt.fleet.clone();
        let sync_task = tokio::spawn(async move {
            let synced = sync_fleet_db_if_changed(&db_sync, &fleet_sync, &mut state).await;
            (synced, state.last_db_token)
        });

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !sync_task.is_finished(),
            "sync must wait instead of skipping on WouldBlock"
        );
        release_tx.send(()).expect("release lock");
        writer.join().expect("writer thread");

        let (synced, next_token) = sync_task.await.expect("sync task");
        assert!(synced);
        assert!(next_token.is_none());
        assert!(rt.fleet.with_projector(|p| p.hold_gate().is_active()));
    }

    #[tokio::test]
    async fn fleet_db_sync_detects_external_connection_data_version_change() {
        let dir = std::env::temp_dir().join(format!("af-fleet-ext-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db_path = dir.join("agentflow.db");
        let db = Arc::new(
            DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        let mut state = FleetDbSyncState::default();

        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(!rt.fleet.with_projector(|p| p.hold_gate().is_active()));
        let token_before = state.last_db_token.expect("token before");

        let ext = af_desk_db::rusqlite::Connection::open(&db_path).expect("ext conn");
        ext.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', 'true', 1) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            [],
        )
        .expect("ext estop");
        ext.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '1', 1) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            [],
        )
        .expect("ext epoch");
        drop(ext);

        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(rt.fleet.with_projector(|p| p.hold_gate().is_active()));
        assert_ne!(state.last_db_token, Some(token_before));

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn fleet_db_sync_reapplies_pause_after_pause_cancel_clear_without_db_write() {
        let dir = std::env::temp_dir().join(format!("af-fleet-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let (project, _) = db
            .create_project(&serde_json::json!({
                "name": "cancel-proj",
                "path": dir.to_string_lossy(),
            }))
            .expect("create project");
        let rt = runtime(false);
        let mut state = FleetDbSyncState::default();
        db.set_estop(true).expect("engage estop");

        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        let pause_mode = rt.fleet.with_projector(|p| p.hold_gate().mode());
        assert!(matches!(pause_mode, Some(HoldMode::Pause { .. })));
        assert_eq!(state.last_hold_mode, pause_mode);
        let token = state.last_db_token.expect("token");

        let next_gen = rt
            .fleet
            .with_projector(|p| p.hold_gate().last_generation())
            .saturating_add(1);
        rt.fleet.with_projector(|p| {
            p.activate_global_hold(next_gen, HoldMode::Cancel)
                .expect("cancel hold");
        });
        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert_eq!(
            rt.fleet.with_projector(|p| p.hold_gate().mode()),
            Some(HoldMode::Cancel)
        );
        assert_eq!(state.last_hold_mode, Some(HoldMode::Cancel));
        assert_eq!(state.last_db_token, Some(token));

        rt.fleet.with_projector(|p| {
            p.mark_project_drained(next_gen, &project.id)
                .expect("drain");
            p.clear_global_hold(next_gen).expect("clear cancel hold");
        });
        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert_eq!(
            rt.fleet.with_projector(|p| p.hold_gate().mode()),
            pause_mode
        );
        assert_eq!(state.last_hold_mode, pause_mode);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn fleet_db_sync_detects_out_of_band_project_registration_drift() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = runtime(false);
        let mut state = FleetDbSyncState::default();

        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(rt.fleet.with_projector(|p| p.projects().is_empty()));
        assert!(state.last_db_token.is_some());

        rt.fleet
            .with_projector(|p| p.register_project("ghost", Instant::now()));
        assert!(sync_fleet_db_if_changed(&db, &rt.fleet, &mut state).await);
        assert!(rt.fleet.with_projector(|p| p.projects().is_empty()));
    }
}
