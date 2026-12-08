use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_factory_core::WaitingKind;
use tokio::sync::watch;

use super::fair_limits::{
    AdmissionDecision, AdmittedSlice, AttachDecision, FairLimitsConfig, GateDenyReason,
    ProjectCapacitySnapshot, SharedFairScheduler,
};
use super::fleet_projector::{
    FleetProjectorConfig, FleetTriagePage, ProjectBoardSnapshot, ProjectExceptionItem,
    ProjectFetchError, ProjectSnapshotFetcher, SharedFleetProjector, TriageCategory,
    TriageCursorError, TriagePageRequest, truncate_utf8_with_ellipsis,
};
use super::wake_coalesce::{SharedWakeCoalescer, WakeCoalesceConfig};
use crate::factory::af_port::parse_board_snapshot;
use crate::factory::ports::{BoardRunDesired, BoardSnapshot};
use crate::features::af_cli::cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};
use crate::routes_batch1::run_db;

const FLEET_POLL_TICK: Duration = Duration::from_secs(1);
const EXCEPTION_SUMMARY_MAX_BYTES: usize = 120;

/// Process-wide orchestration handles shared by session runners, PM tools, and the fleet poll loop.
#[derive(Debug, Clone)]
pub struct OrchestrationRuntime {
    /// Class B global fair scheduler (passthrough under `AFDESK_B_OFF=1`).
    pub fair: SharedFairScheduler,
    /// Class B per-project wake coalescer (passthrough under `AFDESK_B_OFF=1`).
    pub coalescer: SharedWakeCoalescer,
    /// Class A fleet projector that also owns the global hold gate.
    pub fleet: SharedFleetProjector,
}

impl OrchestrationRuntime {
    /// Builds the runtime from explicit component configurations.
    pub fn new(
        fair: FairLimitsConfig,
        coalesce: WakeCoalesceConfig,
        fleet: FleetProjectorConfig,
    ) -> Self {
        Self {
            fair: SharedFairScheduler::new(fair),
            coalescer: SharedWakeCoalescer::new(coalesce),
            fleet: SharedFleetProjector::new(fleet),
        }
    }

    /// Builds the runtime reading `AFDESK_B_OFF` from the process environment.
    pub fn from_env() -> Self {
        Self::new(
            FairLimitsConfig::from_env(),
            WakeCoalesceConfig::from_env(),
            FleetProjectorConfig::default(),
        )
    }
}

impl Default for OrchestrationRuntime {
    fn default() -> Self {
        Self::from_env()
    }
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

/// Selects and reserves the next queued slice fleet-wide: Class A hold gate first, then fair scheduling (passthrough when Class B is off).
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

/// Returns one exception-first fleet triage page bounded to the projector byte and row budgets.
pub fn home_triage_page(
    rt: &OrchestrationRuntime,
    request: &TriagePageRequest,
) -> Result<FleetTriagePage, TriageCursorError> {
    rt.fleet.with_projector(|p| p.triage_page(request))
}

/// Returns the constant-size fleet counter line for the Home `[Turn Context]`, or `None` when no project is tracked.
pub fn home_counter_line(rt: &OrchestrationRuntime) -> Option<String> {
    rt.fleet
        .with_projector(|p| (!p.projects().is_empty()).then(|| p.format_home_counter_line()))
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

/// Projects one parsed `af-board/1` board into the fleet projector snapshot shape.
pub fn project_snapshot_from_board(
    project_id: &str,
    board: &BoardSnapshot,
) -> ProjectBoardSnapshot {
    let live_runs = board
        .runs
        .iter()
        .filter(|run| run.desired == BoardRunDesired::Live)
        .count();
    let queued_runs = board
        .requests
        .iter()
        .filter(|req| req.state == "queued")
        .count();
    let mut exceptions = Vec::new();
    for run in &board.runs {
        let run_id = run.run.0.as_str();
        if run.is_unfinished() && run.waiting == WaitingKind::Human {
            exceptions.push(exception(
                TriageCategory::NeedsYou,
                run_id,
                &format!("{} waiting on human", run.card_state),
            ));
        } else if run.card_state.eq_ignore_ascii_case("conflict") {
            exceptions.push(exception(
                TriageCategory::Conflict,
                run_id,
                "merge conflict",
            ));
        } else if run.card_state.eq_ignore_ascii_case("failed")
            || run.card_state.eq_ignore_ascii_case("blocked")
        {
            exceptions.push(exception(
                TriageCategory::Blocked,
                run_id,
                &format!("card {}", run.card_state.to_ascii_lowercase()),
            ));
        }
        if run.is_done() && board.pr_for_run(&run.run).is_some_and(|pr| !pr.merged) {
            exceptions.push(exception(
                TriageCategory::ReadyToMerge,
                run_id,
                "done with open pull request",
            ));
        }
    }
    for req in &board.requests {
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
        live_runs,
        queued_runs,
        exceptions,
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

async fn sync_registered_projects(db: &Arc<DeskDb>, fleet: &SharedFleetProjector) {
    let Ok(projects) = run_db(db, |d| d.list_projects(false)).await else {
        return;
    };
    let now = Instant::now();
    fleet.with_projector(|projector| {
        let active: std::collections::BTreeSet<&str> =
            projects.iter().map(|p| p.id.as_str()).collect();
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
}

/// Starts the fleet poll loop: registers active projects, polls due ones through `af`, and stops on shutdown.
pub fn spawn_fleet_poll_loop(
    db: Arc<DeskDb>,
    home_dir: PathBuf,
    runtime: &OrchestrationRuntime,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let fleet = runtime.fleet.clone();
    let timeout = fleet.with_projector(|p| p.config().project_timeout);
    let fetcher = AfBoardFetcher::new(Arc::clone(&db), home_dir, timeout);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(FLEET_POLL_TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    sync_registered_projects(&db, &fleet).await;
                    tokio::select! {
                        _ = fleet.poll_due_projects(&fetcher, Instant::now()) => {}
                        changed = shutdown_rx.changed() => {
                            if changed.is_err() || *shutdown_rx.borrow() {
                                break;
                            }
                        }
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
        assert!(parse_project_board("p1", "not json").is_err());
    }

    #[test]
    fn parser_reports_idle_board_as_inactive() {
        let idle = r#"{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}"#;
        let snap = parse_project_board("p1", idle).expect("snapshot");
        assert!(!snap.is_active());
    }

    fn runtime(class_b_off: bool) -> OrchestrationRuntime {
        OrchestrationRuntime::new(
            FairLimitsConfig::default().with_class_b_off(class_b_off),
            WakeCoalesceConfig::default().with_class_b_off(class_b_off),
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
                .with_projector(|p| p.activate_global_hold(1))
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
}
