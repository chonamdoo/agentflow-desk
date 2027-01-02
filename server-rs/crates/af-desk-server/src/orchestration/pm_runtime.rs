use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::{
    DbError, DeskDb, NewPmSwarmSlice, NewPmWorkTask, PmSwarmSlice, PmWorkPlanInput, SliceMode,
    SliceProvenance, SliceState, plan_slice_request_id, slice_attempt_for_plan, slice_ref_for_plan,
};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use super::fair_limits::{
    GateDenyReason, LiveRunSlot, ProjectCapacitySnapshot, ProjectHealth, QueuedAdmission,
    StartPermit, WaitingKind,
};
use super::fleet_projector::{ProjectBoardSnapshot, ProjectSnapshotFetcher, ProjectSyncHealth};
use super::fleet_runtime::{
    AdmissionVerdict, AfBoardFetcher, OrchestrationRuntime, admit_pm_slice, reserve_pm_start,
};
#[cfg(test)]
use super::pm_mcp::SharedReadBudget;
use super::pm_mcp::{
    PmAdmission, PmAdmissionVerdict, PmDigestQuery, PmMcpBackend, PmMcpHandle, PmMcpTurn,
    PmMessage, PmMessageReceipt, PmMessageTarget, PmPlanCheck, PmPlanSlice, PmSliceVerdict,
    PmStartRun, PmStartedRun, PmStatusQuery, PmStatusRow, PmToolError, WORKER_DIGEST_LABEL,
    start_pm_mcp_server,
};
use super::pm_spec;
use super::pm_work_block::{
    PlanWarnings, ReviewUnavailableDiagnosis, provider_block_to_work_block,
    read_review_unavailable_by_seq,
};
use super::pm_work_plan::{
    PmWorkFields, check_dependencies, check_task_count, new_work_task, stored_slice_json,
};
use super::pm_work_view::{RunEvidence, RunFacts, RunStatus};
use super::pm_workflow::{self, PlanComposition};
use super::role_wake::{RoleTarget, SessionInboxHost, TurnWake};
use super::run_start::run_start_commits;
use super::scope_runtime::{
    active_leases_from_slices_excluding_runs, compute_project_scope_status_for_board,
    live_dirty_leases, plan_slices_scope_check_for_project_at_oid, scan_run_changes,
};
use crate::af_exec::AfInvokeError;
use crate::event_hub::Batch4State;
use crate::features::af_cli::attach_plan::{
    BoardCard, BoardProject, BoardRun, BoardSnapshot, parse_all_board_snapshot,
};
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, WorkerAutonomyPreset, apply_af_start_worker_pin, build_af_op_argv,
    desk_host_id, invoke_af_with_options, is_canonical_uuid, resolve_af_project_cwd,
    resolve_project_autonomy_for_af_start, start_provider_from_argv, with_exec_args, with_host_arg,
    worker_pin_from_start_body,
};
use crate::features::af_cli::compositions::find_project;
use crate::features::af_cli::delegation::{parse_af_start_output, run_done_event_digest};
use crate::features::af_cli::grade_d_model_preset::is_class_b_off;
use crate::features::af_cli::worker_autonomy::{
    preset_to_autonomy_level, worker_preset_for_autonomy,
};
use crate::http_primitives::run_db;
use crate::providers::PmSwarmMcpAttachment;
use crate::readonly_brief_mcp::BoxBackendFuture;
use crate::session_runner::PmTurnHandle;
use crate::session_state::SessionRuntimeState;
use crate::swarm_scope_core::{
    CandidateSliceScope, DEFAULT_STERILE_GIT_TIMEOUT, resolve_git_common_dir_with_timeout,
    resolve_head_oid_with_timeout,
};
pub use crate::turn_wake::GLOBAL_ROLE_PROJECT;
pub use crate::turn_wake::{RoleScopeExec, role_scope_exec_args};

const UNATTRIBUTED_PROVIDER: &str = "unattributed";
const MAX_DIGEST_PATH_LINES: usize = 40;
const DIGEST_EVENT_BUDGET: Duration = Duration::from_secs(3);

fn dispatch_error_json(err: &PmToolError) -> serde_json::Value {
    let mut obj = json!({ "code": err.code, "message": err.message });
    if let Some(missing) = err.missing.as_deref() {
        obj["missing"] = json!(missing);
    }
    obj
}

fn db_error(err: DbError) -> PmToolError {
    match &err {
        DbError::NotFound { code, message }
        | DbError::Conflict { code, message }
        | DbError::Forbidden { code, message } => PmToolError::new(*code, message.clone()),
        _ => PmToolError::new("db_error", err.to_string()),
    }
}

fn enum_text<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}

fn health_text(health: ProjectSyncHealth) -> &'static str {
    match health {
        ProjectSyncHealth::Healthy => "healthy",
        ProjectSyncHealth::Stale => "stale",
        ProjectSyncHealth::LockStuck => "lock_stuck",
    }
}

fn capacity_health(health: ProjectSyncHealth) -> ProjectHealth {
    match health {
        ProjectSyncHealth::Healthy => ProjectHealth::Healthy,
        ProjectSyncHealth::Stale => ProjectHealth::Stale,
        ProjectSyncHealth::LockStuck => ProjectHealth::LockStuck,
    }
}

/// Maps run id to provider for a project's submitted slices that already hold a run id.
pub fn submitted_slice_runs(slices: &[PmSwarmSlice]) -> BTreeMap<String, String> {
    slices
        .iter()
        .filter(|slice| slice.state == SliceState::Submitted)
        .filter_map(|slice| {
            slice
                .af_run_id
                .clone()
                .map(|run_id| (run_id, slice.pinned_provider.clone()))
        })
        .collect()
}

fn capacity_waiting(kind: af_factory_core::WaitingKind) -> WaitingKind {
    match kind {
        af_factory_core::WaitingKind::None => WaitingKind::None,
        af_factory_core::WaitingKind::Controller => WaitingKind::Controller,
        af_factory_core::WaitingKind::Human => WaitingKind::Human,
        af_factory_core::WaitingKind::ProviderBackoff => WaitingKind::ProviderBackoff,
        af_factory_core::WaitingKind::Ci => WaitingKind::Ci,
    }
}

fn fleet_capacity_snapshots(
    rt: &OrchestrationRuntime,
    submitted: &BTreeMap<String, BTreeMap<String, String>>,
) -> Vec<ProjectCapacitySnapshot> {
    rt.fleet.with_projector(|projector| {
        projector
            .projects()
            .values()
            .map(|state| {
                let providers = submitted.get(&state.project_id);
                let mut snapshot = ProjectCapacitySnapshot::healthy(state.project_id.clone());
                snapshot.health = capacity_health(state.health);
                snapshot.live_runs = state
                    .snapshot
                    .iter()
                    .flat_map(|board| board.live_run_refs.iter())
                    .map(|run| {
                        let waiting = capacity_waiting(run.waiting);
                        LiveRunSlot {
                            run_id: run.run_id.clone(),
                            request_id: run.request_id.clone(),
                            provider: providers
                                .and_then(|runs| runs.get(&run.run_id))
                                .cloned()
                                .unwrap_or_else(|| UNATTRIBUTED_PROVIDER.to_string()),
                            attached: waiting.occupies_capacity(),
                            waiting,
                        }
                    })
                    .collect();
                snapshot
            })
            .collect()
    })
}

/// Derives capacity snapshots for every tracked project, attributing each live run to the provider of the submitted slice with the same run id and leaving every other live run `unattributed`.
pub fn capacity_snapshots_from_fleet(
    rt: &OrchestrationRuntime,
    submitted: &BTreeMap<String, BTreeMap<String, String>>,
) -> Vec<ProjectCapacitySnapshot> {
    let mut snapshots = fleet_capacity_snapshots(rt, submitted);
    rt.fair
        .with_scheduler(|scheduler| scheduler.fill_host_live_children(&mut snapshots));
    snapshots
}

fn is_host_wide_full(verdict: &AdmissionVerdict) -> bool {
    matches!(
        verdict,
        AdmissionVerdict::Denied(
            GateDenyReason::GlobalCapacityFull { .. } | GateDenyReason::ProviderCapacityFull { .. }
        )
    )
}

async fn release_ended_starts(
    rt: &OrchestrationRuntime,
    fetcher: &impl ProjectSnapshotFetcher,
    timeout: Duration,
) -> bool {
    let starts = rt
        .fair
        .with_scheduler(|scheduler| scheduler.settled_starts());
    let projects: BTreeSet<&str> = starts.iter().map(|s| s.project_id.as_str()).collect();
    let boards: BTreeMap<&str, ProjectBoardSnapshot> =
        futures_util::future::join_all(projects.into_iter().map(|project_id| async move {
            let read = fetcher.fetch_project_snapshot(project_id.to_string());
            let board = tokio::time::timeout(timeout, read).await.ok()?.ok()?;
            Some((project_id, board))
        }))
        .await
        .into_iter()
        .flatten()
        .collect();
    let mut released = false;
    for start in &starts {
        let is_live = boards.get(start.project_id.as_str()).is_some_and(|board| {
            board.live_run_refs.iter().any(|run| {
                start.is_run(&run.run_id, run.request_id.as_deref())
                    && capacity_waiting(run.waiting).occupies_capacity()
            })
        });
        if !is_live {
            released |= rt.fair.with_scheduler(|scheduler| {
                scheduler.release_ended_start(&start.project_id, &start.request_id)
            });
        }
    }
    released
}

async fn resolve_tracked_slice_runs_with_fallback<E, BatchFut, PerProjectFut>(
    tracked: Vec<String>,
    fetch_batch: impl FnOnce(Vec<String>) -> BatchFut,
    mut fetch_project: impl FnMut(String) -> PerProjectFut,
) -> BTreeMap<String, BTreeMap<String, String>>
where
    BatchFut: std::future::Future<Output = Result<BTreeMap<String, BTreeMap<String, String>>, E>>,
    PerProjectFut: std::future::Future<Output = Result<Vec<PmSwarmSlice>, E>>,
{
    if tracked.is_empty() {
        return BTreeMap::new();
    }
    if let Ok(submitted) = fetch_batch(tracked.clone()).await {
        return submitted;
    }
    let mut submitted = BTreeMap::new();
    for project_id in tracked {
        if let Ok(slices) = fetch_project(project_id.clone()).await {
            submitted.insert(project_id, submitted_slice_runs(&slices));
        }
    }
    submitted
}

async fn tracked_slice_runs(
    rt: &OrchestrationRuntime,
    db: &Arc<DeskDb>,
    project_id: &str,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let tracked: Vec<String> = rt.fleet.with_projector(|projector| {
        if project_id != WORK_SESSION_POOL {
            projector.register_project(project_id.to_string(), Instant::now());
        }
        projector.projects().keys().cloned().collect()
    });
    resolve_tracked_slice_runs_with_fallback(
        tracked,
        |project_ids| run_db(db, move |db| db.list_submitted_pm_slice_runs(&project_ids)),
        |lookup| run_db(db, move |db| db.list_pm_swarm_slices(&lookup)),
    )
    .await
}

async fn reserve_host_slot(
    rt: &OrchestrationRuntime,
    db: &Arc<DeskDb>,
    project_id: &str,
    start: &QueuedAdmission,
) -> Result<(AdmissionVerdict, Option<StartPermit>), DbError> {
    let submitted = tracked_slice_runs(rt, db, project_id).await;
    let _gate = rt.work_slot_gate.lock().await;
    let sessions = run_db(db, DeskDb::active_pm_work_sessions).await?;
    Ok(reserve_pm_start(rt, project_id, start, || {
        let mut snapshots = fleet_capacity_snapshots(rt, &submitted);
        snapshots.push(work_session_snapshot(sessions));
        snapshots
    }))
}

async fn admit_slice_start(
    rt: &OrchestrationRuntime,
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_id: &str,
    start: &QueuedAdmission,
) -> Result<(AdmissionVerdict, Option<StartPermit>), DbError> {
    let first = reserve_host_slot(rt, db, project_id, start).await?;
    if !is_host_wide_full(&first.0) {
        return Ok(first);
    }
    let timeout = rt.fleet.with_projector(|p| p.config().project_timeout);
    let fetcher = AfBoardFetcher::new(Arc::clone(db), data_dir.to_path_buf(), timeout);
    if !release_ended_starts(rt, &fetcher, timeout).await {
        return Ok(first);
    }
    reserve_host_slot(rt, db, project_id, start).await
}

fn work_count_unknown(err: &DbError) -> PmAdmissionVerdict {
    PmAdmissionVerdict::Deferred {
        reason: format!("work session count is unknown: {err}"),
    }
}

pub struct WorkSessionSlot {
    gate: Arc<tokio::sync::Mutex<()>>,
    permit: Option<StartPermit>,
}

impl WorkSessionSlot {
    pub async fn release(self) {
        let _gate = self.gate.lock().await;
        drop(self.permit);
    }
}

pub async fn admit_work_session_for(
    db: &Arc<DeskDb>,
    state: &Arc<SessionRuntimeState>,
    data_dir: &Path,
    slice: &PmSwarmSlice,
) -> Option<WorkSessionSlot> {
    let rt = state.orchestration();
    let slice_id = slice.slice_id.clone();
    let current = run_db(db, move |db| db.pm_work_session_provider(&slice_id))
        .await
        .ok()?;
    let start = QueuedAdmission {
        request_id: slice.slice_id.clone(),
        provider: current.unwrap_or_else(|| slice.pinned_provider.clone()),
    };
    let (verdict, permit) = admit_slice_start(rt, db, data_dir, WORK_SESSION_POOL, &start)
        .await
        .ok()?;
    verdict.is_allowed().then(|| WorkSessionSlot {
        gate: Arc::clone(&rt.work_slot_gate),
        permit,
    })
}

/// Slot of a PM slice whose queued `af start` is being called again.
pub struct QueuedSliceSlot {
    rt: OrchestrationRuntime,
    project_id: String,
    request_id: String,
    _permit: Option<StartPermit>,
}

impl QueuedSliceSlot {
    pub fn link(&self, af_request_id: &str) {
        self.rt.fair.with_scheduler(|scheduler| {
            scheduler.close_start_call(&self.project_id, &self.request_id);
            scheduler.open_start_call(&self.project_id, &self.request_id, af_request_id);
        });
    }

    /// Records that the call of `af start` returned, whatever its answer was.
    pub fn close_call(&self) {
        self.rt.fair.with_scheduler(|scheduler| {
            scheduler.close_start_call(&self.project_id, &self.request_id);
        });
    }

    /// Keeps the slot after the start ended, until the board shows its run or shows that no such run is live.
    pub fn settle(&self, run_id: Option<&str>) {
        self.rt.fair.with_scheduler(|scheduler| {
            scheduler.settle_start(&self.project_id, &self.request_id, run_id);
        });
    }
}

/// Admits a queued PM slice under the same caps as its first start; `None` means that it has to wait for a slot.
pub async fn admit_queued_slice(
    rt: &OrchestrationRuntime,
    db: &Arc<DeskDb>,
    data_dir: &Path,
    slice: &PmSwarmSlice,
) -> Option<QueuedSliceSlot> {
    let start = QueuedAdmission {
        request_id: slice.request_id.clone(),
        provider: slice.pinned_provider.clone(),
    };
    let (verdict, permit) = admit_slice_start(rt, db, data_dir, &slice.project_id, &start)
        .await
        .ok()?;
    if !verdict.is_allowed() {
        return None;
    }
    rt.fair.with_scheduler(|scheduler| {
        scheduler.open_start_call(
            &slice.project_id,
            &slice.request_id,
            af_request_id_for_slice(slice),
        );
    });
    Some(QueuedSliceSlot {
        rt: rt.clone(),
        project_id: slice.project_id.clone(),
        request_id: start.request_id,
        _permit: permit,
    })
}

async fn stored_planned_slice(
    db: &Arc<DeskDb>,
    slice: &PmSwarmSlice,
) -> Result<PmPlanSlice, PmToolError> {
    let invalid = || PmToolError::new("invalid_plan", "Stored plan does not match the slice");
    let plan_id = slice.plan_id.clone().ok_or_else(invalid)?;
    let lookup = plan_id.clone();
    let plan = run_db(db, move |db| db.get_pm_plan(&lookup))
        .await
        .map_err(db_error)?
        .filter(|plan| {
            plan.project_id == slice.project_id
                && Some(plan.plan_sha.as_str()) == slice.plan_sha.as_deref()
        })
        .ok_or_else(invalid)?;
    let body: StoredPlanBody = serde_json::from_str(&plan.body_json).map_err(|_| invalid())?;
    body.slices
        .into_iter()
        .find(|planned| {
            slice_ref_for_plan(&plan_id, &slice.request_id) == Some(planned.slice_ref.as_str())
        })
        .ok_or_else(invalid)
}

async fn confirm_composition(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_id: &str,
    composition: Option<&PlanComposition>,
    worker_provider: &str,
) -> Result<(), PmToolError> {
    let project = find_project(db, data_dir, project_id)
        .await
        .map_err(db_error)?;
    let Some(composition) = composition else {
        return pm_workflow::check_default(data_dir, &project).await;
    };
    pm_workflow::confirm_unchanged(data_dir, &project, composition, worker_provider).await
}

pub async fn confirm_slice_workflow(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    slice: &PmSwarmSlice,
) -> Result<Option<PlanComposition>, PmToolError> {
    if slice.plan_id.is_none() {
        let project = find_project(db, data_dir, &slice.project_id)
            .await
            .map_err(db_error)?;
        pm_workflow::check_team_pin(&project.1)?;
        return Ok(None);
    }
    let planned = stored_planned_slice(db, slice).await?.composition;
    confirm_composition(
        db,
        data_dir,
        &slice.project_id,
        planned.as_ref(),
        &slice.pinned_provider,
    )
    .await?;
    Ok(planned)
}

fn deny_reason_text(reason: &GateDenyReason) -> String {
    match reason {
        GateDenyReason::GlobalHoldActive => "global hold is active".to_string(),
        GateDenyReason::NoQueuedWork => "no queued work".to_string(),
        GateDenyReason::AllQueuedReserved => "every queued slice is already reserved".to_string(),
        GateDenyReason::UnknownProject => "project is not tracked by the fleet yet".to_string(),
        GateDenyReason::ProjectDegraded => "project board snapshot is degraded".to_string(),
        GateDenyReason::GlobalCapacityFull { used, cap } => {
            format!("global live run capacity is full ({used}/{cap})")
        }
        GateDenyReason::ProviderCapacityFull {
            provider,
            used,
            cap,
        } => format!("{provider} capacity is full ({used}/{cap})"),
        GateDenyReason::ProjectCapacityFull => "project live run capacity is full".to_string(),
    }
}

const WORK_SESSION_POOL: &str = "desk_work_sessions";

fn work_session_snapshot(sessions: Vec<(String, String)>) -> ProjectCapacitySnapshot {
    let mut snapshot = ProjectCapacitySnapshot::healthy(WORK_SESSION_POOL);
    snapshot.project_cap_override = Some(0);
    snapshot.live_runs = sessions
        .into_iter()
        .map(|(session_id, provider)| LiveRunSlot {
            run_id: session_id,
            request_id: None,
            provider,
            attached: true,
            waiting: WaitingKind::None,
        })
        .collect();
    snapshot
}

/// Maps a fleet admission verdict onto the `afdesk_pm` admission contract.
pub fn admission_to_pm(verdict: AdmissionVerdict) -> PmAdmissionVerdict {
    match verdict {
        AdmissionVerdict::Allowed => PmAdmissionVerdict::Admitted,
        AdmissionVerdict::Denied(GateDenyReason::GlobalHoldActive) => {
            PmAdmissionVerdict::Rejected {
                code: "global_hold_active".to_string(),
                message: deny_reason_text(&GateDenyReason::GlobalHoldActive),
            }
        }
        AdmissionVerdict::Denied(reason) => PmAdmissionVerdict::Deferred {
            reason: deny_reason_text(&reason),
        },
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredPlanBody {
    base_oid: String,
    slices: Vec<PmPlanSlice>,
}

impl StoredPlanBody {
    fn has_work_fields(&self) -> bool {
        self.slices
            .iter()
            .any(|slice| slice.work != PmWorkFields::default())
    }
}

async fn add_plan_warnings(
    warnings: &PlanWarnings<'_>,
    detail: &mut serde_json::Value,
    body: &StoredPlanBody,
) {
    if detail["state"] == "proposed" {
        detail["warnings"] = json!(warnings.read(&check_providers(&body.slices)).await);
    }
}

pub(super) fn check_providers(slices: &[PmPlanSlice]) -> Vec<String> {
    slices
        .iter()
        .filter(|slice| slice.work.uses_checks())
        .map(|slice| slice.provider.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

enum SliceBoardMatch<'a> {
    ConfirmedRun {
        run_id: String,
        run: Option<&'a BoardRun>,
        card: Option<&'a BoardCard>,
    },
    QueuedRequest,
    Cancelled,
    ConfirmedAbsent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RetrySliceClass {
    Preserved,
    UnknownInFlight,
    Cancelled,
    RetryableFailed,
}

fn af_request_id_for_slice(slice: &PmSwarmSlice) -> &str {
    if is_canonical_uuid(&slice.request_id) {
        &slice.request_id
    } else {
        &slice.slice_id
    }
}

pub(crate) fn discard_slice_spec(data_dir: &Path, slice: &PmSwarmSlice) {
    pm_spec::discard_spec(data_dir, af_request_id_for_slice(slice));
}

fn find_board_evidence_for_slice<'a>(
    board: &'a BoardSnapshot,
    project_id: &str,
    slice: &PmSwarmSlice,
) -> SliceBoardMatch<'a> {
    let Some(project) = board.projects.iter().find(|p| p.id == project_id) else {
        return match slice.af_run_id.as_deref() {
            Some(run_id) => SliceBoardMatch::ConfirmedRun {
                run_id: run_id.to_string(),
                run: None,
                card: None,
            },
            None => SliceBoardMatch::ConfirmedAbsent,
        };
    };
    let origin = format!("card:{}", slice.slice_id);
    if let Some(run_id) = slice.af_run_id.as_deref() {
        let run = project.runs.iter().find(|r| r.run == run_id);
        let card = project
            .cards
            .iter()
            .find(|c| c.run.as_deref() == Some(run_id) || c.origin.as_deref() == Some(&origin));
        return SliceBoardMatch::ConfirmedRun {
            run_id: run_id.to_string(),
            run,
            card,
        };
    }
    let req_id = af_request_id_for_slice(slice);
    if let Some(run) = project
        .runs
        .iter()
        .find(|r| r.origin.as_deref() == Some(&origin))
    {
        let card = project
            .cards
            .iter()
            .find(|c| c.run.as_deref() == Some(&run.run) || c.origin.as_deref() == Some(&origin));
        return SliceBoardMatch::ConfirmedRun {
            run_id: run.run.clone(),
            run: Some(run),
            card,
        };
    }
    if let Some(card) = project.cards.iter().find(|c| {
        c.origin.as_deref() == Some(&origin)
            || c.key == origin
            || c.request_id.as_deref() == Some(req_id)
    }) {
        if let Some(run_id) = card.run.as_deref() {
            let run = project.runs.iter().find(|r| r.run == run_id);
            return SliceBoardMatch::ConfirmedRun {
                run_id: run_id.to_string(),
                run,
                card: Some(card),
            };
        }
        if card.card_state.eq_ignore_ascii_case("queued") {
            return SliceBoardMatch::QueuedRequest;
        }
        if board_card_is_aborted(card) {
            return SliceBoardMatch::Cancelled;
        }
    }
    if let Some(request) = project
        .requests
        .iter()
        .find(|r| r.request_id.as_deref() == Some(req_id) || r.origin.as_deref() == Some(&origin))
    {
        if let Some(run_id) = request.run.as_deref() {
            let run = project.runs.iter().find(|r| r.run == run_id);
            let card = project
                .cards
                .iter()
                .find(|c| c.run.as_deref() == Some(run_id));
            return SliceBoardMatch::ConfirmedRun {
                run_id: run_id.to_string(),
                run,
                card,
            };
        }
        if request.is_active_queued() {
            return SliceBoardMatch::QueuedRequest;
        }
        if request.is_cancelled() {
            return SliceBoardMatch::Cancelled;
        }
    }
    SliceBoardMatch::ConfirmedAbsent
}

fn has_no_run(board: &BoardSnapshot, project_id: &str, slice: &PmSwarmSlice) -> bool {
    board
        .projects
        .iter()
        .any(|project| project.id == project_id)
        && match find_board_evidence_for_slice(board, project_id, slice) {
            SliceBoardMatch::ConfirmedAbsent => true,
            SliceBoardMatch::Cancelled => board_refusal(board, project_id, slice).is_some(),
            SliceBoardMatch::ConfirmedRun { .. } | SliceBoardMatch::QueuedRequest => false,
        }
}

enum StartCertainty {
    NotCalled,
    Refused { code: String, message: String },
    Unclear,
}

struct StartFailure {
    certainty: StartCertainty,
    error: PmToolError,
}

impl StartFailure {
    fn unclear(error: PmToolError) -> Self {
        Self {
            certainty: StartCertainty::Unclear,
            error,
        }
    }

    fn into_reported(self) -> PmToolError {
        PmToolError::new(
            self.error.code,
            af_redact::redact_sensitive_text_untruncated(&self.error.message),
        )
    }
}

impl From<PmToolError> for StartFailure {
    fn from(error: PmToolError) -> Self {
        Self {
            certainty: StartCertainty::NotCalled,
            error,
        }
    }
}

fn invoke_failure(error: AfInvokeError) -> StartFailure {
    let never_ran = matches!(
        error.code,
        "tools_lock_invalid" | "af_not_executable" | "state_root_resolution_failed"
    );
    let error = PmToolError::new(error.code, error.message);
    if never_ran {
        error.into()
    } else {
        StartFailure::unclear(error)
    }
}

fn start_exit_certainty(code: Option<i32>, stdout: &str) -> StartCertainty {
    const REFUSED_EXIT: i32 = 2;
    let stated = stdout
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|line| line["refused"].is_string())
        .unwrap_or_default();
    match stated["refused"].as_str() {
        Some(refused) if code == Some(REFUSED_EXIT) => StartCertainty::Refused {
            code: refused.to_string(),
            message: stated["message"].as_str().unwrap_or_default().to_string(),
        },
        _ => StartCertainty::Unclear,
    }
}

fn board_refusal(board: &BoardSnapshot, project_id: &str, slice: &PmSwarmSlice) -> Option<String> {
    let request_id = af_request_id_for_slice(slice);
    let origin = format!("card:{}", slice.slice_id);
    board
        .projects
        .iter()
        .filter(|project| project.id == project_id)
        .flat_map(|project| &project.requests)
        .filter(|request| match request.request_id.as_deref() {
            Some(id) => id == request_id,
            None => request.origin.as_deref() == Some(&origin),
        })
        .find_map(|request| request.refused.clone())
}

fn queued_refused_request_id(
    board: &BoardSnapshot,
    project_id: &str,
    slice: &PmSwarmSlice,
) -> Option<String> {
    let request_id = af_request_id_for_slice(slice);
    let origin = format!("card:{}", slice.slice_id);
    board
        .projects
        .iter()
        .filter(|project| project.id == project_id)
        .flat_map(|project| &project.requests)
        .find(|request| {
            request.state.as_deref() == Some("queued")
                && request.refused.is_some()
                && match request.request_id.as_deref() {
                    Some(id) => id == request_id,
                    None => request.origin.as_deref() == Some(&origin),
                }
        })
        .and_then(|request| request.request_id.clone())
}

fn board_card_is_aborted(card: &BoardCard) -> bool {
    card.card_state.eq_ignore_ascii_case("cancelled")
        || card.card_state.eq_ignore_ascii_case("canceled")
        || card.card_state.eq_ignore_ascii_case("aborted")
}

fn board_card_is_failed(card: &BoardCard) -> bool {
    card.card_state.eq_ignore_ascii_case("failed") || card.card_state.eq_ignore_ascii_case("error")
}

fn board_card_is_done(card: &BoardCard) -> bool {
    card.card_state.eq_ignore_ascii_case("done")
}

fn board_card_is_merged(card: &BoardCard) -> bool {
    card.card_state.eq_ignore_ascii_case("merged")
}

fn next_retry_request_id(plan_id: &str, slice_ref: &str, existing: &[PmSwarmSlice]) -> String {
    let max_attempt = existing
        .iter()
        .filter_map(|s| slice_attempt_for_plan(plan_id, &s.request_id))
        .filter(|(seen_ref, _)| *seen_ref == slice_ref)
        .map(|(_, attempt)| attempt)
        .max()
        .unwrap_or(0);
    plan_slice_request_id(plan_id, slice_ref, max_attempt + 1)
}

fn latest_slices_by_ref<'a>(
    plan_id: &str,
    slices: &'a [PmSwarmSlice],
) -> BTreeMap<&'a str, (&'a PmSwarmSlice, usize)> {
    let mut map: BTreeMap<&'a str, (&'a PmSwarmSlice, usize)> = BTreeMap::new();
    for slice in slices {
        if let Some(slice_ref) = slice_ref_for_plan(plan_id, &slice.request_id) {
            let count = map.get(slice_ref).map_or(0, |(_, n)| *n) + 1;
            map.insert(slice_ref, (slice, count));
        }
    }
    map
}

fn classify_slice_for_retry(
    slice: &PmSwarmSlice,
    evidence: &SliceBoardMatch<'_>,
) -> RetrySliceClass {
    match slice.state {
        SliceState::Withdrawn => RetrySliceClass::RetryableFailed,
        SliceState::Unknown => match evidence {
            SliceBoardMatch::QueuedRequest => RetrySliceClass::UnknownInFlight,
            SliceBoardMatch::Cancelled => RetrySliceClass::Cancelled,
            SliceBoardMatch::ConfirmedAbsent => RetrySliceClass::RetryableFailed,
            SliceBoardMatch::ConfirmedRun { run, card, .. } => {
                if run.is_some_and(BoardRun::is_aborted) || card.is_some_and(board_card_is_aborted)
                {
                    RetrySliceClass::Cancelled
                } else if run.is_some_and(BoardRun::is_failed)
                    || card.is_some_and(board_card_is_failed)
                {
                    RetrySliceClass::RetryableFailed
                } else {
                    RetrySliceClass::Preserved
                }
            }
        },
        SliceState::Submitted => match evidence {
            SliceBoardMatch::Cancelled => RetrySliceClass::Cancelled,
            SliceBoardMatch::ConfirmedRun { run, card, .. } => {
                if run.is_some_and(BoardRun::is_aborted) || card.is_some_and(board_card_is_aborted)
                {
                    RetrySliceClass::Cancelled
                } else if run.is_some_and(BoardRun::is_failed)
                    || card.is_some_and(board_card_is_failed)
                {
                    RetrySliceClass::RetryableFailed
                } else {
                    RetrySliceClass::Preserved
                }
            }
            _ => RetrySliceClass::Preserved,
        },
        SliceState::Draft | SliceState::Scoped | SliceState::Approved | SliceState::Submitting => {
            RetrySliceClass::Preserved
        }
    }
}

fn slice_board_status(
    slice: &PmSwarmSlice,
    evidence: Option<&SliceBoardMatch<'_>>,
) -> &'static str {
    match slice.state {
        SliceState::Draft | SliceState::Scoped => "proposed",
        SliceState::Withdrawn => "withdrawn",
        SliceState::Unknown => match evidence {
            Some(SliceBoardMatch::Cancelled) => "cancelled",
            Some(SliceBoardMatch::ConfirmedRun { run, card, .. }) => {
                if run.is_some_and(BoardRun::is_aborted) || card.is_some_and(board_card_is_aborted)
                {
                    "cancelled"
                } else if run.is_some_and(BoardRun::is_merged)
                    || card.is_some_and(board_card_is_merged)
                {
                    "merged"
                } else if run.is_some_and(BoardRun::is_done) || card.is_some_and(board_card_is_done)
                {
                    "done"
                } else if run.is_some_and(BoardRun::is_failed)
                    || card.is_some_and(board_card_is_failed)
                {
                    "failed"
                } else {
                    "running"
                }
            }
            _ => "unknown",
        },
        SliceState::Approved | SliceState::Submitting => "running",
        SliceState::Submitted => match evidence {
            Some(SliceBoardMatch::Cancelled) => "cancelled",
            Some(SliceBoardMatch::ConfirmedRun { run, card, .. }) => {
                if run.is_some_and(BoardRun::is_aborted) || card.is_some_and(board_card_is_aborted)
                {
                    "cancelled"
                } else if run.is_some_and(BoardRun::is_merged)
                    || card.is_some_and(board_card_is_merged)
                {
                    "merged"
                } else if run.is_some_and(BoardRun::is_done) || card.is_some_and(board_card_is_done)
                {
                    "done"
                } else if run.is_some_and(BoardRun::is_failed)
                    || card.is_some_and(board_card_is_failed)
                {
                    "failed"
                } else {
                    "running"
                }
            }
            _ => "running",
        },
    }
}

enum CardLookup<'a> {
    InProject {
        card: Option<&'a BoardCard>,
        run: Option<&'a BoardRun>,
    },
    OtherProject,
    Missing,
}

fn card_key(key: &str) -> &str {
    key.strip_prefix("card:").unwrap_or(key)
}

fn card_origin(card: &BoardCard) -> &str {
    card_key(card.origin.as_deref().unwrap_or(&card.key))
}

fn unique_card_link(project: &BoardProject, run: &BoardRun, card: &BoardCard) -> bool {
    let mut owners = project.cards.iter().filter(|candidate| {
        candidate.run.as_deref() == Some(run.run.as_str())
            && run
                .origin
                .as_deref()
                .is_none_or(|origin| card_key(origin) == card_origin(candidate))
    });
    owners.next().is_some_and(|owner| owner.key == card.key) && owners.next().is_none()
}

fn find_in_project<'a>(
    project: &'a BoardProject,
    id: &str,
) -> Option<(Option<&'a BoardCard>, Option<&'a BoardRun>)> {
    let mut cards = project
        .cards
        .iter()
        .filter(|card| card_key(&card.key) == card_key(id) || card.run.as_deref() == Some(id));
    let card = cards.next();
    if cards.next().is_some() {
        return None;
    }
    let mut runs = project.runs.iter().filter(|run| match card {
        Some(card) => card.run.as_deref() == Some(run.run.as_str()),
        None => {
            run.run == id
                || run.origin.as_deref().and_then(|o| o.strip_prefix("card:")) == Some(card_key(id))
        }
    });
    let run = runs.next().filter(|run| {
        runs.next().is_none()
            && match card {
                Some(card) => unique_card_link(project, run, card),
                None => !project.cards.iter().any(|known| {
                    known.run.as_deref() == Some(run.run.as_str())
                        || run
                            .origin
                            .as_deref()
                            .is_some_and(|origin| card_key(origin) == card_origin(known))
                }),
            }
    });
    (card.is_some() || run.is_some()).then_some((card, run))
}

fn lookup_card<'a>(board: &'a BoardSnapshot, project_id: &str, id: &str) -> CardLookup<'a> {
    if let Some(project) = board.projects.iter().find(|p| p.id == project_id)
        && let Some((card, run)) = find_in_project(project, id)
    {
        return CardLookup::InProject { card, run };
    }
    if board
        .projects
        .iter()
        .filter(|p| p.id != project_id)
        .any(|p| find_in_project(p, id).is_some())
    {
        return CardLookup::OtherProject;
    }
    CardLookup::Missing
}

pub(super) fn diff_summary_lines(
    project_root: &Path,
    worktree: &Path,
    started_at: Option<&str>,
) -> Result<Vec<String>, String> {
    let head = resolve_head_oid_with_timeout(project_root, DEFAULT_STERILE_GIT_TIMEOUT)
        .map_err(|err| err.to_string())?;
    let dirty = scan_run_changes(worktree, started_at, &head, None)?;
    let mut lines = vec![format!(
        "- {WORKER_DIGEST_LABEL} changed paths: {} committed, {} uncommitted, {} total",
        dirty.committed.len(),
        dirty.uncommitted.len(),
        dirty.all_paths.len()
    )];
    lines.extend(
        dirty
            .all_paths
            .iter()
            .take(MAX_DIGEST_PATH_LINES)
            .map(|path| format!("- {WORKER_DIGEST_LABEL} changed: {path}")),
    );
    Ok(lines)
}

/// Host-side effects behind the `afdesk_pm` tools for one PM role turn.
pub struct DeskPmBackend {
    db: Arc<DeskDb>,
    state: Arc<SessionRuntimeState>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    project_id: String,
    session_id: Option<String>,
    inbox: &'static dyn SessionInboxHost,
}

pub(super) fn work_tasks_disabled() -> PmToolError {
    PmToolError::new(
        af_protocol::capabilities::CAPABILITY_UNAVAILABLE_CODE,
        "PM work tasks are turned off",
    )
}

fn validated_dispatch_task<'a>(
    slice: &PmSwarmSlice,
    project_id: &str,
    plan_id: &str,
    plan_sha: &str,
    tasks: &'a BTreeMap<String, String>,
) -> Result<&'a str, PmToolError> {
    if slice.state != SliceState::Approved {
        return Err(PmToolError::new(
            "plan_not_approved",
            "Slice is not approved for dispatch",
        ));
    }
    if slice.mode != SliceMode::Plan {
        return Err(PmToolError::new(
            "invalid_plan",
            "Slice mode does not match plan batch dispatch",
        ));
    }
    if slice.project_id != project_id
        || slice.plan_id.as_deref() != Some(plan_id)
        || slice.plan_sha.as_deref() != Some(plan_sha)
    {
        return Err(PmToolError::new(
            "batch_plan_mismatch",
            "Slice metadata does not match the approved plan",
        ));
    }
    let task = slice_ref_for_plan(plan_id, &slice.request_id)
        .and_then(|slice_ref| tasks.get(slice_ref))
        .map(String::as_str)
        .filter(|task| !task.trim().is_empty())
        .ok_or_else(|| PmToolError::new("invalid_plan", "Missing slice task"))?;
    Ok(task)
}

fn prepare_batch_dispatch<'a>(
    slices: &'a [PmSwarmSlice],
    project_id: &str,
    plan_id: &str,
    plan_sha: &str,
    tasks: &'a BTreeMap<String, String>,
) -> Result<Vec<(&'a PmSwarmSlice, &'a str)>, PmToolError> {
    slices
        .iter()
        .map(|slice| {
            let task = validated_dispatch_task(slice, project_id, plan_id, plan_sha, tasks)?;
            Ok((slice, task))
        })
        .collect()
}

async fn read_project_board(
    data_dir: &Path,
    project_root: &Path,
) -> Result<BoardSnapshot, PmToolError> {
    let argv = vec![
        "status".to_string(),
        "--all".to_string(),
        "--board".to_string(),
    ];
    let out = invoke_af_with_options(AfInvokeOptions {
        home_dir: data_dir,
        cwd: project_root,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    .map_err(|err| PmToolError::new("af_board_unavailable", err.message))?;
    if out.timed_out || out.code != Some(0) {
        return Err(PmToolError::new(
            "af_board_unavailable",
            "`af status --board` did not complete",
        ));
    }
    parse_all_board_snapshot(&out.stdout)
        .map_err(|_| PmToolError::new("af_board_unparseable", "af board output was not valid"))
}

pub async fn read_run_facts(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_id: &str,
) -> Result<HashMap<String, RunFacts>, PmToolError> {
    let id = project_id.to_string();
    let (root, slices) = run_db(db, move |db| {
        Ok((
            PathBuf::from(db.get_project(&id)?.path),
            db.list_pm_swarm_slices(&id)?,
        ))
    })
    .await
    .map_err(db_error)?;
    let board = read_project_board(data_dir, &root).await?;
    let scope = compute_project_scope_status_for_board(
        db,
        data_dir,
        project_id,
        &root,
        Some(&board),
        &BTreeSet::new(),
    )
    .await
    .map_err(db_error)?;
    enum BoardRunOutcome {
        Done,
        Failed,
        Refused,
        Cancelled,
        BlockedAbortOnly,
        BlockedProvider(crate::features::af_cli::attach_plan::ProviderBlock),
        NeedsYou,
        Unknown,
        Running,
    }

    let prepared: Vec<_> = slices
        .iter()
        .filter(|slice| matches!(slice.state, SliceState::Submitted | SliceState::Unknown))
        .map(|slice| {
            let evidence = find_board_evidence_for_slice(&board, project_id, slice);
            let status = slice_board_status(slice, Some(&evidence));
            let (run_id, run) = match &evidence {
                SliceBoardMatch::ConfirmedRun { run_id, run, .. } => (Some(run_id.clone()), *run),
                _ => (slice.af_run_id.clone(), None),
            };
            let card_blocked = match &evidence {
                SliceBoardMatch::ConfirmedRun { run, card, .. } => run
                    .and_then(|run| run.card_state.as_deref())
                    .or_else(|| card.map(|card| card.card_state.as_str()))
                    .is_some_and(|state| state.eq_ignore_ascii_case("blocked")),
                _ => false,
            };
            let exhausted_provider_block = run
                .and_then(|run| run.provider_block.clone())
                .filter(|block| block.exhausted);
            let waits_for_person = run.is_some_and(|run| {
                run.waiting_kind
                    .as_deref()
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("human"))
            });
            let board_paused = run.and_then(|run| {
                let paused = run
                    .desired
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case("paused"))
                    || run
                        .card_state
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case("paused"));
                if paused {
                    Some(true)
                } else if run
                    .desired
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case("live"))
                {
                    Some(false)
                } else {
                    None
                }
            });
            let refusal = board_refusal(&board, project_id, slice);
            let refused = refusal.is_some();
            let outcome = match status {
                "done" | "merged" => BoardRunOutcome::Done,
                "failed" => BoardRunOutcome::Failed,
                "cancelled" if refused => BoardRunOutcome::Refused,
                "cancelled" => BoardRunOutcome::Cancelled,
                _ if card_blocked => BoardRunOutcome::BlockedAbortOnly,
                _ if let Some(block) = exhausted_provider_block => {
                    BoardRunOutcome::BlockedProvider(block)
                }
                _ if waits_for_person => BoardRunOutcome::NeedsYou,
                _ if run.is_none() && refused => BoardRunOutcome::Refused,
                "unknown" => BoardRunOutcome::Unknown,
                _ => BoardRunOutcome::Running,
            };
            let changed_files = run_id
                .as_ref()
                .and_then(|run_id| scope.dirty_by_run.get(run_id))
                .map(Vec::len);
            let activity = run.and_then(|run| run.attempt_task.clone());
            let ended_at = run.and_then(|run| run.completed_at.clone());
            let evidence_state = match run_id.clone() {
                Some(rid) => RunEvidence::Found(rid),
                None if has_no_run(&board, project_id, slice) => RunEvidence::Absent { refusal },
                None => RunEvidence::Unclear,
            };
            let mut board_notices: Vec<(&'static str, String)> = match (&run_id, run) {
                (Some(rid), Some(run)) => {
                    let desired = run.desired.as_deref().unwrap_or("");
                    let is_done = desired.eq_ignore_ascii_case("done");
                    let is_aborted = desired.eq_ignore_ascii_case("aborted");
                    let is_unfinished = !is_done && !is_aborted;
                    let card_state = run.card_state.as_deref().unwrap_or("");
                    let has_open_pr = board
                        .projects
                        .iter()
                        .find(|p| p.id == project_id)
                        .is_some_and(|p| p.open_pr_runs.contains(rid));
                    super::fleet_runtime::board_notice_labels(
                        is_unfinished,
                        waits_for_person,
                        card_state,
                        is_done,
                        has_open_pr,
                    )
                    .into_iter()
                    .map(|label| (label, rid.clone()))
                    .collect()
                }
                _ => Vec::new(),
            };
            if let Some(req_id) = queued_refused_request_id(&board, project_id, slice)
                && !board_notices
                    .iter()
                    .any(|(label, id)| *label == "blocked" && id == &req_id)
            {
                board_notices.push(("blocked", req_id));
            }
            (
                slice.slice_id.clone(),
                run_id,
                outcome,
                board_paused,
                board_notices,
                changed_files,
                activity,
                ended_at,
                evidence_state,
            )
        })
        .collect();

    let diag_targets: Vec<(String, String, u64)> = prepared
        .iter()
        .filter_map(|(slice_id, run_id, outcome, ..)| match outcome {
            BoardRunOutcome::BlockedProvider(block) => {
                Some((slice_id.clone(), run_id.clone()?, block.error_seq?))
            }
            _ => None,
        })
        .collect();

    let diagnoses: HashMap<String, ReviewUnavailableDiagnosis> = if diag_targets.is_empty() {
        HashMap::new()
    } else {
        let project_root = root.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(common) =
                resolve_git_common_dir_with_timeout(&project_root, DEFAULT_STERILE_GIT_TIMEOUT)
            else {
                return HashMap::new();
            };
            let mut found = HashMap::new();
            for (slice_id, rid, seq) in diag_targets {
                if let Some(diag) = read_review_unavailable_by_seq(&common, &rid, seq) {
                    found.insert(slice_id, diag);
                }
            }
            found
        })
        .await
        .unwrap_or_default()
    };

    Ok(prepared
        .into_iter()
        .map(
            |(
                slice_id,
                _,
                outcome,
                board_paused,
                board_notices,
                changed_files,
                activity,
                ended_at,
                evidence,
            )| {
                let status = match outcome {
                    BoardRunOutcome::Done => RunStatus::Done,
                    BoardRunOutcome::Failed => RunStatus::Failed,
                    BoardRunOutcome::Refused => RunStatus::Refused,
                    BoardRunOutcome::Cancelled => RunStatus::Cancelled,
                    BoardRunOutcome::BlockedAbortOnly => RunStatus::Blocked(None),
                    BoardRunOutcome::BlockedProvider(block) => {
                        let diag = diagnoses.get(&slice_id);
                        RunStatus::Blocked(Some(provider_block_to_work_block(&block, diag)))
                    }
                    BoardRunOutcome::NeedsYou => RunStatus::NeedsYou,
                    BoardRunOutcome::Unknown => RunStatus::Unknown,
                    BoardRunOutcome::Running => RunStatus::Running,
                };
                let facts = RunFacts {
                    status,
                    board_paused,
                    board_notices,
                    evidence,
                    changed_files,
                    activity,
                    ended_at,
                };
                (slice_id, facts)
            },
        )
        .collect())
}

impl DeskPmBackend {
    pub fn new(
        db: Arc<DeskDb>,
        state: Arc<SessionRuntimeState>,
        realtime: Arc<Batch4State>,
        data_dir: PathBuf,
        project_id: String,
        session_id: impl Into<Option<String>>,
        inbox: &'static dyn SessionInboxHost,
    ) -> Self {
        Self {
            inbox,
            db,
            state,
            realtime,
            data_dir,
            project_id,
            session_id: session_id.into(),
        }
    }

    async fn project_root(&self) -> Result<PathBuf, PmToolError> {
        let id = self.project_id.clone();
        let project = run_db(&self.db, move |db| db.get_project(&id))
            .await
            .map_err(db_error)?;
        Ok(PathBuf::from(project.path))
    }

    async fn check_workflow(
        &self,
        selector: &str,
        worker_provider: &str,
    ) -> Result<PlanComposition, PmToolError> {
        let project = find_project(&self.db, &self.data_dir, &self.project_id)
            .await
            .map_err(db_error)?;
        pm_workflow::check(&self.data_dir, &project, selector, worker_provider).await
    }

    async fn check_default_workflow(&self) -> Result<(), PmToolError> {
        let project = find_project(&self.db, &self.data_dir, &self.project_id)
            .await
            .map_err(db_error)?;
        pm_workflow::check_default(&self.data_dir, &project).await
    }

    async fn check_team_pin_for(&self, selector: &str) -> Result<(), PmToolError> {
        let project = find_project(&self.db, &self.data_dir, &self.project_id)
            .await
            .map_err(db_error)?;
        pm_workflow::check_team_pin_for_selector(&project.1, selector)
    }

    fn check_planned_provider(
        &self,
        planned: &PmPlanSlice,
        settings: &serde_json::Value,
    ) -> Result<(), PmToolError> {
        super::pm_work::check_provider(
            &self.data_dir,
            &planned.provider,
            planned.work.uses_checks(),
            settings,
        )?;
        Ok(())
    }

    async fn show_startable(&self, planned: &[PmPlanSlice], items: &mut [serde_json::Value]) {
        let settings = self.settings_json();
        for item in items {
            let Some(planned) = planned
                .iter()
                .find(|planned| item["ref"] == planned.slice_ref.as_str())
            else {
                continue;
            };
            let checked = match self.check_planned_provider(planned, &settings) {
                Ok(()) => self.confirm_workflow(planned).await,
                Err(refused) => Err(refused),
            };
            item["startable"] = json!(checked.is_ok());
            item["blocked"] = json!(
                checked
                    .err()
                    .map(|error| json!({ "code": error.code, "message": error.message }))
            );
        }
    }

    async fn confirm_workflow(&self, planned: &PmPlanSlice) -> Result<(), PmToolError> {
        if planned.composition.is_none() && !planned.work.uses_checks() {
            return Ok(());
        }
        confirm_composition(
            &self.db,
            &self.data_dir,
            &self.project_id,
            planned.composition.as_ref(),
            &planned.provider,
        )
        .await
    }

    async fn read_board(&self, project_root: &Path) -> Result<BoardSnapshot, PmToolError> {
        read_project_board(&self.data_dir, project_root).await
    }

    pub(crate) async fn planned_task_text(
        &self,
        slice: &PmSwarmSlice,
    ) -> Result<String, PmToolError> {
        stored_planned_slice(&self.db, slice)
            .await
            .map(|planned| planned.task)
    }

    fn fleet_rows(&self) -> Vec<PmStatusRow> {
        let mut rows = Vec::new();
        self.state
            .orchestration()
            .fleet
            .with_projector(
                |projector| match projector.project_state(&self.project_id) {
                    None => rows.push(PmStatusRow {
                        id: self.project_id.clone(),
                        kind: "fleet".to_string(),
                        state: "untracked".to_string(),
                        summary: "the fleet projector has not tracked this project yet".to_string(),
                    }),
                    Some(state) => {
                        let (live, queued) = state
                            .snapshot
                            .as_ref()
                            .map_or((0, 0), |s| (s.live_runs, s.queued_runs));
                        rows.push(PmStatusRow {
                            id: self.project_id.clone(),
                            kind: "fleet".to_string(),
                            state: health_text(state.health).to_string(),
                            summary: format!("live runs {live}, queued {queued}"),
                        });
                        if let Some(snapshot) = &state.snapshot {
                            rows.extend(snapshot.exceptions.iter().map(|item| PmStatusRow {
                                id: item.run_id.clone(),
                                kind: "exception".to_string(),
                                state: enum_text(&item.category),
                                summary: item.summary.clone(),
                            }));
                        }
                    }
                },
            );
        rows
    }

    async fn scope_rows(&self, project_root: &Path) -> Vec<PmStatusRow> {
        let board = self.read_board(project_root).await.ok();
        let excluded = BTreeSet::new();
        let status = match compute_project_scope_status_for_board(
            &self.db,
            &self.data_dir,
            &self.project_id,
            project_root,
            board.as_ref(),
            &excluded,
        )
        .await
        {
            Ok(measurement) => measurement.status,
            Err(err) => {
                return vec![PmStatusRow {
                    id: "scope".to_string(),
                    kind: "scope".to_string(),
                    state: "degraded".to_string(),
                    summary: err.to_string(),
                }];
            }
        };
        let mut rows = Vec::new();
        if status.completion_withheld {
            rows.push(PmStatusRow {
                id: "completion".to_string(),
                kind: "scope".to_string(),
                state: "withheld".to_string(),
                summary: format!(
                    "{} conflict(s) block completion; {} scope drift(s)",
                    status.conflicts.len(),
                    status.scope_drift.len()
                ),
            });
        }
        rows.extend(status.conflicts.iter().map(|conflict| PmStatusRow {
            id: format!("{}|{}", conflict.run_a, conflict.run_b),
            kind: "conflict".to_string(),
            state: "conflict".to_string(),
            summary: conflict.overlapping_paths.join(", "),
        }));
        rows.extend(status.scope_drift.iter().map(|drift| PmStatusRow {
            id: drift.run_id.clone(),
            kind: "scope_drift".to_string(),
            state: enum_text(&drift.kind),
            summary: drift.path.clone(),
        }));
        if let Some(reason) = status.degraded {
            rows.push(PmStatusRow {
                id: "scope".to_string(),
                kind: "scope".to_string(),
                state: "degraded".to_string(),
                summary: reason,
            });
        }
        rows
    }

    async fn collect_status(&self, query: PmStatusQuery) -> Result<Vec<PmStatusRow>, PmToolError> {
        if pm_workflow::is_list_filter(query.filter.as_deref()) {
            let project = find_project(&self.db, &self.data_dir, &self.project_id)
                .await
                .map_err(db_error)?;
            return pm_workflow::rows(&self.data_dir, &project, query.card.as_deref()).await;
        }
        let project_root = self.project_root().await?;
        let mut rows = self.fleet_rows();
        rows.extend(self.scope_rows(&project_root).await);
        let project_id = self.project_id.clone();
        let slices = run_db(&self.db, move |db| db.list_pm_swarm_slices(&project_id))
            .await
            .map_err(db_error)?;
        rows.extend(slices.iter().map(|slice| PmStatusRow {
            id: slice.slice_id.clone(),
            kind: "slice".to_string(),
            state: slice.state.as_str().to_string(),
            summary: format!(
                "{} {}/{} run {}",
                slice.mode.as_str(),
                slice.pinned_provider,
                slice.pinned_model,
                slice.af_run_id.as_deref().unwrap_or("-")
            ),
        }));
        if let Some(filter) = query.filter.as_deref() {
            rows.retain(|row| {
                row.kind.eq_ignore_ascii_case(filter) || row.state.eq_ignore_ascii_case(filter)
            });
        }
        if let Some(card) = query.card.as_deref() {
            let run_ids: Vec<String> = slices
                .iter()
                .filter(|slice| slice.slice_id == card || slice.af_run_id.as_deref() == Some(card))
                .filter_map(|slice| slice.af_run_id.clone())
                .collect();
            rows.retain(|row| {
                row.id == card
                    || row.summary.contains(card)
                    || run_ids
                        .iter()
                        .any(|run| row.id == *run || row.summary.contains(run))
            });
        }
        Ok(rows)
    }

    async fn collect_digest(&self, query: PmDigestQuery) -> Result<Vec<String>, PmToolError> {
        if self.project_id != query.project_id {
            return Err(PmToolError::new(
                "cross_project_target",
                "the card belongs to another project",
            ));
        }
        let project_root = self.project_root().await?;
        let board = self.read_board(&project_root).await?;
        let (card, run) = match lookup_card(&board, &query.project_id, &query.card_id) {
            CardLookup::InProject { card, run } => (card, run),
            CardLookup::OtherProject => {
                return Err(PmToolError::new(
                    "cross_project_target",
                    "the card belongs to another project",
                ));
            }
            CardLookup::Missing => {
                return Err(PmToolError::new("target_not_found", "card was not found"));
            }
        };
        let terminal = run.filter(|run| run.is_done() || run.is_merged());
        let proof = match terminal {
            Some(run) => {
                run_done_event_digest(
                    &self.db,
                    &self.data_dir,
                    &project_root,
                    &self.project_id,
                    &run.run,
                    DIGEST_EVENT_BUDGET,
                )
                .await
            }
            _ => None,
        };
        let evidence = proof.as_ref().map_or_else(
            || "완료 미확인".to_owned(),
            |hash| format!("기존 실행 완료 근거 run.done sha256={hash}"),
        );
        let run_label = match run {
            Some(run) => run.run.as_str(),
            None if card.is_some_and(|card| card.run.is_some()) => "연결 미확인",
            None => "지정 없음",
        };
        let mut lines = vec![format!(
            "- {WORKER_DIGEST_LABEL} 변경 반영 미확인 · {evidence} · card {} state {} run {run_label}",
            card.map_or("-", |card| card.key.as_str()),
            card.map_or("-", |card| card.card_state.as_str()),
        )];
        if query.max_lines == 1 || run.is_none() || (terminal.is_some() && proof.is_none()) {
            return Ok(lines);
        }
        if let Some(run) = run {
            lines.push(format!(
                "- {WORKER_DIGEST_LABEL} run {} desired {} waiting {} provider {} attempt {}#{}",
                run.run,
                run.desired.as_deref().unwrap_or("-"),
                run.waiting_kind.as_deref().unwrap_or("none"),
                run.provider.as_deref().unwrap_or("-"),
                run.attempt_task.as_deref().unwrap_or("-"),
                run.attempt_n
            ));
            if let Some(worktree) = run.worktree.as_deref().filter(|w| !w.is_empty()) {
                let root = project_root.clone();
                let tree = PathBuf::from(worktree);
                let started_at =
                    run_start_commits(&self.data_dir, vec![(root.clone(), run.run.clone())])
                        .await
                        .into_values()
                        .next();
                match tokio::task::spawn_blocking(move || {
                    diff_summary_lines(&root, &tree, started_at.as_deref())
                })
                .await
                {
                    Ok(Ok(diff)) => lines.extend(diff),
                    Ok(Err(reason)) => {
                        lines.push(format!(
                            "- {WORKER_DIGEST_LABEL} diff unavailable: {reason}"
                        ));
                    }
                    Err(err) => {
                        lines.push(format!("- {WORKER_DIGEST_LABEL} diff unavailable: {err}"));
                    }
                }
            }
        }
        Ok(lines)
    }

    pub async fn decide_batch(
        &self,
        plan_id: String,
        sha: String,
        approve: bool,
        compositions_shown: bool,
    ) -> Result<serde_json::Value, PmToolError> {
        let lookup = plan_id.clone();
        let plan = run_db(&self.db, move |db| db.get_pm_plan(&lookup))
            .await
            .map_err(db_error)?
            .filter(|plan| plan.project_id == self.project_id)
            .ok_or_else(|| PmToolError::new("plan_not_found", "PM plan not found"))?;
        if plan.consumed_at.is_some() {
            return Err(PmToolError::new(
                "plan_already_consumed",
                "PM plan was consumed",
            ));
        }
        if sha != plan.plan_sha || af_redact::sha256_hex(plan.body_json.as_bytes()) != sha {
            return Err(PmToolError::new("plan_sha_mismatch", "Plan hash differs"));
        }
        let project_id = self.project_id.clone();
        if !approve {
            if matches!(
                self.state.current_host_mode(),
                af_protocol::host_mode::HostMode::Quarantine
                    | af_protocol::host_mode::HostMode::Adopting
            ) {
                return Err(PmToolError::new(
                    "host_boot_hold",
                    "Operation is blocked in current host mode",
                ));
            }
            let reject_plan_id = plan_id.clone();
            let reject_sha = sha.clone();
            let slices = run_db(&self.db, move |db| {
                db.decide_pm_batch(&project_id, &reject_plan_id, &reject_sha, false, |_, _| {
                    Ok(())
                })
            })
            .await
            .map_err(db_error)?;
            self.publish_swarm_batch_frame("rejected", &plan_id, &sha, "rejected")
                .await;
            return Ok(json!({"slices": slices}));
        }
        let body: StoredPlanBody = serde_json::from_str(&plan.body_json)
            .map_err(|_| PmToolError::new("invalid_plan", "Stored plan is invalid"))?;
        if body.has_work_fields() {
            check_dependencies(&body.slices)?;
        }
        let settings = self.settings_json();
        for planned in &body.slices {
            self.check_planned_provider(planned, &settings)?;
        }
        pm_workflow::require_shown(&body.slices, compositions_shown)?;
        for planned in &body.slices {
            self.confirm_workflow(planned).await?;
        }
        let state = Arc::clone(&self.state);
        let root = self.project_root().await?;
        let board = self.read_board(&root).await.ok();
        let scope_measure = compute_project_scope_status_for_board(
            &self.db,
            &self.data_dir,
            &self.project_id,
            &root,
            board.as_ref(),
            &BTreeSet::new(),
        )
        .await
        .map_err(db_error)?;
        let work_parent = self.work_plan_parent(&plan_id).await?;
        if work_parent.is_some() && !self.work_tasks_enabled() {
            return Err(work_tasks_disabled());
        }
        let needs_scope = body.slices.iter().any(|slice| slice.work.uses_checks());
        let tasks: BTreeMap<_, _> = body
            .slices
            .iter()
            .map(|s| (s.slice_ref.clone(), s.task.clone()))
            .collect();
        let dispatch_plan_id = plan_id.clone();
        let dispatch_sha = sha.clone();
        let slices = run_db(&self.db, move |db| {
            let tracked = if needs_scope {
                crate::swarm_scope_core::list_tracked_files_at_oid(&root, &body.base_oid)
            } else {
                Ok(Vec::new())
            };
            let project_paused = crate::policy_shadow::is_project_scope_paused(db, &project_id);
            db.decide_pm_batch(&project_id, &plan_id, &sha, true, |project, estop| {
                crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
                    host_mode: state.current_host_mode(),
                    estop,
                    scope_paused: false,
                    project_paused,
                })
                .map_err(crate::policy_shadow::stop_deny_db_error)?;
                if state
                    .orchestration()
                    .fleet
                    .with_projector(|p| p.hold_gate().is_active())
                {
                    return Err(DbError::Conflict {
                        code: "global_hold_active",
                        message: "Global hold is active".into(),
                    });
                }
                if needs_scope && let Some(reason) = scope_measure.status.degraded.as_deref() {
                    return Err(DbError::Conflict {
                        code: "scope_measurement_degraded",
                        message: format!(
                            "Cannot approve batch while scope measurement is degraded: {reason}"
                        ),
                    });
                }
                let tracked = tracked.map_err(|_| DbError::Conflict {
                    code: "invalid_base_oid",
                    message: "Cannot resolve the plan base".into(),
                })?;
                let plan_slices: Vec<_> = project
                    .iter()
                    .filter(|s| s.plan_id.as_deref() == Some(&plan_id))
                    .collect();
                let batch: BTreeMap<_, _> = plan_slices
                    .iter()
                    .filter_map(|s| {
                        slice_ref_for_plan(&plan_id, &s.request_id).map(|slice_ref| (slice_ref, *s))
                    })
                    .collect();
                if plan_slices.is_empty()
                    || batch.len() != plan_slices.len()
                    || batch.len() != body.slices.len()
                    || body.slices.iter().any(|planned| {
                        batch.get(planned.slice_ref.as_str()).is_none_or(|stored| {
                            stored.pinned_provider != planned.provider
                                || stored.pinned_model != planned.model
                                || stored.pinned_effort != planned.effort
                                || serde_json::from_str::<Vec<String>>(
                                    &stored.declared_owned_paths_json,
                                )
                                .ok()
                                .as_ref()
                                    != Some(&planned.owned_paths)
                        })
                    })
                {
                    return Err(DbError::Conflict {
                        code: "batch_plan_mismatch",
                        message: "A batch requires slices matching the approved plan".into(),
                    });
                }
                let candidates = body
                    .slices
                    .iter()
                    .filter(|s| s.work.uses_checks())
                    .map(|s| CandidateSliceScope {
                        slice_id: s.slice_ref.clone(),
                        owned_paths: s.owned_paths.clone(),
                    })
                    .collect::<Vec<_>>();
                let mut active_leases = active_leases_from_slices_excluding_runs(
                    project,
                    &scope_measure.released_run_ids,
                );
                active_leases.extend(live_dirty_leases(&scope_measure.dirty_by_run));
                let verdicts = crate::swarm_scope_core::plan_slices_scope_check(
                    &candidates,
                    &active_leases,
                    &super::scope_runtime::default_frozen_for_tree(&tracked),
                    &tracked,
                );
                if verdicts.iter().any(|v| !v.accepted) {
                    return Err(DbError::Conflict {
                        code: "scope_rejected",
                        message:
                            "Approved paths must be disjoint from active leases and frozen paths"
                                .into(),
                    });
                }
                Ok(())
            })
        })
        .await
        .map_err(db_error)?;
        if work_parent.is_some() {
            self.publish_swarm_batch_frame("approved", &dispatch_plan_id, &dispatch_sha, "active")
                .await;
            return Ok(json!({ "slices": slices }));
        }
        let dispatch_plan = match prepare_batch_dispatch(
            &slices,
            &self.project_id,
            &dispatch_plan_id,
            &dispatch_sha,
            &tasks,
        ) {
            Ok(plan) => plan,
            Err(err) => {
                return self
                    .withdraw_and_report_partial_failure(
                        &slices,
                        0,
                        &dispatch_plan_id,
                        &dispatch_sha,
                        err,
                    )
                    .await;
            }
        };
        let mut submitted = Vec::new();
        for (index, (slice, task)) in dispatch_plan.into_iter().enumerate() {
            match self.dispatch_batch_slice(slice, task).await {
                Ok(slice) => submitted.push(slice),
                Err(err) => {
                    return self
                        .withdraw_and_report_partial_failure(
                            &slices,
                            index,
                            &dispatch_plan_id,
                            &dispatch_sha,
                            err,
                        )
                        .await;
                }
            }
        }
        self.publish_swarm_batch_frame("approved", &dispatch_plan_id, &dispatch_sha, "active")
            .await;
        Ok(json!({"slices":submitted}))
    }

    async fn work_plan_parent(&self, plan_id: &str) -> Result<Option<String>, PmToolError> {
        let id = plan_id.to_string();
        run_db(&self.db, move |db| db.pm_work_plan_parent(&id))
            .await
            .map_err(db_error)
    }

    async fn accepted_slices(&self, plan_id: &str) -> Result<HashSet<String>, PmToolError> {
        let id = plan_id.to_string();
        run_db(&self.db, move |db| db.accepted_pm_work_slices(&id))
            .await
            .map_err(db_error)
    }

    async fn withdraw_and_report_partial_failure(
        &self,
        slices: &[PmSwarmSlice],
        start_index: usize,
        plan_id: &str,
        plan_sha: &str,
        err: PmToolError,
    ) -> Result<serde_json::Value, PmToolError> {
        let remaining = slices[start_index..].to_vec();
        run_db(&self.db, move |db| {
            for slice in remaining {
                if db
                    .get_pm_swarm_slice(&slice.slice_id)?
                    .is_some_and(|s| s.state == SliceState::Approved)
                {
                    db.transition_pm_swarm_slice(
                        &slice.slice_id,
                        SliceState::Approved,
                        SliceState::Withdrawn,
                    )?;
                }
            }
            Ok(())
        })
        .await
        .map_err(db_error)?;
        let ids = slices
            .iter()
            .map(|s| s.slice_id.clone())
            .collect::<Vec<_>>();
        let outcomes = run_db(&self.db, move |db| {
            ids.into_iter()
                .map(|id| db.get_pm_swarm_slice(&id))
                .collect::<Result<Vec<_>, _>>()
        })
        .await
        .map_err(db_error)?;
        self.publish_swarm_batch_frame("approved", plan_id, plan_sha, "partial_failure")
            .await;
        Ok(json!({"slices":outcomes,"dispatchError":dispatch_error_json(&err)}))
    }

    async fn publish_swarm_batch_frame(
        &self,
        action: &'static str,
        batch_id: &str,
        plan_sha: &str,
        state: &str,
    ) {
        let mut public_id = self.project_id.clone();
        if let Ok(registry) = run_db(
            &self.db,
            crate::features::read_api::registry::Registry::aliases,
        )
        .await
        {
            registry.public_id(&mut public_id);
        }
        self.realtime.publish_frame(json!({
            "type": "swarm_batch",
            "action": action,
            "projectId": public_id,
            "batchId": batch_id,
            "planSha": plan_sha,
            "state": state,
            "at": chrono::Utc::now().to_rfc3339(),
        }));
        self.state.nudge_work_tasks();
    }

    pub async fn revise_batch(
        &self,
        plan_id: String,
        expected_plan_sha: String,
        base_oid_override: Option<String>,
        mut slices: Vec<PmPlanSlice>,
        chosen_workflows: BTreeMap<String, Option<String>>,
        effort_not_sent: BTreeSet<String>,
    ) -> Result<serde_json::Value, PmToolError> {
        if slices.is_empty() || slices.len() > super::pm_mcp::MAX_PLAN_SLICES {
            return Err(PmToolError::new(
                "invalid_request",
                format!(
                    "A revised batch requires 1..={} slices",
                    super::pm_mcp::MAX_PLAN_SLICES
                ),
            ));
        }
        let lookup = plan_id.clone();
        let existing = run_db(&self.db, move |db| db.get_pm_plan(&lookup))
            .await
            .map_err(db_error)?
            .filter(|plan| plan.project_id == self.project_id)
            .ok_or_else(|| PmToolError::new("plan_not_found", "PM plan not found"))?;
        let work_parent = self.work_plan_parent(&plan_id).await?;
        if work_parent.is_some() {
            if !self.work_tasks_enabled() {
                return Err(work_tasks_disabled());
            }
            Self::keep_work_fields(&existing.body_json, &mut slices)?;
        }
        check_task_count(&slices)?;
        let settings = self.settings_json();
        let mut seen_refs = BTreeSet::new();
        for slice in &mut slices {
            slice.slice_ref = slice.slice_ref.trim().to_string();
            if slice.slice_ref.is_empty()
                || slice.slice_ref.len() > 64
                || slice.slice_ref.contains('\0')
            {
                return Err(PmToolError::new(
                    "invalid_request",
                    "Each slice ref must be 1..=64 characters",
                ));
            }
            if !seen_refs.insert(slice.slice_ref.clone()) {
                return Err(PmToolError::new(
                    "invalid_request",
                    "Slice ref values must be unique",
                ));
            }
            slice.task = slice.task.trim().to_string();
            if slice.task.is_empty()
                || slice.task.len() > 8000
                || slice.task.starts_with('-')
                || slice.task.contains('\0')
            {
                return Err(PmToolError::new(
                    "invalid_request",
                    "Each slice task must be non-empty and cannot start with a dash or contain NUL",
                ));
            }
            for path in &mut slice.owned_paths {
                *path = path.trim().to_string();
            }
            if !slice.work.uses_checks() {
                if matches!(chosen_workflows.get(&slice.slice_ref), Some(Some(_))) {
                    return Err(PmToolError::new(
                        "invalid_params",
                        pm_workflow::without_checks(&slice.slice_ref),
                    ));
                }
                if !slice.owned_paths.is_empty() || !slice.acceptance_command.trim().is_empty() {
                    return Err(PmToolError::new(
                        "invalid_request",
                        "A slice without checks takes no ownedPaths or acceptanceCommand",
                    ));
                }
            } else if slice.owned_paths.is_empty()
                || slice.owned_paths.len() > 64
                || slice
                    .owned_paths
                    .iter()
                    .any(|p| p.is_empty() || p.len() > 512 || p.contains('\0'))
            {
                return Err(PmToolError::new(
                    "invalid_request",
                    "Each slice requires 1..=64 non-empty ownedPaths",
                ));
            }
            slice.acceptance_command = slice.acceptance_command.trim().to_string();
            if slice.work.uses_checks()
                && (slice.acceptance_command.is_empty()
                    || slice.acceptance_command.len() > 512
                    || slice.acceptance_command.contains('\0'))
            {
                return Err(PmToolError::new(
                    "invalid_request",
                    "Each slice requires a non-empty acceptanceCommand",
                ));
            }
            slice.provider = super::pm_mcp::require_provider_for_slice(
                &slice.provider,
                slice.work.uses_checks(),
                &settings,
            )?;
            slice.model = slice.model.trim().to_string();
            if slice.model.is_empty() || slice.model.len() > 128 || slice.model.contains('\0') {
                return Err(PmToolError::new(
                    "invalid_request",
                    "Each slice requires a non-empty model",
                ));
            }
            slice.effort = match slice.effort.take() {
                Some(raw) => {
                    let trimmed = raw.trim().to_string();
                    if trimmed.is_empty() || trimmed.len() > 32 || trimmed.contains('\0') {
                        return Err(PmToolError::new(
                            "invalid_request",
                            "Slice effort must be non-empty when provided",
                        ));
                    }
                    Some(trimmed)
                }
                None => None,
            };
        }
        check_dependencies(&slices)?;
        let needs_scope = slices.iter().any(|slice| slice.work.uses_checks());
        if existing.consumed_at.is_some() {
            return Err(PmToolError::new(
                "plan_already_consumed",
                "PM plan was consumed",
            ));
        }
        if expected_plan_sha != existing.plan_sha {
            return Err(PmToolError::new("plan_sha_mismatch", "Plan hash differs"));
        }
        let existing_body: StoredPlanBody = serde_json::from_str(&existing.body_json)
            .map_err(|_| PmToolError::new("invalid_plan", "Stored plan is invalid"))?;
        for slice in &mut slices {
            slice.composition = match chosen_workflows.get(&slice.slice_ref) {
                Some(Some(selector)) => Some(self.check_workflow(selector, &slice.provider).await?),
                Some(None) => {
                    if slice.work.uses_checks() {
                        self.check_default_workflow().await?;
                    }
                    None
                }
                None => {
                    let existing = existing_body
                        .slices
                        .iter()
                        .find(|stored| stored.slice_ref == slice.slice_ref)
                        .and_then(|stored| stored.composition.clone());
                    match &existing {
                        Some(composition) => {
                            self.check_team_pin_for(&composition.selector).await?;
                        }
                        None if slice.work.uses_checks() => {
                            self.check_default_workflow().await?;
                        }
                        None => {}
                    }
                    existing
                }
            };
            if effort_not_sent.contains(&slice.slice_ref) {
                slice.effort = existing_body
                    .slices
                    .iter()
                    .find(|stored| {
                        stored.slice_ref == slice.slice_ref
                            && stored.provider == slice.provider
                            && stored.model == slice.model
                    })
                    .and_then(|stored| stored.effort.clone());
            }
        }
        let base_oid = match base_oid_override {
            Some(raw) => {
                let trimmed = raw.trim().to_string();
                if trimmed.is_empty() || trimmed.len() > 64 || trimmed.contains('\0') {
                    return Err(PmToolError::new(
                        "invalid_request",
                        "baseOid must be 1..=64 characters when provided",
                    ));
                }
                trimmed
            }
            None => existing_body.base_oid,
        };
        let host_mode = self.state.current_host_mode();
        let stop_project_id = self.project_id.clone();
        run_db(&self.db, move |db| {
            let (estop, _, _) = db.get_estop_state()?;
            let project_paused =
                crate::policy_shadow::is_project_scope_paused(db, &stop_project_id);
            crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
                host_mode,
                estop,
                scope_paused: false,
                project_paused,
            })
            .map_err(crate::policy_shadow::stop_deny_db_error)
        })
        .await
        .map_err(db_error)?;
        if self
            .state
            .orchestration()
            .fleet
            .with_projector(|p| p.hold_gate().is_active())
        {
            return Err(PmToolError::new(
                "global_hold_active",
                "Global hold is active",
            ));
        }
        let root = self.project_root().await?;
        let board = self.read_board(&root).await.ok();
        let scope_measure = compute_project_scope_status_for_board(
            &self.db,
            &self.data_dir,
            &self.project_id,
            &root,
            board.as_ref(),
            &BTreeSet::new(),
        )
        .await
        .map_err(db_error)?;
        if needs_scope && let Some(reason) = scope_measure.status.degraded.as_deref() {
            return Err(PmToolError::new(
                "scope_measurement_degraded",
                format!("Cannot revise batch while scope measurement is degraded: {reason}"),
            ));
        }
        let project_id_for_check = self.project_id.clone();
        let existing_project_slices = run_db(&self.db, move |db| {
            db.list_pm_swarm_slices(&project_id_for_check)
        })
        .await
        .map_err(db_error)?;
        let candidates: Vec<CandidateSliceScope> = slices
            .iter()
            .filter(|s| s.work.uses_checks())
            .map(|s| CandidateSliceScope {
                slice_id: s.slice_ref.clone(),
                owned_paths: s.owned_paths.clone(),
            })
            .collect();
        let tracked_root = root.clone();
        let tracked_oid = base_oid.clone();
        let tracked = tokio::task::spawn_blocking(move || {
            if needs_scope {
                crate::swarm_scope_core::list_tracked_files_at_oid(&tracked_root, &tracked_oid)
            } else {
                Ok(Vec::new())
            }
        })
        .await
        .map_err(|_| PmToolError::new("invalid_base_oid", "Cannot resolve the plan base"))?
        .map_err(|_| PmToolError::new("invalid_base_oid", "Cannot resolve the plan base"))?;
        let mut active_leases = active_leases_from_slices_excluding_runs(
            &existing_project_slices,
            &scope_measure.released_run_ids,
        );
        active_leases.extend(live_dirty_leases(&scope_measure.dirty_by_run));
        let verdicts = crate::swarm_scope_core::plan_slices_scope_check(
            &candidates,
            &active_leases,
            &super::scope_runtime::default_frozen_for_tree(&tracked),
            &tracked,
        );
        if verdicts.iter().any(|v| !v.accepted) {
            return Err(PmToolError::new(
                "scope_rejected",
                "Revised paths overlap sibling slices, active leases, live dirty worktrees, or frozen paths",
            ));
        }
        let normalized_by_ref: BTreeMap<String, Vec<String>> = verdicts
            .into_iter()
            .map(|v| (v.slice_id, v.normalized_owned_paths))
            .collect();
        let stored_slices_json: Vec<serde_json::Value> = slices
            .iter()
            .map(|slice| {
                let owned = normalized_by_ref
                    .get(&slice.slice_ref)
                    .cloned()
                    .unwrap_or_else(|| slice.owned_paths.clone());
                stored_slice_json(slice, &owned, work_parent.is_some())
            })
            .collect();
        let stored_slices_json = pm_workflow::add_to_plan(stored_slices_json, &slices);
        let body_json = json!({
            "baseOid": base_oid,
            "slices": stored_slices_json,
        })
        .to_string();
        let new_plan_sha = af_redact::sha256_hex(body_json.as_bytes());
        let new_tasks: Vec<NewPmWorkTask> = slices
            .iter()
            .map(|slice| {
                let owned = normalized_by_ref
                    .get(&slice.slice_ref)
                    .cloned()
                    .unwrap_or_else(|| slice.owned_paths.clone());
                let input = NewPmSwarmSlice {
                    slice_id: Uuid::new_v4().to_string(),
                    project_id: self.project_id.clone(),
                    mode: SliceMode::Plan,
                    provenance: SliceProvenance::User,
                    declared_owned_paths_json: json!(owned).to_string(),
                    plan_id: Some(plan_id.clone()),
                    plan_sha: Some(new_plan_sha.clone()),
                    authorized_estop_epoch: 0,
                    request_id: plan_slice_request_id(&plan_id, &slice.slice_ref, 0),
                    pinned_provider: slice.provider.clone(),
                    pinned_model: slice.model.clone(),
                    pinned_effort: slice.effort.clone(),
                };
                new_work_task(slice, input)
            })
            .collect();
        let db_project = self.project_id.clone();
        let db_plan_id = plan_id.clone();
        let db_expected_sha = expected_plan_sha.clone();
        let db_new_sha = new_plan_sha.clone();
        let db_body = body_json.clone();
        run_db(&self.db, move |db| match work_parent {
            Some(parent) => db.revise_pm_work_plan(
                &PmWorkPlanInput {
                    parent_session_id: &parent,
                    project_id: &db_project,
                    plan_id: &db_plan_id,
                    plan_sha: &db_new_sha,
                    body_json: &db_body,
                    tasks: &new_tasks,
                },
                Some(&db_expected_sha),
            ),
            None => db.revise_pm_plan_with_scoped_slices(
                &db_project,
                &db_plan_id,
                Some(&db_expected_sha),
                &db_new_sha,
                &db_body,
                new_tasks.into_iter().map(|task| task.slice).collect(),
            ),
        })
        .await
        .map_err(db_error)?;
        self.publish_swarm_batch_frame("revised", &plan_id, &new_plan_sha, "proposed")
            .await;
        Ok(json!({
            "batchId": plan_id,
            "planSha": new_plan_sha,
            "previousPlanSha": expected_plan_sha,
            "state": "proposed",
            "baseOid": base_oid,
            "slices": stored_slices_json,
        }))
    }

    fn keep_work_fields(body_json: &str, slices: &mut [PmPlanSlice]) -> Result<(), PmToolError> {
        let stored: StoredPlanBody = serde_json::from_str(body_json)
            .map_err(|_| PmToolError::new("invalid_plan", "Stored plan is invalid"))?;
        for slice in slices {
            slice.work = stored
                .slices
                .iter()
                .find(|earlier| earlier.slice_ref == slice.slice_ref.trim())
                .map(|earlier| earlier.work.clone())
                .unwrap_or_default();
        }
        Ok(())
    }

    pub async fn list_batches(
        &self,
        state_filter: Option<&str>,
        limit: usize,
    ) -> Result<serde_json::Value, PmToolError> {
        let effective_limit = af_desk_db::clamp_page_limit(limit);
        let fetch_limit = if state_filter.is_some() {
            af_desk_db::MAX_PAGE_LIMIT
        } else {
            effective_limit
        };
        let project_id = self.project_id.clone();
        let plans = run_db(&self.db, move |db| {
            db.list_pm_batches(&project_id, fetch_limit)
        })
        .await
        .map_err(db_error)?;
        let root = self.project_root().await?;
        let board = self.read_board(&root).await.ok();
        let mut prepared = Vec::with_capacity(plans.len());
        for plan in plans {
            let Ok(body) = serde_json::from_str::<StoredPlanBody>(&plan.body_json) else {
                continue;
            };
            let slices = match board.as_ref() {
                Some(snapshot) if plan.consumed_at.is_some() => {
                    self.reconcile_plan_slices_against_board(&plan.plan_id, snapshot, false)
                        .await?
                }
                _ => {
                    let project_id = self.project_id.clone();
                    let lookup_plan = plan.plan_id.clone();
                    run_db(&self.db, move |db| {
                        db.list_pm_plan_slices(&project_id, &lookup_plan)
                    })
                    .await
                    .map_err(db_error)?
                }
            };
            prepared.push((plan, body, slices));
        }
        let scope_measure = compute_project_scope_status_for_board(
            &self.db,
            &self.data_dir,
            &self.project_id,
            &root,
            board.as_ref(),
            &BTreeSet::new(),
        )
        .await
        .map_err(db_error)?;
        let warnings = PlanWarnings::new(&self.db, &self.data_dir, &self.project_id);
        let mut batches = Vec::with_capacity(effective_limit.min(prepared.len()));
        for (plan, body, slices) in prepared {
            let accepted = self.accepted_slices(&plan.plan_id).await?;
            let mut detail = build_batch_detail_view(
                &self.project_id,
                &plan,
                &body,
                &slices,
                board.as_ref(),
                &scope_measure,
                &accepted,
            );
            if let Some(want) = state_filter
                && detail["state"].as_str() != Some(want)
            {
                continue;
            }
            add_plan_warnings(&warnings, &mut detail, &body).await;
            batches.push(detail);
            if batches.len() >= effective_limit {
                break;
            }
        }
        Ok(json!({ "batches": batches }))
    }

    async fn reconcile_plan_slices_against_board(
        &self,
        plan_id: &str,
        board: &BoardSnapshot,
        withdraw_confirmed_absent: bool,
    ) -> Result<Vec<PmSwarmSlice>, PmToolError> {
        let project_id = self.project_id.clone();
        let lookup_plan = plan_id.to_string();
        let initial = run_db(&self.db, move |db| {
            db.list_pm_plan_slices(&project_id, &lookup_plan)
        })
        .await
        .map_err(db_error)?;
        let latest = latest_slices_by_ref(plan_id, &initial);
        for (slice, _) in latest.values() {
            let evidence = find_board_evidence_for_slice(board, &self.project_id, slice);
            match (&slice.state, &evidence) {
                (SliceState::Unknown, SliceBoardMatch::ConfirmedRun { run_id, .. }) => {
                    let sid = slice.slice_id.clone();
                    let rid = run_id.clone();
                    let _ =
                        run_db(&self.db, move |db| db.record_pm_swarm_slice_run(&sid, &rid)).await;
                }
                (SliceState::Unknown, SliceBoardMatch::ConfirmedAbsent)
                    if withdraw_confirmed_absent =>
                {
                    let sid = slice.slice_id.clone();
                    let _ = run_db(&self.db, move |db| {
                        db.transition_pm_swarm_slice(
                            &sid,
                            SliceState::Unknown,
                            SliceState::Withdrawn,
                        )
                    })
                    .await;
                }
                _ => {}
            }
            if let SliceBoardMatch::ConfirmedRun { run: Some(run), .. } = evidence
                && let Some(observed) = run.model_observed.as_deref()
            {
                let status = if observed == slice.pinned_model {
                    "match"
                } else {
                    "mismatch"
                };
                if slice.model_observation_status != status {
                    let sid = slice.slice_id.clone();
                    let next_status = status.to_string();
                    let _ = run_db(&self.db, move |db| {
                        db.record_pm_swarm_slice_model_observation(&sid, &next_status)
                    })
                    .await;
                }
            }
        }
        let project_id = self.project_id.clone();
        let lookup_plan = plan_id.to_string();
        run_db(&self.db, move |db| {
            db.list_pm_plan_slices(&project_id, &lookup_plan)
        })
        .await
        .map_err(db_error)
    }

    pub async fn inspect_batch(&self, plan_id: String) -> Result<serde_json::Value, PmToolError> {
        let lookup = plan_id.clone();
        let plan = run_db(&self.db, move |db| db.get_pm_plan(&lookup))
            .await
            .map_err(db_error)?
            .filter(|plan| plan.project_id == self.project_id)
            .ok_or_else(|| PmToolError::new("plan_not_found", "PM plan not found"))?;
        let body: StoredPlanBody = serde_json::from_str(&plan.body_json)
            .map_err(|_| PmToolError::new("invalid_plan", "Stored plan is invalid"))?;
        let root = self.project_root().await?;
        let board = self.read_board(&root).await.ok();
        let slices = match board.as_ref() {
            Some(snapshot) => {
                self.reconcile_plan_slices_against_board(&plan_id, snapshot, false)
                    .await?
            }
            None => {
                let project_id = self.project_id.clone();
                let lookup_plan = plan_id.clone();
                run_db(&self.db, move |db| {
                    db.list_pm_plan_slices(&project_id, &lookup_plan)
                })
                .await
                .map_err(db_error)?
            }
        };
        let scope_measure = compute_project_scope_status_for_board(
            &self.db,
            &self.data_dir,
            &self.project_id,
            &root,
            board.as_ref(),
            &BTreeSet::new(),
        )
        .await
        .map_err(db_error)?;
        let accepted = self.accepted_slices(&plan.plan_id).await?;
        let mut detail = build_batch_detail_view(
            &self.project_id,
            &plan,
            &body,
            &slices,
            board.as_ref(),
            &scope_measure,
            &accepted,
        );
        if plan.consumed_at.is_none()
            && let Some(items) = detail["slices"].as_array_mut()
        {
            self.show_startable(&body.slices, items).await;
        }
        let warnings = PlanWarnings::new(&self.db, &self.data_dir, &self.project_id);
        add_plan_warnings(&warnings, &mut detail, &body).await;
        Ok(detail)
    }

    pub async fn retry_batch_failed(
        &self,
        plan_id: String,
        sha: String,
        slice_refs: Option<Vec<String>>,
    ) -> Result<serde_json::Value, PmToolError> {
        let lookup = plan_id.clone();
        let plan = run_db(&self.db, move |db| db.get_pm_plan(&lookup))
            .await
            .map_err(db_error)?
            .filter(|plan| plan.project_id == self.project_id)
            .ok_or_else(|| PmToolError::new("plan_not_found", "PM plan not found"))?;
        if sha != plan.plan_sha || af_redact::sha256_hex(plan.body_json.as_bytes()) != sha {
            return Err(PmToolError::new("plan_sha_mismatch", "Plan hash differs"));
        }
        if plan.consumed_at.is_none() {
            return Err(PmToolError::new(
                "batch_not_consumed",
                "Batch has not been approved yet",
            ));
        }
        if plan.approved_at.is_none() {
            return Err(PmToolError::new(
                "batch_rejected",
                "Rejected batch cannot be retried",
            ));
        }
        let work_parent = self.work_plan_parent(&plan_id).await?;
        if work_parent.is_some() && !self.work_tasks_enabled() {
            return Err(work_tasks_disabled());
        }
        let host_mode = self.state.current_host_mode();
        let stop_project_id = self.project_id.clone();
        run_db(&self.db, move |db| {
            let (estop, _, _) = db.get_estop_state()?;
            let project_paused =
                crate::policy_shadow::is_project_scope_paused(db, &stop_project_id);
            crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
                host_mode,
                estop,
                scope_paused: false,
                project_paused,
            })
            .map_err(crate::policy_shadow::stop_deny_db_error)
        })
        .await
        .map_err(db_error)?;
        if self
            .state
            .orchestration()
            .fleet
            .with_projector(|p| p.hold_gate().is_active())
        {
            return Err(PmToolError::new(
                "global_hold_active",
                "Global hold is active",
            ));
        }
        let body: StoredPlanBody = serde_json::from_str(&plan.body_json)
            .map_err(|_| PmToolError::new("invalid_plan", "Stored plan is invalid"))?;
        let root = self.project_root().await?;
        let board = self.read_board(&root).await?;
        let reconciled = self
            .reconcile_plan_slices_against_board(&plan_id, &board, true)
            .await?;
        let latest = latest_slices_by_ref(&plan_id, &reconciled);
        let mut preserved = Vec::new();
        let mut unknown = Vec::new();
        let mut excluded_cancelled = Vec::new();
        let mut class_by_ref = BTreeMap::new();
        for planned in &body.slices {
            let Some((slice, _)) = latest.get(planned.slice_ref.as_str()).copied() else {
                return Err(PmToolError::new(
                    "batch_plan_mismatch",
                    "Stored batch slices do not match the approved plan",
                ));
            };
            let evidence = find_board_evidence_for_slice(&board, &self.project_id, slice);
            let class = if planned.work.uses_checks() || slice.state == SliceState::Withdrawn {
                classify_slice_for_retry(slice, &evidence)
            } else {
                RetrySliceClass::Preserved
            };
            match class {
                RetrySliceClass::Preserved => preserved.push(slice.clone()),
                RetrySliceClass::UnknownInFlight => unknown.push(slice.clone()),
                RetrySliceClass::Cancelled => excluded_cancelled.push(slice.clone()),
                RetrySliceClass::RetryableFailed => {}
            }
            class_by_ref.insert(planned.slice_ref.as_str(), (planned, slice, class));
        }
        let selected_refs: Vec<String> = match slice_refs {
            Some(requested) => {
                if requested.is_empty() {
                    return Err(PmToolError::new(
                        "invalid_request",
                        "sliceRefs must not be empty when provided",
                    ));
                }
                let mut seen = BTreeSet::new();
                let mut out = Vec::with_capacity(requested.len());
                for raw in requested {
                    let trimmed = raw.trim().to_string();
                    let Some((_, _, class)) = class_by_ref.get(trimmed.as_str()) else {
                        return Err(PmToolError::new(
                            "invalid_slice_ref",
                            format!("Unknown slice ref: {trimmed}"),
                        ));
                    };
                    match class {
                        RetrySliceClass::Preserved => {
                            return Err(PmToolError::new(
                                "slice_already_succeeded",
                                format!("Slice {trimmed} is already running or succeeded"),
                            ));
                        }
                        RetrySliceClass::UnknownInFlight => {
                            return Err(PmToolError::new(
                                "slice_status_unknown",
                                format!("Slice {trimmed} has an unverified in-flight request"),
                            ));
                        }
                        RetrySliceClass::RetryableFailed | RetrySliceClass::Cancelled => {
                            if seen.insert(trimmed.clone()) {
                                out.push(trimmed);
                            }
                        }
                    }
                }
                out
            }
            None => body
                .slices
                .iter()
                .filter(|p| {
                    class_by_ref
                        .get(p.slice_ref.as_str())
                        .is_some_and(|(_, _, c)| *c == RetrySliceClass::RetryableFailed)
                })
                .map(|p| p.slice_ref.clone())
                .collect(),
        };
        if selected_refs.is_empty() {
            if !unknown.is_empty() {
                return Err(PmToolError::new(
                    "slice_status_unknown",
                    "Pending unknown slice still has an active request on the board",
                ));
            }
            return Err(PmToolError::new(
                "nothing_to_retry",
                "No failed slices are eligible for retry",
            ));
        }
        excluded_cancelled.retain(|s| {
            slice_ref_for_plan(&plan_id, &s.request_id)
                .is_none_or(|r| !selected_refs.iter().any(|sel| sel == r))
        });
        let mut extra_excluded_runs = BTreeSet::new();
        let mut retried_source_slice_ids = BTreeSet::new();
        let mut expected_latest = Vec::with_capacity(selected_refs.len());
        let mut new_slices = Vec::with_capacity(selected_refs.len());
        let mut candidates = Vec::with_capacity(selected_refs.len());
        let mut tasks = BTreeMap::new();
        let (_, _, current_epoch) = run_db(&self.db, |db| db.get_estop_state())
            .await
            .map_err(db_error)?;
        let settings = self.settings_json();
        for slice_ref in &selected_refs {
            let (planned, source, _) = class_by_ref[slice_ref.as_str()];
            super::pm_mcp::require_provider_for_slice(
                &planned.provider,
                planned.work.uses_checks(),
                &settings,
            )?;
            self.confirm_workflow(planned)
                .await
                .map_err(pm_workflow::after_approval)?;
            retried_source_slice_ids.insert(source.slice_id.clone());
            if let Some(run_id) = source.af_run_id.as_deref() {
                extra_excluded_runs.insert(run_id.to_string());
            }
            let req_id = next_retry_request_id(&plan_id, slice_ref, &reconciled);
            expected_latest.push((slice_ref.clone(), source.slice_id.clone()));
            tasks.insert(req_id.clone(), planned.task.clone());
            if planned.work.uses_checks() {
                candidates.push(CandidateSliceScope {
                    slice_id: slice_ref.clone(),
                    owned_paths: planned.owned_paths.clone(),
                });
            }
            new_slices.push(NewPmSwarmSlice {
                slice_id: Uuid::new_v4().to_string(),
                project_id: self.project_id.clone(),
                mode: SliceMode::Plan,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: json!(planned.owned_paths).to_string(),
                plan_id: Some(plan_id.clone()),
                plan_sha: Some(sha.clone()),
                authorized_estop_epoch: current_epoch,
                request_id: req_id,
                pinned_provider: planned.provider.clone(),
                pinned_model: planned.model.clone(),
                pinned_effort: planned.effort.clone(),
            });
        }
        let scope_measure = compute_project_scope_status_for_board(
            &self.db,
            &self.data_dir,
            &self.project_id,
            &root,
            Some(&board),
            &extra_excluded_runs,
        )
        .await
        .map_err(db_error)?;
        let state = Arc::clone(&self.state);
        let project_id = self.project_id.clone();
        let base_oid = body.base_oid.clone();
        let retry_plan_id = plan_id.clone();
        let retry_sha = sha.clone();
        let needs_scope = !candidates.is_empty();
        let (created, scope_measure) = run_db(&self.db, move |db| {
            let tracked = if needs_scope {
                crate::swarm_scope_core::list_tracked_files_at_oid(&root, &base_oid)
            } else {
                Ok(Vec::new())
            };
            let project_paused = crate::policy_shadow::is_project_scope_paused(db, &project_id);
            let created = db.prepare_pm_batch_retry(
                &project_id,
                &retry_plan_id,
                &sha,
                &expected_latest,
                new_slices,
                |project, estop| {
                    crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
                        host_mode: state.current_host_mode(),
                        estop,
                        scope_paused: false,
                        project_paused,
                    })
                    .map_err(crate::policy_shadow::stop_deny_db_error)?;
                    if state
                        .orchestration()
                        .fleet
                        .with_projector(|p| p.hold_gate().is_active())
                    {
                        return Err(DbError::Conflict {
                            code: "global_hold_active",
                            message: "Global hold is active".into(),
                        });
                    }
                    if needs_scope && let Some(reason) = scope_measure.status.degraded.as_deref() {
                        return Err(DbError::Conflict {
                            code: "scope_measurement_degraded",
                            message: format!(
                                "Cannot retry batch while scope measurement is degraded: {reason}"
                            ),
                        });
                    }
                    let tracked = tracked.map_err(|_| DbError::Conflict {
                        code: "invalid_base_oid",
                        message: "Cannot resolve the plan base".into(),
                    })?;
                    let remaining_project: Vec<_> = project
                        .iter()
                        .filter(|s| !retried_source_slice_ids.contains(&s.slice_id))
                        .cloned()
                        .collect();
                    let mut active_leases = active_leases_from_slices_excluding_runs(
                        &remaining_project,
                        &scope_measure.released_run_ids,
                    );
                    active_leases.extend(live_dirty_leases(&scope_measure.dirty_by_run));
                    let verdicts = crate::swarm_scope_core::plan_slices_scope_check(
                        &candidates,
                        &active_leases,
                        &super::scope_runtime::default_frozen_for_tree(&tracked),
                        &tracked,
                    );
                    if verdicts.iter().any(|v| !v.accepted) {
                        return Err(DbError::Conflict {
                            code: "scope_rejected",
                            message:
                                "Retry paths overlap active leases, live dirty worktrees, or frozen paths"
                                    .into(),
                        });
                    }
                    Ok(())
                },
            )?;
            Ok((created, scope_measure))
        })
        .await
        .map_err(db_error)?;
        if work_parent.is_some() {
            self.publish_swarm_batch_frame("retried", &plan_id, &retry_sha, "active")
                .await;
            return Ok(json!({
                "slices": created,
                "retried": created,
                "preserved": preserved,
                "unknown": unknown,
                "excludedCancelled": excluded_cancelled,
            }));
        }
        let mut retried = Vec::new();
        for (index, slice) in created.iter().enumerate() {
            let result = match tasks.get(&slice.request_id) {
                Some(task) => self.dispatch_batch_slice(slice, task).await,
                None => Err(PmToolError::new("invalid_plan", "Missing slice task")),
            };
            match result {
                Ok(dispatched) => retried.push(dispatched),
                Err(err) => {
                    let remaining = created[index..].to_vec();
                    run_db(&self.db, move |db| {
                        for slice in remaining {
                            if db
                                .get_pm_swarm_slice(&slice.slice_id)?
                                .is_some_and(|s| s.state == SliceState::Approved)
                            {
                                db.transition_pm_swarm_slice(
                                    &slice.slice_id,
                                    SliceState::Approved,
                                    SliceState::Withdrawn,
                                )?;
                            }
                        }
                        Ok(())
                    })
                    .await
                    .map_err(db_error)?;
                    let ids = created
                        .iter()
                        .map(|s| s.slice_id.clone())
                        .collect::<Vec<_>>();
                    let outcomes = run_db(&self.db, move |db| {
                        ids.into_iter()
                            .map(|id| db.get_pm_swarm_slice(&id))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .await
                    .map_err(db_error)?;
                    let lookup_project = self.project_id.clone();
                    let lookup_plan = plan_id.clone();
                    let authoritative_state = run_db(&self.db, move |db| {
                        db.list_pm_plan_slices(&lookup_project, &lookup_plan)
                    })
                    .await
                    .ok()
                    .and_then(|all_slices| {
                        build_batch_detail_view(
                            &self.project_id,
                            &plan,
                            &body,
                            &all_slices,
                            Some(&board),
                            &scope_measure,
                            &HashSet::new(),
                        )["state"]
                            .as_str()
                            .map(ToString::to_string)
                    })
                    .unwrap_or_else(|| "partial_failure".to_string());
                    self.publish_swarm_batch_frame(
                        "retried",
                        &plan_id,
                        &retry_sha,
                        &authoritative_state,
                    )
                    .await;
                    return Ok(json!({
                        "slices": outcomes,
                        "retried": retried,
                        "preserved": preserved,
                        "unknown": unknown,
                        "excludedCancelled": excluded_cancelled,
                        "dispatchError": dispatch_error_json(&err),
                    }));
                }
            }
        }
        let lookup_project = self.project_id.clone();
        let lookup_plan = plan_id.clone();
        let authoritative_state = run_db(&self.db, move |db| {
            db.list_pm_plan_slices(&lookup_project, &lookup_plan)
        })
        .await
        .ok()
        .and_then(|all_slices| {
            build_batch_detail_view(
                &self.project_id,
                &plan,
                &body,
                &all_slices,
                Some(&board),
                &scope_measure,
                &HashSet::new(),
            )["state"]
                .as_str()
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| "active".to_string());
        self.publish_swarm_batch_frame("retried", &plan_id, &retry_sha, &authoritative_state)
            .await;
        Ok(json!({
            "slices": retried,
            "retried": retried,
            "preserved": preserved,
            "unknown": unknown,
            "excludedCancelled": excluded_cancelled,
        }))
    }

    async fn dispatch_batch_slice(
        &self,
        slice: &PmSwarmSlice,
        task: &str,
    ) -> Result<PmSwarmSlice, PmToolError> {
        self.dispatch_slice(slice, task, None).await
    }

    pub(crate) async fn dispatch_work_run(
        &self,
        slice: &PmSwarmSlice,
        task: &str,
        done_checks: Vec<String>,
    ) -> Result<PmSwarmSlice, PmToolError> {
        self.dispatch_slice(slice, task, Some(done_checks)).await
    }

    pub async fn admit_work_session(&self, slice: &PmSwarmSlice) -> Option<WorkSessionSlot> {
        admit_work_session_for(&self.db, &self.state, &self.data_dir, slice).await
    }

    async fn dispatch_slice(
        &self,
        slice: &PmSwarmSlice,
        task: &str,
        done_checks: Option<Vec<String>>,
    ) -> Result<PmSwarmSlice, PmToolError> {
        let settings = self.settings_json();
        super::pm_mcp::require_supported_provider(&slice.pinned_provider, &settings)?;
        let planned = confirm_slice_workflow(&self.db, &self.data_dir, slice)
            .await
            .map_err(pm_workflow::after_approval)?;
        let (verdict, _permit) = self
            .admit_start(PmAdmission {
                project_id: slice.project_id.clone(),
                request_id: slice.request_id.clone(),
                provider: slice.pinned_provider.clone(),
                model: slice.pinned_model.clone(),
            })
            .await;
        match verdict {
            PmAdmissionVerdict::Admitted => {}
            PmAdmissionVerdict::Deferred { reason } => {
                return Err(PmToolError::new("admission_deferred", reason));
            }
            PmAdmissionVerdict::Rejected { code, message } => {
                return Err(PmToolError::new(code, message));
            }
        }
        let composition = planned.as_ref().map(|chosen| chosen.selector.as_str());
        let id = slice.slice_id.clone();
        run_db(&self.db, move |db| match done_checks {
            Some(done_checks) => db.claim_pm_work_run(&id, &done_checks),
            None => db.claim_pm_swarm_slice_slot(&id),
        })
        .await
        .map_err(db_error)?;
        let id = slice.slice_id.clone();
        match self
            .start_pinned_slice(slice, task, composition, None)
            .await
        {
            Ok(run) => run_db(&self.db, move |db| {
                db.record_pm_swarm_slice_run(&id, &run.run_id)
            })
            .await
            .map_err(db_error),
            Err(failure) => {
                self.settle_failed_start(slice, &failure)
                    .await
                    .map_err(db_error)?;
                Err(failure.into_reported())
            }
        }
    }

    async fn settle_failed_start(
        &self,
        slice: &PmSwarmSlice,
        failure: &StartFailure,
    ) -> Result<(), DbError> {
        let was_called = !matches!(failure.certainty, StartCertainty::NotCalled);
        let owns_spec = failure.error.code != pm_spec::SPEC_UNAVAILABLE;
        if !was_called && owns_spec {
            self.discard_start_spec(slice);
        }
        let id = slice.slice_id.clone();
        if matches!(failure.certainty, StartCertainty::NotCalled)
            && failure.error.code == "project_paused"
            && run_db(&self.db, move |db| db.requeue_pm_slice_after_pause(&id)).await?
        {
            return Ok(());
        }
        let id = slice.slice_id.clone();
        let refusal = match &failure.certainty {
            StartCertainty::NotCalled => {
                Some((failure.error.code.clone(), failure.error.message.clone()))
            }
            StartCertainty::Refused { code, message } => Some((code.clone(), message.clone())),
            StartCertainty::Unclear => None,
        };
        let noted = refusal.clone();
        run_db(&self.db, move |db| {
            db.transition_pm_swarm_slice(&id, SliceState::Submitting, SliceState::Unknown)?;
            match noted {
                Some((code, detail)) => db.note_pm_slice_start_failure(&id, &code, &detail),
                None => Ok(()),
            }
        })
        .await?;
        let Some((code, detail)) = refusal else {
            return Ok(());
        };
        if was_called && !self.has_no_run_on_board(slice).await {
            return Ok(());
        }
        if owns_spec {
            self.discard_start_spec(slice);
        }
        let id = slice.slice_id.clone();
        let reach = pm_workflow::refusal_reach(&code);
        run_db(&self.db, move |db| {
            db.refuse_pm_slice_start(&id, &code, &detail, reach)
        })
        .await
    }

    pub(super) fn discard_start_spec(&self, slice: &PmSwarmSlice) {
        discard_slice_spec(&self.data_dir, slice);
    }

    async fn has_no_run_on_board(&self, slice: &PmSwarmSlice) -> bool {
        let Ok(root) = self.project_root().await else {
            return false;
        };
        self.read_board(&root)
            .await
            .is_ok_and(|board| has_no_run(&board, &slice.project_id, slice))
    }

    async fn start_claimed_slice(
        &self,
        run: &PmStartRun,
        turn_closed: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<PmStartedRun, PmToolError> {
        let id = run.slice_id.clone();
        let slice = run_db(&self.db, move |db| db.get_pm_swarm_slice(&id))
            .await
            .map_err(db_error)?
            .ok_or_else(|| PmToolError::new("slice_not_found", "Claimed slice is missing"))?;
        match self
            .start_pinned_slice(&slice, &run.prompt, run.composition.as_deref(), turn_closed)
            .await
        {
            Ok(started) => Ok(started),
            Err(failure) => {
                self.settle_failed_start(&slice, &failure)
                    .await
                    .map_err(db_error)?;
                Err(failure.into_reported())
            }
        }
    }

    async fn start_pinned_slice(
        &self,
        slice: &PmSwarmSlice,
        prompt: &str,
        composition: Option<&str>,
        turn_closed: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<PmStartedRun, StartFailure> {
        ensure_pm_turn_open(turn_closed)?;
        let project_root = self.project_root().await?;
        let cwd = resolve_af_project_cwd(&self.data_dir, &slice.project_id).unwrap_or(project_root);
        let request_id = af_request_id_for_slice(slice);
        let spec = pm_spec::start_spec(&self.data_dir, request_id, prompt)?;
        let mut body = json!({
            "requestId": request_id,
            "origin": format!("card:{}", slice.slice_id),
            "provider": slice.pinned_provider,
            "task": prompt,
            "spec": spec,
            "model": slice.pinned_model,
            "effort": slice.pinned_effort,
        });
        pm_workflow::add_to_start_body(&mut body, composition);
        let (argv, _) = match build_af_op_argv("start", &body) {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                return Err(PmToolError::new("unknown_af_op", "af start is not supported").into());
            }
            Err((code, message)) => return Err(PmToolError::new(code, message).into()),
        };
        let worker_model = crate::policy_shadow::extract_explicit_worker_model(&argv);
        let argv = pm_workflow::with_step_models(
            &self.data_dir,
            &cwd,
            composition,
            &slice.pinned_provider,
            argv,
        )
        .await?;
        let Some(host_id) = desk_host_id(&self.data_dir, &cwd, None).await else {
            return Err(PmToolError::new(
                "host_id_unavailable",
                "af host id could not be resolved; af start was not called",
            )
            .into());
        };
        let argv = with_host_arg(argv, &host_id);
        let autonomy =
            resolve_project_autonomy_for_af_start(&self.db, &slice.project_id, &cwd).await;
        let requested_preset = WorkerAutonomyPreset::from_project_autonomy(autonomy.as_deref());
        let estop_epoch = slice.authorized_estop_epoch;
        let pm_host_mode = self.state.current_host_mode();
        let pm_data_dir = self.data_dir.clone();
        let pm_cwd = cwd.clone();
        let pm_explicit_provider =
            crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
                .map(ToString::to_string);
        let pm_explicit_model = worker_model.clone();
        let pm_autonomy = crate::policy_shadow::AfStartAutonomy {
            requested: preset_to_autonomy_level(requested_preset),
            attended: false,
        };
        let pm_req_id = crate::policy_shadow::extract_explicit_flag_value(&argv, "--request-id")
            .map(ToString::to_string);
        let pm_project_id = slice.project_id.clone();
        ensure_pm_turn_open(turn_closed)?;
        let (effective_autonomy, shadow_project_paused) = run_db(&self.db, move |db| {
            let project_paused = crate::policy_shadow::is_project_scope_paused(db, &pm_project_id);
            let outcome = match crate::policy_shadow::enforce_af_start_policy(
                crate::policy_shadow::AfStartPolicyParams {
                    db,
                    data_dir: &pm_data_dir,
                    host_mode: pm_host_mode,
                    scope_paused: false,
                    project_paused,
                    explicit_provider: pm_explicit_provider.as_deref(),
                    explicit_model: pm_explicit_model.as_deref(),
                    write_target: Some(&pm_cwd),
                    autonomy: pm_autonomy,
                },
            ) {
                Ok(outcome) => outcome,
                Err(reason) => return Err(crate::policy_shadow::stop_deny_db_error(reason)),
            };
            db.recheck_estop_epoch(estop_epoch)?;
            if let Some(ref req_id) = pm_req_id {
                crate::policy_shadow::record_af_start_cause_db(
                    db,
                    req_id,
                    outcome.interactive_cause,
                );
            }
            Ok((outcome.effective_autonomy, project_paused))
        })
        .await
        .map_err(db_error)?;
        let preset = worker_preset_for_autonomy(effective_autonomy);
        let provider = start_provider_from_argv(&argv);
        let argv = with_exec_args(argv, preset.exec_args(provider));
        let pin = worker_pin_from_start_body(&body, &argv);
        let argv = apply_af_start_worker_pin(argv, pin.as_ref(), false, is_class_b_off())
            .map_err(|(code, message)| PmToolError::new(code, message))?;
        ensure_pm_turn_open(turn_closed)?;
        let shadow_db = Arc::clone(&self.db);
        let shadow_data_dir = self.data_dir.clone();
        let shadow_host_mode = self.state.current_host_mode();
        let shadow_project_id = slice.project_id.clone();
        let shadow_cwd = cwd.clone();
        let shadow_explicit_provider =
            crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
                .map(ToString::to_string);
        let shadow_explicit_model = worker_model;
        crate::policy_shadow::spawn_shadow_task("af_start_pm_slice", move || {
            let _ = crate::policy_shadow::evaluate_af_start_site_shadow(
                crate::policy_shadow::AfStartShadowParams {
                    db: &shadow_db,
                    data_dir: &shadow_data_dir,
                    host_mode: shadow_host_mode,
                    site: "af_start_pm_slice",
                    ctx: crate::policy_shadow::ShadowContext {
                        bot_id: None,
                        project_id: Some(shadow_project_id),
                        reference_id: Some("pm_slice".to_string()),
                    },
                    scope_paused: false,
                    project_paused: shadow_project_paused,
                    explicit_provider: shadow_explicit_provider.as_deref(),
                    explicit_model: shadow_explicit_model.as_deref(),
                    write_target: Some(&shadow_cwd),
                    autonomy: pm_autonomy,
                    actual: crate::policy_shadow::ActualExecution {
                        will_start: true,
                        deny_reason: None,
                        provider: shadow_explicit_provider.clone(),
                        model: shadow_explicit_model.clone(),
                        account: None,
                        autonomy: Some(effective_autonomy),
                        ask: None,
                    },
                },
            );
        });
        let rt = self.state.orchestration();
        rt.fair.with_scheduler(|scheduler| {
            scheduler.open_start_call(
                &slice.project_id,
                &slice.request_id,
                af_request_id_for_slice(slice),
            );
        });
        let settle = |run_id: Option<&str>| {
            rt.fair.with_scheduler(|scheduler| {
                scheduler.settle_start(&slice.project_id, &slice.request_id, run_id);
            });
        };
        let result = invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.data_dir,
            cwd: &cwd,
            argv: &argv,
            kind: AfCallKind::Write,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        })
        .await;
        rt.fair.with_scheduler(|scheduler| {
            scheduler.close_start_call(&slice.project_id, &slice.request_id);
        });
        let out = result.map_err(invoke_failure)?;
        if out.timed_out {
            settle(None);
            return Err(StartFailure::unclear(PmToolError::new(
                "af_start_timeout",
                "af start did not finish in time",
            )));
        }
        if out.code != Some(0) {
            let detail = if out.stderr.trim().is_empty() {
                out.stdout.trim()
            } else {
                out.stderr.trim()
            };
            return Err(StartFailure {
                certainty: start_exit_certainty(out.code, &out.stdout),
                error: PmToolError::new(
                    "af_start_declined",
                    format!("af start exited with {:?}: {detail}", out.code),
                ),
            });
        }
        let Some(meta) = parse_af_start_output(&out.stdout) else {
            settle(None);
            return Err(StartFailure::unclear(PmToolError::new(
                "af_run_id_missing",
                "af start reported no run id",
            )));
        };
        settle(Some(&meta.af_run_id));
        self.state.notify_af_start(Some(&cwd), Some(&host_id));
        Ok(PmStartedRun {
            run_id: meta.af_run_id,
        })
    }

    async fn deliver_message(&self, message: PmMessage) -> Result<PmMessageReceipt, PmToolError> {
        match message.target {
            PmMessageTarget::Session(session_id) => {
                if Some(session_id.as_str()) == self.session_id.as_deref() {
                    return Err(PmToolError::new(
                        "invalid_target",
                        "a PM turn cannot message its own session",
                    ));
                }
                self.inbox
                    .deliver_user_message(
                        &self.state,
                        &self.db,
                        &self.realtime,
                        &self.data_dir,
                        &session_id,
                        &message.message,
                    )
                    .await
                    .map_err(|(code, text)| PmToolError::new(code, text))?;
                Ok(PmMessageReceipt {
                    delivered: true,
                    detail: None,
                })
            }
            PmMessageTarget::Card(card_id) => {
                let project_root = self.project_root().await?;
                let board = self.read_board(&project_root).await?;
                match lookup_card(&board, &message.project_id, &card_id) {
                    CardLookup::OtherProject => Err(PmToolError::new(
                        "cross_project_target",
                        "the card belongs to another project",
                    )),
                    CardLookup::Missing => {
                        Err(PmToolError::new("target_not_found", "card was not found"))
                    }
                    CardLookup::InProject { .. } => Err(PmToolError::new(
                        "unsupported_target",
                        "미전달. 개발 카드에 직접 지시할 수 없습니다. 같은 cardId로 read_worker_digest를 조회하세요. 기존 실행이 끝나도 변경 반영은 미확인입니다. 중복으로 시작하지 마세요. 진행 중인 검토에서 확인하거나, 범위가 달라지면 변경 내용과 확인 방법을 새 계획에 담아 승인을 받으세요.",
                    )),
                }
            }
        }
    }

    async fn check_start_scope(
        &self,
        project_id: String,
        owned_paths: Vec<String>,
    ) -> Result<PmSliceVerdict, PmToolError> {
        let project_root = self.project_root().await?;
        let head = tokio::task::spawn_blocking(move || {
            crate::swarm_scope_core::resolve_head_oid_with_timeout(
                &project_root,
                Duration::from_secs(10),
            )
        })
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| {
            PmToolError::new(
                "scope_check_unavailable",
                "the project HEAD could not be resolved for the scope check",
            )
        })?;
        let mut verdicts = self
            .check_plan(PmPlanCheck {
                project_id,
                base_oid: head,
                slices: vec![PmPlanSlice {
                    slice_ref: "start".to_string(),
                    task: String::new(),
                    owned_paths,
                    acceptance_command: String::new(),
                    provider: String::new(),
                    model: String::new(),
                    effort: None,
                    composition: None,
                    work: PmWorkFields::default(),
                }],
            })
            .await?;
        verdicts.pop().ok_or_else(|| {
            PmToolError::new(
                "scope_check_unavailable",
                "the scope check returned no verdict",
            )
        })
    }

    async fn check_plan(&self, plan: PmPlanCheck) -> Result<Vec<PmSliceVerdict>, PmToolError> {
        let project_root = self.project_root().await?;
        let candidates: Vec<CandidateSliceScope> = plan
            .slices
            .iter()
            .map(|slice| CandidateSliceScope {
                slice_id: slice.slice_ref.clone(),
                owned_paths: slice.owned_paths.clone(),
            })
            .collect();
        let check = plan_slices_scope_check_for_project_at_oid(
            &self.db,
            &plan.project_id,
            &project_root,
            &plan.base_oid,
            &candidates,
        )
        .await
        .map_err(db_error)?;
        let degraded = check.degraded.is_some();
        Ok(check
            .verdicts
            .into_iter()
            .map(|verdict| {
                let accepted = verdict.accepted && !degraded;
                let mut reasons: Vec<String> = verdict
                    .reason_code
                    .map(str::to_string)
                    .into_iter()
                    .collect();
                if verdict.accepted && degraded {
                    reasons.push("scope_check_degraded".to_string());
                }
                PmSliceVerdict {
                    slice_ref: verdict.slice_id,
                    accepted,
                    reasons,
                    normalized_owned_paths: if accepted {
                        verdict.normalized_owned_paths
                    } else {
                        Vec::new()
                    },
                }
            })
            .collect())
    }
}

impl PmMcpBackend for DeskPmBackend {
    fn project_status(
        &self,
        query: PmStatusQuery,
    ) -> BoxBackendFuture<'_, Result<Vec<PmStatusRow>, PmToolError>> {
        Box::pin(self.collect_status(query))
    }

    fn worker_digest(
        &self,
        query: PmDigestQuery,
    ) -> BoxBackendFuture<'_, Result<Vec<String>, PmToolError>> {
        Box::pin(self.collect_digest(query))
    }

    fn start_af_run(
        &self,
        run: PmStartRun,
    ) -> BoxBackendFuture<'_, Result<PmStartedRun, PmToolError>> {
        Box::pin(async move { self.start_claimed_slice(&run, None).await })
    }

    fn start_af_run_checked(
        &self,
        run: PmStartRun,
        turn_closed: Arc<std::sync::atomic::AtomicBool>,
    ) -> BoxBackendFuture<'_, Result<PmStartedRun, PmToolError>> {
        Box::pin(async move {
            ensure_pm_turn_open(Some(turn_closed.as_ref()))?;
            self.start_claimed_slice(&run, Some(turn_closed.as_ref()))
                .await
        })
    }

    fn workflow_check(
        &self,
        composition: String,
        worker_provider: String,
    ) -> BoxBackendFuture<'_, Result<PlanComposition, PmToolError>> {
        Box::pin(async move { self.check_workflow(&composition, &worker_provider).await })
    }

    fn check_team_composition_pin(&self) -> BoxBackendFuture<'_, Result<(), PmToolError>> {
        Box::pin(async move { self.check_default_workflow().await })
    }

    fn admit(&self, request: PmAdmission) -> BoxBackendFuture<'_, PmAdmissionVerdict> {
        Box::pin(async move {
            let rt = self.state.orchestration();
            let submitted = tracked_slice_runs(rt, &self.db, &request.project_id).await;
            let mut snapshots = capacity_snapshots_from_fleet(rt, &submitted);
            match run_db(&self.db, DeskDb::active_pm_work_sessions).await {
                Ok(sessions) => snapshots.push(work_session_snapshot(sessions)),
                Err(err) => return work_count_unknown(&err),
            }
            admission_to_pm(admit_pm_slice(
                rt,
                &snapshots,
                &request.project_id,
                &request.provider,
            ))
        })
    }

    fn admit_start(
        &self,
        request: PmAdmission,
    ) -> BoxBackendFuture<'_, (PmAdmissionVerdict, Option<StartPermit>)> {
        Box::pin(async move {
            let start = QueuedAdmission {
                request_id: request.request_id,
                provider: request.provider,
            };
            match admit_slice_start(
                self.state.orchestration(),
                &self.db,
                &self.data_dir,
                &request.project_id,
                &start,
            )
            .await
            {
                Ok((verdict, permit)) => (admission_to_pm(verdict), permit),
                Err(err) => (work_count_unknown(&err), None),
            }
        })
    }

    fn message_session(
        &self,
        message: PmMessage,
    ) -> BoxBackendFuture<'_, Result<PmMessageReceipt, PmToolError>> {
        Box::pin(self.deliver_message(message))
    }

    fn plan_scope_check(
        &self,
        plan: PmPlanCheck,
    ) -> BoxBackendFuture<'_, Result<Vec<PmSliceVerdict>, PmToolError>> {
        Box::pin(self.check_plan(plan))
    }

    fn start_scope_check(
        &self,
        project_id: String,
        owned_paths: Vec<String>,
    ) -> BoxBackendFuture<'_, Result<PmSliceVerdict, PmToolError>> {
        Box::pin(self.check_start_scope(project_id, owned_paths))
    }

    fn notify_swarm_batch<'a>(
        &'a self,
        action: &'static str,
        plan_id: &'a str,
        plan_sha: &'a str,
        state: &'static str,
    ) -> BoxBackendFuture<'a, ()> {
        Box::pin(self.publish_swarm_batch_frame(action, plan_id, plan_sha, state))
    }

    fn plan_warnings(
        &self,
        providers: Vec<String>,
    ) -> BoxBackendFuture<'_, Vec<serde_json::Value>> {
        Box::pin(async move {
            PlanWarnings::new(&self.db, &self.data_dir, &self.project_id)
                .read(&providers)
                .await
        })
    }

    fn resolve_base_oid(&self) -> BoxBackendFuture<'_, Result<String, PmToolError>> {
        Box::pin(async move {
            let project_root = self.project_root().await?;
            tokio::task::spawn_blocking(move || {
                resolve_head_oid_with_timeout(&project_root, DEFAULT_STERILE_GIT_TIMEOUT)
            })
            .await
            .map_err(|_| {
                PmToolError::new("invalid_base_oid", "Failed to resolve project HEAD commit")
            })?
            .map_err(|_| {
                PmToolError::new(
                    "invalid_base_oid",
                    "Cannot resolve project HEAD commit; pass baseOid explicitly or initialize a git commit",
                )
            })
        })
    }

    fn work_tasks_enabled(&self) -> bool {
        crate::capability::pm_work_tasks_enabled_for_data_dir(Some(&self.data_dir))
    }

    fn settings_json(&self) -> serde_json::Value {
        af_desk_db::read_settings_json(&self.data_dir)
    }
}

fn build_batch_detail_view(
    project_id: &str,
    plan: &af_desk_db::PmSwarmPlan,
    body: &StoredPlanBody,
    slices: &[PmSwarmSlice],
    board: Option<&BoardSnapshot>,
    scope_measure: &super::scope_runtime::ProjectBoardScopeMeasurement,
    accepted: &HashSet<String>,
) -> serde_json::Value {
    let latest = latest_slices_by_ref(&plan.plan_id, slices);
    let mut slice_views = Vec::with_capacity(body.slices.len());
    let mut included_slice_ids = Vec::new();
    let mut excluded_cancelled_slice_ids = Vec::new();
    let mut running_slice_ids = Vec::new();
    let mut failed_slice_ids = Vec::new();
    let mut unknown_slice_ids = Vec::new();
    let scope_degraded = scope_measure.status.degraded.is_some();
    for planned in &body.slices {
        let Some((slice, attempts)) = latest.get(planned.slice_ref.as_str()).copied() else {
            continue;
        };
        let evidence = board.map(|b| find_board_evidence_for_slice(b, project_id, slice));
        let status = if accepted.contains(&slice.slice_id) {
            "done"
        } else {
            slice_board_status(slice, evidence.as_ref())
        };
        let (board_run, board_card) = match &evidence {
            Some(SliceBoardMatch::ConfirmedRun { run, card, .. }) => (*run, *card),
            _ => (None, None),
        };
        let run_key = slice
            .af_run_id
            .as_deref()
            .unwrap_or(slice.slice_id.as_str());
        let actual_changed_paths = if status == "cancelled" {
            Vec::new()
        } else {
            scope_measure
                .dirty_by_run
                .get(run_key)
                .cloned()
                .unwrap_or_default()
        };
        let slice_drifts: Vec<_> = scope_measure
            .status
            .scope_drift
            .iter()
            .filter(|d| {
                d.slice_id.as_deref() == Some(slice.slice_id.as_str()) || d.run_id == run_key
            })
            .cloned()
            .collect();
        let scope_matches_approved = !scope_degraded && slice_drifts.is_empty();
        let included_in_integration = matches!(status, "done" | "merged")
            && planned.work.uses_checks()
            && !scope_measure.status.completion_withheld
            && !scope_degraded
            && slice_drifts.is_empty();
        match status {
            "done" | "merged" => {
                if included_in_integration {
                    included_slice_ids.push(slice.slice_id.clone());
                }
            }
            "cancelled" => excluded_cancelled_slice_ids.push(slice.slice_id.clone()),
            "failed" | "withdrawn" => failed_slice_ids.push(slice.slice_id.clone()),
            "unknown" => unknown_slice_ids.push(slice.slice_id.clone()),
            "running" => running_slice_ids.push(slice.slice_id.clone()),
            _ => {}
        }
        let retryable = plan.approved_at.is_some()
            && match status {
                "failed" | "withdrawn" => true,
                "unknown" => matches!(evidence, Some(SliceBoardMatch::ConfirmedAbsent)),
                _ => false,
            };
        let mut slice_view = json!({
            "ref": planned.slice_ref,
            "sliceId": slice.slice_id,
            "attemptCount": attempts,
            "state": slice.state.as_str(),
            "status": status,
            "task": planned.task,
            "ownedPaths": planned.owned_paths,
            "acceptanceCommand": planned.acceptance_command,
            "provider": slice.pinned_provider,
            "model": slice.pinned_model,
            "observedModel": board_run.and_then(|r| r.model_observed.as_deref()),
            "modelObservationStatus": slice.model_observation_status,
            "effort": slice.pinned_effort,
            "composition": planned.composition,
            "afRunId": slice.af_run_id,
            "boardProvider": board_run
                .and_then(|r| r.provider.as_deref())
                .or_else(|| board_card.and_then(|c| c.provider.as_deref())),
            "boardCardState": board_run
                .and_then(|r| r.card_state.as_deref())
                .or_else(|| board_card.map(|c| c.card_state.as_str())),
            "boardDesired": board_run.and_then(|r| r.desired.as_deref()),
            "completedAt": board_run.and_then(|r| r.completed_at.as_deref()),
            "declaredOwnedPaths": planned.owned_paths,
            "actualChangedPaths": actual_changed_paths,
            "scopeMatchesApproved": scope_matches_approved,
            "scopeDrift": slice_drifts,
            "includedInIntegration": included_in_integration,
            "retryable": retryable,
        });
        if body.has_work_fields() {
            slice_view["kind"] = json!(planned.work.kind);
            slice_view["title"] = json!(planned.work.title);
            slice_view["completion"] = json!(planned.work.completion);
            slice_view["dependsOn"] = json!(planned.work.depends_on);
            if !planned.work.requires_full_results.is_empty() {
                slice_view["requiresFullResults"] = json!(planned.work.requires_full_results);
            }
        }
        slice_views.push(slice_view);
    }
    let integration_ready = plan.approved_at.is_some()
        && !scope_measure.status.completion_withheld
        && !scope_degraded
        && scope_measure.status.scope_drift.is_empty()
        && unknown_slice_ids.is_empty()
        && failed_slice_ids.is_empty()
        && running_slice_ids.is_empty()
        && !included_slice_ids.is_empty();
    let batch_state = if plan.consumed_at.is_none() {
        "proposed"
    } else if plan.approved_at.is_none() {
        "rejected"
    } else if scope_measure.status.completion_withheld
        || scope_degraded
        || !scope_measure.status.scope_drift.is_empty()
    {
        "conflict"
    } else if !failed_slice_ids.is_empty() || !unknown_slice_ids.is_empty() {
        "partial_failure"
    } else if integration_ready || (!body.slices.is_empty() && accepted.len() == body.slices.len())
    {
        "completed"
    } else {
        "active"
    };
    json!({
        "batchId": plan.plan_id,
        "planSha": plan.plan_sha,
        "state": batch_state,
        "baseOid": body.base_oid,
        "boardAvailable": board.is_some(),
        "approvedAt": plan.approved_at,
        "consumedAt": plan.consumed_at,
        "createdAt": plan.created_at,
        "updatedAt": plan.updated_at,
        "slices": slice_views,
        "scope": {
            "conflicts": scope_measure.status.conflicts,
            "scopeDrift": scope_measure.status.scope_drift,
            "completionWithheld": scope_measure.status.completion_withheld,
            "degraded": scope_measure.status.degraded,
        },
        "integration": {
            "ready": integration_ready,
            "completionWithheld": scope_measure.status.completion_withheld,
            "includedSliceIds": included_slice_ids,
            "excludedCancelledSliceIds": excluded_cancelled_slice_ids,
            "runningSliceIds": running_slice_ids,
            "failedSliceIds": failed_slice_ids,
            "unknownSliceIds": unknown_slice_ids,
        }
    })
}

/// Running per-turn `afdesk_pm` server; dropping it ends the turn's tool access.
pub struct PmTurnMcp {
    handle: PmMcpHandle,
}

impl PmTurnMcp {
    /// Returns the provider-neutral attachment for `ReadOnlyMcpAttachment::pm_swarm`.
    pub fn attachment(&self) -> PmSwarmMcpAttachment {
        let attachment = self.handle.attachment();
        PmSwarmMcpAttachment {
            url: attachment.url,
            token: attachment.token,
            server_name: attachment.server_name,
            allowed_tool_names: attachment.allowed_tool_names,
            mcp_config_path: attachment.mcp_config_path,
        }
    }
}

pub use crate::role_turn_types::PmTurnSpec;

fn ensure_pm_turn_open(
    turn_closed: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(), PmToolError> {
    if turn_closed.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
        return Err(PmToolError::new(
            "turn_ended",
            "This turn has already ended. Tool call rejected.",
        ));
    }
    Ok(())
}

impl PmTurnHandle for PmTurnMcp {
    fn pm_swarm_attachment(&self) -> PmSwarmMcpAttachment {
        self.attachment()
    }

    fn close(&self) {
        self.handle.close();
    }

    fn closed_flag(&self) -> Option<Arc<std::sync::atomic::AtomicBool>> {
        Some(self.handle.closed_flag())
    }
}

pub async fn start_pm_turn_mcp(
    db: &Arc<DeskDb>,
    state: &Arc<SessionRuntimeState>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    spec: PmTurnSpec<'_>,
    inbox: &'static dyn SessionInboxHost,
) -> Option<PmTurnMcp> {
    let PmTurnSpec {
        session,
        turn_wake,
        provider,
        read_budget,
    } = spec;
    if !crate::providers::read_only_supported(Some(data_dir), provider) || is_class_b_off() {
        return None;
    }
    let TurnWake {
        grant,
        user_turn_id,
    } = turn_wake?.clone();
    let target = RoleTarget::from_session(&session.role, session.project_id.as_deref())?;
    let project_id = target
        .project_id()
        .unwrap_or(GLOBAL_ROLE_PROJECT)
        .to_owned();
    if grant.target() != &target {
        return None;
    }
    let backend = Arc::new(DeskPmBackend::new(
        Arc::clone(db),
        Arc::clone(state),
        Arc::clone(realtime),
        data_dir.to_path_buf(),
        project_id.clone(),
        session.id.clone(),
        inbox,
    ));
    let turn = PmMcpTurn {
        grant,
        session_id: session.id.clone(),
        project_id,
        user_turn_id,
        db: Arc::clone(db),
        backend,
        read_budget,
    };
    let handle = match target {
        RoleTarget::Pm(_) => start_pm_mcp_server(turn).await,
        RoleTarget::Orchestrator => {
            super::pm_mcp::start_home_mcp_server(
                turn,
                inbox.home_wake_port(state, db, realtime, data_dir),
            )
            .await
        }
    }
    .ok()?;
    if provider.skill_transport() == crate::providers::SkillTransport::StdioConfig {
        let dir = crate::workspace_isolation::ensure_isolated_mcp_tmp_dir().ok()?;
        handle.write_claude_mcp_config(&dir).ok()?;
    }
    Some(PmTurnMcp { handle })
}

pub use crate::role_turn_types::RoleTurnExtras;

#[cfg(test)]
mod tests {
    use super::super::fair_limits::FairLimitsConfig;
    use super::super::fleet_projector::{
        FleetProjectorConfig, ProjectFetchError, ProjectPollResult,
    };
    use super::super::wake_coalesce::WakeCoalesceConfig;
    use super::*;
    use crate::features::af_cli::attach_plan::BoardProject;
    use crate::features::af_cli::cli::ScopeExecRole;
    use crate::limit_resume::{LimitResumeQueue, LimitResumeRuntime};
    use crate::providers::SupportedProvider;
    use af_desk_db::limit_resume::{
        LimitFailure, LimitResumeRequest, LimitResumeTarget, USAGE_LIMIT_CODE,
    };
    use af_desk_db::write_sessions::{FailSessionTurnParams, TurnOrigin};
    use af_desk_db::{UsageInitiatorKind, WorkCompletion};

    fn project(id: &str, card_key: &str, run: &str) -> BoardProject {
        BoardProject {
            id: id.to_string(),
            cards: vec![BoardCard {
                key: card_key.to_string(),
                card_state: "WORKING".to_string(),
                run: Some(run.to_string()),
                ..BoardCard::default()
            }],
            runs: vec![BoardRun {
                run: run.to_string(),
                ..BoardRun::default()
            }],
            ..BoardProject::default()
        }
    }

    #[test]
    fn role_scope_exec_args_wrap_only_on_linux() {
        let args = vec!["-p".to_string(), "task".to_string()];
        let provider = Path::new("/bin/claude");
        assert_eq!(
            role_scope_exec_args(true, ScopeExecRole::Pm, "proj-1", provider, &args),
            Some(
                [
                    "scope",
                    "exec",
                    "--role",
                    "pm",
                    "--project",
                    "proj-1",
                    "--",
                    "/bin/claude",
                    "-p",
                    "task"
                ]
                .map(str::to_string)
                .to_vec()
            )
        );
        assert_eq!(
            role_scope_exec_args(false, ScopeExecRole::Pm, "proj-1", provider, &args),
            None
        );
        assert_eq!(
            role_scope_exec_args(true, ScopeExecRole::Pm, "  ", provider, &args),
            None
        );
    }

    #[test]
    fn role_scope_exec_is_unavailable_off_linux_and_for_worker_roles() {
        let dir = std::env::temp_dir();
        let provider = Path::new("/bin/claude");
        assert!(RoleScopeExec::for_session(false, &dir, "pm", Some("p"), provider).is_none());
        assert!(RoleScopeExec::for_session(true, &dir, "worker", Some("p"), provider).is_none());
        assert!(RoleScopeExec::for_session(true, &dir, "pm", None, provider).is_none());
    }

    #[test]
    fn card_lookup_scopes_to_the_pm_project() {
        let board = BoardSnapshot {
            projects: vec![
                project("p1", "card:c1", "r1"),
                project("p2", "card:c2", "r2"),
            ],
        };
        assert!(matches!(
            lookup_card(&board, "p1", "c1"),
            CardLookup::InProject { .. }
        ));
        assert!(matches!(
            lookup_card(&board, "p1", "r1"),
            CardLookup::InProject { .. }
        ));
        assert!(matches!(
            lookup_card(&board, "p1", "c2"),
            CardLookup::OtherProject
        ));
        assert!(matches!(
            lookup_card(&board, "p1", "nope"),
            CardLookup::Missing
        ));
    }

    #[test]
    fn global_hold_is_rejected_and_capacity_is_deferred() {
        assert!(matches!(
            admission_to_pm(AdmissionVerdict::Allowed),
            PmAdmissionVerdict::Admitted
        ));
        assert!(matches!(
            admission_to_pm(AdmissionVerdict::Denied(GateDenyReason::GlobalHoldActive)),
            PmAdmissionVerdict::Rejected { .. }
        ));
        assert!(matches!(
            admission_to_pm(AdmissionVerdict::Denied(
                GateDenyReason::GlobalCapacityFull { used: 3, cap: 3 }
            )),
            PmAdmissionVerdict::Deferred { .. }
        ));
    }

    fn runtime_with(
        provider_caps: &[(&str, usize)],
        class_b_off: bool,
        live_runs: &[&str],
    ) -> OrchestrationRuntime {
        let fair = FairLimitsConfig {
            max_global_live_runs: 0,
            default_provider_cap: 0,
            provider_caps: provider_caps
                .iter()
                .map(|(name, cap)| ((*name).to_string(), *cap))
                .collect(),
            default_project_max_live_runs: 0,
            class_b_off,
        };
        let rt = OrchestrationRuntime::new(
            fair,
            WakeCoalesceConfig::default(),
            FleetProjectorConfig::default(),
        );
        rt.fleet.with_projector(|p| {
            p.register_project("p1".to_string(), Instant::now());
            p.apply_poll_result(
                "p1",
                ProjectPollResult::Ok(ProjectBoardSnapshot {
                    project_id: "p1".to_string(),
                    live_runs: live_runs.len(),
                    queued_runs: 0,
                    live_run_refs: live_refs(live_runs),
                    exceptions: Vec::new(),
                    run_identities: BTreeMap::new(),
                }),
                Instant::now(),
            );
        });
        rt
    }

    use super::super::fleet_projector::LiveRunRef;

    fn live_refs(runs: &[&str]) -> Vec<LiveRunRef> {
        runs.iter()
            .map(|run| LiveRunRef {
                run_id: (*run).to_string(),
                request_id: None,
                waiting: af_factory_core::WaitingKind::None,
            })
            .collect()
    }

    fn two_claude_submitted() -> BTreeMap<String, BTreeMap<String, String>> {
        BTreeMap::from([(
            "p1".to_string(),
            BTreeMap::from([
                ("r-1".to_string(), "claude".to_string()),
                ("r-2".to_string(), "claude".to_string()),
            ]),
        )])
    }

    #[test]
    fn live_runs_are_attributed_to_submitted_slice_providers_for_provider_caps() {
        let rt = runtime_with(&[("claude", 2)], false, &["r-1", "r-2"]);
        let snapshots = capacity_snapshots_from_fleet(&rt, &two_claude_submitted());
        assert_eq!(
            snapshots[0]
                .live_runs
                .iter()
                .map(|run| (run.run_id.as_str(), run.provider.as_str()))
                .collect::<Vec<_>>(),
            [("r-1", "claude"), ("r-2", "claude")]
        );
        assert!(matches!(
            admission_to_pm(admit_pm_slice(&rt, &snapshots, "p1", "claude")),
            PmAdmissionVerdict::Deferred { .. }
        ));
        assert!(matches!(
            admission_to_pm(admit_pm_slice(&rt, &snapshots, "p1", "codex")),
            PmAdmissionVerdict::Admitted
        ));
    }

    #[test]
    fn ended_past_slices_and_unmatched_live_runs_are_never_attributed_by_position() {
        let rt = runtime_with(&[("claude", 2)], false, &["r-live", "r-foreign"]);
        let submitted = BTreeMap::from([(
            "p1".to_string(),
            BTreeMap::from([
                ("r-ended".to_string(), "claude".to_string()),
                ("r-live".to_string(), "codex".to_string()),
            ]),
        )]);
        let snapshots = capacity_snapshots_from_fleet(&rt, &submitted);
        assert_eq!(
            snapshots[0]
                .live_runs
                .iter()
                .map(|run| (run.run_id.as_str(), run.provider.as_str()))
                .collect::<Vec<_>>(),
            [("r-live", "codex"), ("r-foreign", UNATTRIBUTED_PROVIDER)]
        );
        assert!(admit_pm_slice(&rt, &snapshots, "p1", "claude").is_allowed());
    }

    #[test]
    fn provider_caps_pass_through_under_class_b_off_and_unmatched_runs_stay_unattributed() {
        let off = runtime_with(&[("claude", 2)], true, &["r-1", "r-2"]);
        let snapshots = capacity_snapshots_from_fleet(&off, &two_claude_submitted());
        assert!(matches!(
            admission_to_pm(admit_pm_slice(&off, &snapshots, "p1", "claude")),
            PmAdmissionVerdict::Admitted
        ));
        let on = runtime_with(&[("claude", 2)], false, &["r-1", "r-2"]);
        let unmatched = capacity_snapshots_from_fleet(&on, &BTreeMap::new());
        assert!(
            unmatched[0]
                .live_runs
                .iter()
                .all(|run| run.provider == UNATTRIBUTED_PROVIDER)
        );
        assert!(admit_pm_slice(&on, &unmatched, "p1", "claude").is_allowed());
    }

    const OTHER: &str = "another-provider";

    fn every_provider() -> Vec<String> {
        SupportedProvider::ALL
            .iter()
            .map(|provider| provider.id().to_string())
            .chain(["never-seen-provider".to_string()])
            .collect()
    }

    fn board(project_id: &str, runs: &[(&str, &str)]) -> ProjectBoardSnapshot {
        ProjectBoardSnapshot {
            project_id: project_id.to_string(),
            live_runs: runs.len(),
            queued_runs: 0,
            live_run_refs: runs
                .iter()
                .map(|(run, request)| LiveRunRef {
                    run_id: (*run).to_string(),
                    request_id: Some((*request).to_string()),
                    waiting: af_factory_core::WaitingKind::None,
                })
                .collect(),
            exceptions: Vec::new(),
            run_identities: BTreeMap::new(),
        }
    }

    fn poll(rt: &OrchestrationRuntime, project_id: &str, runs: &[(&str, &str)]) {
        rt.fleet.with_projector(|p| {
            p.register_project(project_id.to_string(), Instant::now());
            p.apply_poll_result(
                project_id,
                ProjectPollResult::Ok(board(project_id, runs)),
                Instant::now(),
            );
        });
    }

    struct FixedBoard(Option<ProjectBoardSnapshot>);

    impl ProjectSnapshotFetcher for FixedBoard {
        fn fetch_project_snapshot<'a>(
            &'a self,
            _project_id: String,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<ProjectBoardSnapshot, ProjectFetchError>> + Send + 'a>,
        > {
            let board = self.0.clone();
            Box::pin(async move {
                board.ok_or_else(|| ProjectFetchError::CommandFailed("unreadable".to_string()))
            })
        }
    }

    fn ended_start(rt: &OrchestrationRuntime) {
        let (_, permit) = start(rt, "p1", "q1", OTHER);
        rt.fair
            .with_scheduler(|scheduler| scheduler.settle_start("p1", "q1", Some("r-1")));
        drop(permit);
    }

    pub fn start(
        rt: &OrchestrationRuntime,
        project_id: &str,
        request_id: &str,
        provider: &str,
    ) -> (AdmissionVerdict, Option<StartPermit>) {
        let request = QueuedAdmission {
            request_id: request_id.to_string(),
            provider: provider.to_string(),
        };
        reserve_pm_start(rt, project_id, &request, || {
            fleet_capacity_snapshots(rt, &BTreeMap::new())
        })
    }

    fn capped_runtime(global: usize, provider: usize, project: usize) -> OrchestrationRuntime {
        let rt = OrchestrationRuntime::new(
            FairLimitsConfig {
                max_global_live_runs: global,
                default_provider_cap: provider,
                default_project_max_live_runs: project,
                ..FairLimitsConfig::default()
            },
            WakeCoalesceConfig::default(),
            FleetProjectorConfig::default(),
        );
        poll(&rt, "p1", &[]);
        poll(&rt, "p2", &[]);
        rt
    }

    #[test]
    fn runs_waiting_for_a_person_backoff_or_ci_leave_their_slot() {
        use af_factory_core::WaitingKind as Board;
        for (waiting, allowed) in [
            (Board::Human, true),
            (Board::ProviderBackoff, true),
            (Board::Ci, true),
            (Board::Controller, false),
            (Board::None, false),
        ] {
            let rt = capped_runtime(1, 0, 0);
            rt.fleet.with_projector(|p| {
                p.apply_poll_result(
                    "p1",
                    ProjectPollResult::Ok(ProjectBoardSnapshot {
                        project_id: "p1".to_string(),
                        live_runs: 1,
                        queued_runs: 0,
                        live_run_refs: vec![LiveRunRef {
                            run_id: "r-1".to_string(),
                            request_id: None,
                            waiting,
                        }],
                        exceptions: Vec::new(),
                        run_identities: BTreeMap::new(),
                    }),
                    Instant::now(),
                );
            });
            assert_eq!(start(&rt, "p2", "q", OTHER).0.is_allowed(), allowed);
        }
    }

    #[test]
    fn degraded_project_live_host_children_count_against_global_and_provider_caps() {
        let rt = capped_runtime(1, 1, 0);
        rt.fleet.with_projector(|p| {
            p.apply_poll_result("p1", ProjectPollResult::TimedOut, Instant::now());
        });
        let child = rt.fair.track_host_live_child(
            "r-live".to_string(),
            "p1".to_string(),
            None,
            4242,
            "claude".to_string(),
        );

        let snapshots = capacity_snapshots_from_fleet(&rt, &BTreeMap::new());
        let p1 = snapshots
            .iter()
            .find(|snap| snap.project_id == "p1")
            .expect("p1 snapshot");
        assert_eq!(p1.health, ProjectHealth::Stale);
        assert_eq!(p1.host_live_children.len(), 1);
        assert_eq!(p1.host_live_children[0].provider, "claude");
        assert_eq!(
            start(&rt, "p2", "q-global", "claude").0,
            AdmissionVerdict::Denied(GateDenyReason::GlobalCapacityFull { used: 1, cap: 1 })
        );

        let rt_prov = capped_runtime(4, 1, 0);
        rt_prov.fleet.with_projector(|p| {
            p.apply_poll_result("p1", ProjectPollResult::TimedOut, Instant::now());
        });
        let child_prov = rt_prov.fair.track_host_live_child(
            "r-live".to_string(),
            "p1".to_string(),
            None,
            4243,
            "claude".to_string(),
        );
        assert_eq!(
            start(&rt_prov, "p2", "q-claude", "claude").0,
            AdmissionVerdict::Denied(GateDenyReason::ProviderCapacityFull {
                provider: "claude".to_string(),
                used: 1,
                cap: 1,
            })
        );
        assert!(start(&rt_prov, "p2", "q-codex", "codex").0.is_allowed());

        drop(child);
        drop(child_prov);
        assert!(start(&rt, "p2", "q-after-exit", "claude").0.is_allowed());
        assert!(
            start(&rt_prov, "p2", "q-after-exit", "claude")
                .0
                .is_allowed()
        );
    }

    #[test]
    fn unfinished_starts_count_toward_the_global_and_provider_caps_only() {
        for provider in every_provider() {
            let rt = capped_runtime(2, 0, 1);
            let (first, _first) = start(&rt, "p1", "q1", &provider);
            let (second, _second) = start(&rt, "p1", "q2", &provider);
            assert!(first.is_allowed());
            assert!(second.is_allowed(), "af enforces the project cap itself");
            assert_eq!(
                start(&rt, "p2", "q3", OTHER).0,
                AdmissionVerdict::Denied(GateDenyReason::GlobalCapacityFull { used: 2, cap: 2 })
            );

            let rt = capped_runtime(0, 1, 0);
            let (first, _first) = start(&rt, "p1", "q1", &provider);
            assert!(first.is_allowed());
            assert_eq!(
                start(&rt, "p2", "q2", &provider).0,
                AdmissionVerdict::Denied(GateDenyReason::ProviderCapacityFull {
                    provider: provider.clone(),
                    used: 1,
                    cap: 1
                })
            );
            assert!(start(&rt, "p2", "q3", OTHER).0.is_allowed());
        }
    }

    #[test]
    fn default_limits_give_every_provider_the_same_slots_without_quota_or_price_data() {
        for provider in every_provider() {
            let rt = OrchestrationRuntime::new(
                FairLimitsConfig::default(),
                WakeCoalesceConfig::default(),
                FleetProjectorConfig::default(),
            );
            poll(&rt, "p1", &[("r-provider-unknown", "q-provider-unknown")]);
            let started: Vec<_> = (1..=6)
                .map(|n| start(&rt, "p1", &format!("q{n}"), &provider))
                .collect();
            assert!(started.iter().all(|(verdict, _)| verdict.is_allowed()));
            assert_eq!(
                start(&rt, "p1", "q7", &provider).0,
                AdmissionVerdict::Denied(GateDenyReason::ProviderCapacityFull {
                    provider: provider.clone(),
                    used: 6,
                    cap: 6
                })
            );
            let (eighth, _eighth) = start(&rt, "p1", "q8", OTHER);
            assert!(eighth.is_allowed());
            assert_eq!(
                start(&rt, "p1", "q9", OTHER).0,
                AdmissionVerdict::Denied(GateDenyReason::GlobalCapacityFull { used: 8, cap: 8 })
            );
        }
    }

    #[test]
    fn failed_start_returns_its_slot_only_after_every_holder_of_the_request_is_gone() {
        let rt = capped_runtime(1, 0, 0);
        let (first, permit) = start(&rt, "p1", "q1", OTHER);
        assert!(first.is_allowed());
        let (repeated, repeated_permit) = start(&rt, "p1", "q1", OTHER);
        assert!(repeated.is_allowed());
        assert!(!start(&rt, "p2", "q2", OTHER).0.is_allowed());
        drop(permit);
        assert!(!start(&rt, "p2", "q2", OTHER).0.is_allowed());
        drop(repeated_permit);
        assert!(start(&rt, "p2", "q2", OTHER).0.is_allowed());
    }

    #[tokio::test]
    async fn ended_start_holds_its_slot_only_while_the_board_confirms_its_run() {
        for (read, blocked) in [
            (Some(board("p1", &[("r-1", "q1")])), true),
            (Some(board("p1", &[("r-9", "q9")])), false),
            (None, false),
        ] {
            let rt = capped_runtime(1, 0, 0);
            ended_start(&rt);
            assert!(!start(&rt, "p2", "q2", OTHER).0.is_allowed());
            let released =
                release_ended_starts(&rt, &FixedBoard(read), Duration::from_secs(1)).await;
            assert_eq!(released, !blocked);
            assert_eq!(start(&rt, "p2", "q2", OTHER).0.is_allowed(), !blocked);
        }
    }

    #[tokio::test]
    async fn start_dropped_during_its_call_holds_the_slot_until_the_board_answers() {
        for provider in every_provider() {
            for (read, blocked) in [
                (board("p1", &[("r-1", "af-request")]), true),
                (board("p1", &[]), false),
            ] {
                let rt = capped_runtime(1, 0, 0);
                let (_, permit) = start(&rt, "p1", "q1", &provider);
                rt.fair
                    .with_scheduler(|s| s.open_start_call("p1", "q1", "af-request"));
                drop(permit);
                assert!(!start(&rt, "p2", "q2", &provider).0.is_allowed());
                let fetcher = FixedBoard(Some(read));
                release_ended_starts(&rt, &fetcher, Duration::from_secs(1)).await;
                assert_eq!(start(&rt, "p2", "q2", &provider).0.is_allowed(), !blocked);
            }

            let rt = capped_runtime(1, 0, 0);
            let (_, permit) = start(&rt, "p1", "q1", &provider);
            rt.fair.with_scheduler(|s| {
                s.open_start_call("p1", "q1", "af-request");
                s.close_start_call("p1", "q1");
            });
            drop(permit);
            assert!(start(&rt, "p2", "q2", &provider).0.is_allowed());
        }
    }

    #[tokio::test]
    async fn start_called_again_after_a_dropped_call_keeps_its_slot_while_it_runs() {
        for provider in every_provider() {
            let rt = capped_runtime(1, 0, 0);
            let (_, dropped) = start(&rt, "p1", "q1", &provider);
            rt.fair
                .with_scheduler(|s| s.open_start_call("p1", "q1", "af-request"));
            drop(dropped);

            let (again, running) = start(&rt, "p1", "q1", &provider);
            assert!(again.is_allowed());
            let empty = FixedBoard(Some(board("p1", &[])));
            assert!(!release_ended_starts(&rt, &empty, Duration::from_secs(1)).await);
            assert!(
                !rt.fair
                    .with_scheduler(|s| s.release_ended_start("p1", "q1"))
            );
            assert!(!start(&rt, "p2", "q2", &provider).0.is_allowed());

            drop(running);
            assert!(release_ended_starts(&rt, &empty, Duration::from_secs(1)).await);
            assert!(start(&rt, "p2", "q2", &provider).0.is_allowed());
        }
    }

    #[test]
    fn same_request_id_in_two_projects_takes_two_slots() {
        for provider in every_provider() {
            let rt = capped_runtime(1, 0, 0);
            let (first, permit) = start(&rt, "p1", "same", &provider);
            assert!(first.is_allowed());
            assert!(!start(&rt, "p2", "same", &provider).0.is_allowed());
            drop(permit);
            assert!(start(&rt, "p2", "same", &provider).0.is_allowed());

            let rt = capped_runtime(2, 0, 0);
            let (_, first) = start(&rt, "p1", "same", &provider);
            let (_, second) = start(&rt, "p2", "same", &provider);
            assert!(!start(&rt, "p2", "other", &provider).0.is_allowed());
            drop(first);
            assert!(start(&rt, "p2", "other", &provider).0.is_allowed());
            drop(second);

            let rt = capped_runtime(3, 0, 0);
            poll(&rt, "p1", &[("r-1", "same")]);
            let (_, _held) = start(&rt, "p2", "same", &provider);
            let boards = capacity_snapshots_from_fleet(&rt, &BTreeMap::new());
            let summary = rt.fair.with_scheduler(|s| s.summarize(&boards));
            assert_eq!((summary.active_reservations, summary.global_usage), (1, 2));
        }
    }

    #[tokio::test]
    async fn queued_slice_passes_the_same_caps_as_a_first_start() {
        for provider in every_provider() {
            for (global, per_provider) in [(1, 0), (0, 1)] {
                let rt = capped_runtime(global, per_provider, 0);
                let db = Arc::new(DeskDb::open_in_memory(None).expect("db"));
                let mut slice = approved_plan_slice("queued");
                slice.project_id = "p1".to_string();
                slice.pinned_provider.clone_from(&provider);
                let admit = || admit_queued_slice(&rt, &db, Path::new("/nonexistent"), &slice);

                let (_, other) = start(&rt, "p2", "q2", &provider);
                assert!(admit().await.is_none());
                drop(other);

                let slot = admit().await.expect("a slot is free");
                assert!(!start(&rt, "p2", "q2", &provider).0.is_allowed());
                slot.close_call();
                drop(slot);
                assert!(start(&rt, "p2", "q2", &provider).0.is_allowed());

                let slot = admit().await.expect("the slot came back");
                slot.settle(Some("r-queued"));
                drop(slot);
                assert!(!start(&rt, "p2", "q2", &provider).0.is_allowed());
            }
        }
    }

    #[test]
    fn ended_start_shown_on_the_board_follows_the_board_from_then_on() {
        let rt = capped_runtime(1, 0, 0);
        ended_start(&rt);
        poll(&rt, "p1", &[("r-1", "q1")]);
        assert!(!start(&rt, "p2", "q2", OTHER).0.is_allowed());
        poll(&rt, "p1", &[]);
        assert!(start(&rt, "p2", "q2", OTHER).0.is_allowed());
    }

    #[test]
    fn ended_start_keeps_its_provider_while_the_board_cannot_name_one() {
        for provider in every_provider() {
            let rt = capped_runtime(2, 1, 0);
            let (_, permit) = start(&rt, "p1", "q1", &provider);
            rt.fair
                .with_scheduler(|scheduler| scheduler.settle_start("p1", "q1", None));
            drop(permit);
            poll(&rt, "p1", &[("r-1", "q1")]);
            for _ in 0..2 {
                assert_eq!(
                    start(&rt, "p2", "q2", &provider).0,
                    AdmissionVerdict::Denied(GateDenyReason::ProviderCapacityFull {
                        provider: provider.clone(),
                        used: 1,
                        cap: 1
                    })
                );
            }
            assert!(start(&rt, "p2", "q3", OTHER).0.is_allowed());
            poll(&rt, "p1", &[]);
            assert!(start(&rt, "p2", "q2", &provider).0.is_allowed());
        }
    }

    #[test]
    fn start_already_shown_on_the_board_is_counted_once_under_its_provider() {
        let rt = capped_runtime(2, 0, 0);
        let (_, _permit) = start(&rt, "p1", "q1", OTHER);
        rt.fair
            .with_scheduler(|scheduler| scheduler.open_start_call("p1", "q1", "af-request"));
        poll(&rt, "p1", &[("r-1", "af-request")]);
        assert!(start(&rt, "p2", "q2", OTHER).0.is_allowed());

        let rt = capped_runtime(0, 1, 0);
        let (_, _permit) = start(&rt, "p1", "q1", OTHER);
        poll(&rt, "p1", &[("r-1", "q1")]);
        assert!(!start(&rt, "p2", "q2", OTHER).0.is_allowed());
    }

    #[test]
    fn class_b_off_records_no_start() {
        let off = runtime_with(&[(OTHER, 1)], true, &[]);
        let (first, first_permit) = start(&off, "p1", "q1", OTHER);
        let (second, second_permit) = start(&off, "p1", "q2", OTHER);
        assert!(first.is_allowed() && second.is_allowed());
        assert!(first_permit.is_none() && second_permit.is_none());
    }

    #[test]
    fn unreadable_other_project_never_blocks_a_start_but_the_target_does() {
        let rt = capped_runtime(8, 6, 2);
        rt.fleet.with_projector(|p| {
            p.register_project("never-read".to_string(), Instant::now());
            p.apply_poll_result("p2", ProjectPollResult::TimedOut, Instant::now());
        });
        assert!(start(&rt, "p1", "q1", OTHER).0.is_allowed());
        assert_eq!(
            start(&rt, "p2", "q2", OTHER).0,
            AdmissionVerdict::Denied(GateDenyReason::ProjectDegraded)
        );
    }

    fn slice(state: SliceState, run: Option<&str>, provider: &str) -> PmSwarmSlice {
        PmSwarmSlice {
            slice_id: format!("s-{}", run.unwrap_or("none")),
            project_id: "p1".to_string(),
            mode: af_desk_db::SliceMode::Single,
            state,
            provenance: af_desk_db::SliceProvenance::User,
            declared_owned_paths_json: "[]".to_string(),
            plan_id: None,
            plan_sha: None,
            authorized_estop_epoch: 0,
            start_attempted: true,
            request_id: "rq".to_string(),
            af_run_id: run.map(str::to_string),
            pinned_provider: provider.to_string(),
            pinned_model: "m".to_string(),
            pinned_effort: None,
            model_observation_status: "unobserved".to_string(),
            created_at: "t".to_string(),
            updated_at: "t".to_string(),
        }
    }

    #[test]
    fn submitted_slice_runs_keep_only_submitted_slices_that_hold_a_run_id() {
        let slices = [
            slice(SliceState::Submitted, Some("r-1"), "claude"),
            slice(SliceState::Submitted, None, "codex"),
            slice(SliceState::Approved, Some("r-2"), "codex"),
        ];
        assert_eq!(
            submitted_slice_runs(&slices),
            BTreeMap::from([("r-1".to_string(), "claude".to_string())])
        );
        let rt = OrchestrationRuntime::from_env();
        assert!(capacity_snapshots_from_fleet(&rt, &BTreeMap::new()).is_empty());
    }

    #[tokio::test]
    async fn tracked_slice_runs_batches_query_and_preserves_capacity_attribution() {
        use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use std::sync::atomic::{AtomicU64, Ordering};

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = OrchestrationRuntime::from_env();

        let selects = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&selects);
        db.with_conn(|conn| {
            conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                if matches!(ctx.action, AuthAction::Select) {
                    counter.fetch_add(1, Ordering::Relaxed);
                }
                Authorization::Allow
            }))?;
            Ok(())
        })
        .expect("authorizer");

        let empty = tracked_slice_runs(&rt, &db, WORK_SESSION_POOL).await;
        assert!(empty.is_empty());
        assert_eq!(selects.load(Ordering::Relaxed), 0);

        let dir_a = std::env::temp_dir().join(format!("af-pm-batch-a-{}", uuid::Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("af-pm-batch-b-{}", uuid::Uuid::new_v4()));
        let dir_c = std::env::temp_dir().join(format!("af-pm-batch-c-{}", uuid::Uuid::new_v4()));
        for d in [&dir_a, &dir_b, &dir_c] {
            std::fs::create_dir_all(d).expect("dir");
        }
        let (proj_a, _) = db
            .create_project(&json!({ "name": "pm-batch-a", "path": dir_a.to_string_lossy() }))
            .expect("proj a");
        let (proj_b, _) = db
            .create_project(&json!({ "name": "pm-batch-b", "path": dir_b.to_string_lossy() }))
            .expect("proj b");
        let (proj_c, _) = db
            .create_project(&json!({ "name": "pm-batch-c", "path": dir_c.to_string_lossy() }))
            .expect("proj c");

        let seed_submitted = |slice_id: &str,
                              pid: &str,
                              req: &str,
                              run: Option<&str>,
                              provider: &str| {
            let s = db
                .create_pm_swarm_slice(NewPmSwarmSlice {
                    slice_id: slice_id.to_string(),
                    project_id: pid.to_string(),
                    mode: SliceMode::Single,
                    provenance: SliceProvenance::User,
                    declared_owned_paths_json: "[]".to_string(),
                    plan_id: None,
                    plan_sha: None,
                    authorized_estop_epoch: 0,
                    request_id: req.to_string(),
                    pinned_provider: provider.to_string(),
                    pinned_model: "model-x".to_string(),
                    pinned_effort: None,
                })
                .expect("create slice");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE pm_swarm_slices SET state = 'submitted', af_run_id = ?2 WHERE slice_id = ?1",
                    af_desk_db::rusqlite::params![s.slice_id, run],
                )?;
                Ok(())
            })
            .expect("mark submitted");
        };

        seed_submitted("sl-a1", &proj_a.id, "req-a1", Some("run-a1"), "claude");
        seed_submitted("sl-a2", &proj_a.id, "req-a2", None, "codex");
        db.create_pm_swarm_slice(NewPmSwarmSlice {
            slice_id: "sl-a3".to_string(),
            project_id: proj_a.id.clone(),
            mode: SliceMode::Single,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: "[]".to_string(),
            plan_id: None,
            plan_sha: None,
            authorized_estop_epoch: 0,
            request_id: "req-a3".to_string(),
            pinned_provider: "codex".to_string(),
            pinned_model: "model-x".to_string(),
            pinned_effort: None,
        })
        .expect("draft slice");
        seed_submitted("sl-b1", &proj_b.id, "req-b1", Some("run-b1"), "codex");
        seed_submitted("sl-c1", &proj_c.id, "req-c1", Some("run-c1"), "gemini");

        rt.fleet.with_projector(|projector| {
            projector.register_project(proj_a.id.clone(), Instant::now());
        });

        let before = selects.load(Ordering::Relaxed);
        let tracked = tracked_slice_runs(&rt, &db, &proj_b.id).await;
        assert_eq!(selects.load(Ordering::Relaxed) - before, 1);

        let expected_a = submitted_slice_runs(&db.list_pm_swarm_slices(&proj_a.id).expect("a"));
        let expected_b = submitted_slice_runs(&db.list_pm_swarm_slices(&proj_b.id).expect("b"));
        assert_eq!(tracked.get(&proj_a.id), Some(&expected_a));
        assert_eq!(tracked.get(&proj_b.id), Some(&expected_b));
        assert!(!tracked.contains_key(&proj_c.id));

        for d in [dir_a, dir_b, dir_c] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[tokio::test]
    async fn resolve_tracked_slice_runs_with_fallback_isolates_per_project_errors() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let batch_calls = AtomicUsize::new(0);
        let project_calls = AtomicUsize::new(0);
        let empty = resolve_tracked_slice_runs_with_fallback(
            Vec::new(),
            |_| {
                batch_calls.fetch_add(1, Ordering::Relaxed);
                async { Ok::<_, &'static str>(BTreeMap::new()) }
            },
            |_| {
                project_calls.fetch_add(1, Ordering::Relaxed);
                async { Ok::<_, &'static str>(Vec::new()) }
            },
        )
        .await;
        assert!(empty.is_empty());
        assert_eq!(batch_calls.load(Ordering::Relaxed), 0);
        assert_eq!(project_calls.load(Ordering::Relaxed), 0);

        let expected_batch = BTreeMap::from([(
            "p1".to_string(),
            BTreeMap::from([("r-1".to_string(), "claude".to_string())]),
        )]);
        let batch_calls = AtomicUsize::new(0);
        let project_calls = AtomicUsize::new(0);
        let ok_result = resolve_tracked_slice_runs_with_fallback(
            vec!["p1".to_string(), "p2".to_string()],
            |_| {
                batch_calls.fetch_add(1, Ordering::Relaxed);
                let out = expected_batch.clone();
                async move { Ok::<_, &'static str>(out) }
            },
            |_| {
                project_calls.fetch_add(1, Ordering::Relaxed);
                async { Ok::<_, &'static str>(Vec::new()) }
            },
        )
        .await;
        assert_eq!(ok_result, expected_batch);
        assert_eq!(batch_calls.load(Ordering::Relaxed), 1);
        assert_eq!(project_calls.load(Ordering::Relaxed), 0);

        let batch_calls = AtomicUsize::new(0);
        let visited = std::sync::Mutex::new(Vec::new());
        let fallback_result = resolve_tracked_slice_runs_with_fallback(
            vec!["p1".to_string(), "p2".to_string(), "p3".to_string()],
            |_| {
                batch_calls.fetch_add(1, Ordering::Relaxed);
                async { Err::<BTreeMap<String, BTreeMap<String, String>>, _>("batch failed") }
            },
            |pid| {
                visited.lock().expect("visited").push(pid.clone());
                async move {
                    match pid.as_str() {
                        "p1" => Ok(vec![
                            slice(SliceState::Submitted, Some("r-1"), "claude"),
                            slice(SliceState::Submitted, None, "codex"),
                            slice(SliceState::Approved, Some("r-2"), "codex"),
                        ]),
                        "p2" => Err("project p2 failed"),
                        "p3" => Ok(vec![slice(SliceState::Submitted, Some("r-3"), "gemini")]),
                        _ => Err("unexpected project"),
                    }
                }
            },
        )
        .await;
        assert_eq!(batch_calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            *visited.lock().expect("visited"),
            vec!["p1".to_string(), "p2".to_string(), "p3".to_string()]
        );
        assert_eq!(
            fallback_result,
            BTreeMap::from([
                (
                    "p1".to_string(),
                    BTreeMap::from([("r-1".to_string(), "claude".to_string())]),
                ),
                (
                    "p3".to_string(),
                    BTreeMap::from([("r-3".to_string(), "gemini".to_string())]),
                ),
            ])
        );
    }

    fn pm_turn_fixture() -> (Arc<DeskDb>, af_desk_db::SessionRecord, String) {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        let dir = std::env::temp_dir().join(format!("af-pm-turn-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (project, _) = db
            .create_project(&json!({ "name": "pm-turn", "path": dir.to_string_lossy() }))
            .expect("project");
        let (session, _, _) = db
            .ensure_role_session_with_archived(
                "pm",
                Some(&project.id),
                false,
                &json!({}),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("pm session");
        (Arc::new(db), session, project.id)
    }

    async fn call_start_session(attachment: &PmSwarmMcpAttachment) -> serde_json::Value {
        let url = attachment.url.clone();
        let host = url
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let stream = tokio::net::TcpStream::connect(host.as_str())
            .await
            .expect("connect");
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
                .await
                .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "start_session",
                "arguments": {
                    "requestId": "req-grant-1",
                    "provider": "claude",
                    "model": "claude-sonnet-4-5",
                    "ownedPaths": ["src/a.rs"],
                    "prompt": "implement the change",
                },
            },
        });
        let request = http::Request::builder()
            .method("POST")
            .uri(url.as_str())
            .header("host", host)
            .header("authorization", format!("Bearer {}", attachment.token))
            .header("content-type", "application/json")
            .body(http_body_util::Full::new(bytes::Bytes::from(
                body.to_string(),
            )))
            .expect("request");
        let response = sender.send_request(request).await.expect("send");
        let raw = http_body_util::BodyExt::collect(response.into_body())
            .await
            .expect("body")
            .to_bytes();
        serde_json::from_slice(&raw).expect("json")
    }

    struct UnusedInbox;

    impl SessionInboxHost for UnusedInbox {
        fn home_wake_port(
            &self,
            _state: &Arc<SessionRuntimeState>,
            _db: &Arc<DeskDb>,
            _realtime: &Arc<Batch4State>,
            _data_dir: &Path,
        ) -> Box<dyn crate::orchestration::role_wake::HomeWakePort> {
            unreachable!("a PM turn does not open the home wake port")
        }

        fn deliver_user_message<'a>(
            &'a self,
            _state: &'a Arc<SessionRuntimeState>,
            _db: &'a Arc<DeskDb>,
            _realtime: &'a Arc<Batch4State>,
            _data_dir: &'a Path,
            _session_id: &'a str,
            _message: &'a str,
        ) -> crate::orchestration::role_wake::InboxDeliveryFuture<'a> {
            unreachable!("this test does not deliver messages")
        }
    }

    #[tokio::test]
    async fn pm_turn_serves_only_the_grant_delivered_with_the_turn() {
        use super::super::role_wake::{WakeOrigin, WakeProvenance, authorize_role_wake};

        let (db, session, project_id) = pm_turn_fixture();
        let state = Arc::new(crate::session_state::SessionRuntimeState::new(Arc::new(
            crate::runtime_state::BotRuntimeState::new(Arc::new(
                crate::runtime_state::ExecEnvState::default(),
            )),
        )));
        let realtime = Arc::new(Batch4State::default());
        let data_dir = std::env::temp_dir();
        let start = |wake: Option<TurnWake>| {
            let db = Arc::clone(&db);
            let state = Arc::clone(&state);
            let realtime = Arc::clone(&realtime);
            let session = session.clone();
            let data_dir = data_dir.clone();
            async move {
                start_pm_turn_mcp(
                    &db,
                    &state,
                    &realtime,
                    &data_dir,
                    PmTurnSpec {
                        session: &session,
                        turn_wake: wake.as_ref(),
                        provider: SupportedProvider::Codex,
                        read_budget: SharedReadBudget::default_turn(),
                    },
                    &UnusedInbox,
                )
                .await
            }
        };

        assert!(start(None).await.is_none());

        let grant = authorize_role_wake(
            &db,
            RoleTarget::Pm(project_id.clone()),
            WakeProvenance::TransitionNotice,
            WakeOrigin::Direct,
        )
        .expect("grant");
        let notice = start(Some(TurnWake {
            grant,
            user_turn_id: "turn-notice".to_string(),
        }))
        .await
        .expect("attachment for a granted turn");
        let reply = call_start_session(&notice.attachment()).await;
        assert_eq!(
            reply["result"]["structuredContent"]["error"]["code"], "provenance_not_user",
            "{reply}"
        );
        assert!(db.list_pm_swarm_slices(&project_id).unwrap().is_empty());
    }

    fn approved_plan_slice(slice_ref: &str) -> PmSwarmSlice {
        PmSwarmSlice {
            slice_id: format!("slice-{slice_ref}"),
            project_id: "proj-1".to_string(),
            mode: SliceMode::Plan,
            state: SliceState::Approved,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: "[\"src/a.rs\"]".to_string(),
            plan_id: Some("plan-1".to_string()),
            plan_sha: Some("sha-1".to_string()),
            authorized_estop_epoch: 1,
            start_attempted: false,
            request_id: plan_slice_request_id("plan-1", slice_ref, 0),
            af_run_id: None,
            pinned_provider: "claude".to_string(),
            pinned_model: "claude-sonnet-4-5".to_string(),
            pinned_effort: None,
            model_observation_status: "unobserved".to_string(),
            created_at: "2026-12-22T00:00:00Z".to_string(),
            updated_at: "2026-12-22T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn prepare_batch_dispatch_rejects_unapproved_or_mismatched_slices_before_dispatch() {
        let mut tasks = BTreeMap::new();
        tasks.insert("a".to_string(), "Task A".to_string());
        tasks.insert("b".to_string(), "Task B".to_string());

        let valid = vec![approved_plan_slice("a"), approved_plan_slice("b")];
        let prepared = prepare_batch_dispatch(&valid, "proj-1", "plan-1", "sha-1", &tasks)
            .expect("valid batch");
        assert_eq!(prepared.len(), 2);
        assert_eq!(prepared[0].1, "Task A");
        assert_eq!(prepared[1].1, "Task B");

        for state in [
            SliceState::Draft,
            SliceState::Scoped,
            SliceState::Submitting,
            SliceState::Submitted,
            SliceState::Unknown,
            SliceState::Withdrawn,
        ] {
            let mut second = approved_plan_slice("b");
            second.state = state;
            let err = prepare_batch_dispatch(
                &[approved_plan_slice("a"), second],
                "proj-1",
                "plan-1",
                "sha-1",
                &tasks,
            )
            .expect_err("unapproved slice must fail closed");
            assert_eq!(err.code, "plan_not_approved", "state={state:?}");
        }

        let mut single = approved_plan_slice("b");
        single.mode = SliceMode::Single;
        assert_eq!(
            prepare_batch_dispatch(
                &[approved_plan_slice("a"), single],
                "proj-1",
                "plan-1",
                "sha-1",
                &tasks
            )
            .expect_err("single mode must fail closed")
            .code,
            "invalid_plan"
        );

        let mut wrong_project = approved_plan_slice("b");
        wrong_project.project_id = "proj-2".to_string();
        assert_eq!(
            prepare_batch_dispatch(
                &[approved_plan_slice("a"), wrong_project],
                "proj-1",
                "plan-1",
                "sha-1",
                &tasks
            )
            .expect_err("wrong project must fail closed")
            .code,
            "batch_plan_mismatch"
        );

        let mut wrong_plan = approved_plan_slice("b");
        wrong_plan.plan_id = Some("plan-2".to_string());
        assert_eq!(
            prepare_batch_dispatch(
                &[approved_plan_slice("a"), wrong_plan],
                "proj-1",
                "plan-1",
                "sha-1",
                &tasks
            )
            .expect_err("wrong plan id must fail closed")
            .code,
            "batch_plan_mismatch"
        );

        let mut missing_sha = approved_plan_slice("b");
        missing_sha.plan_sha = None;
        assert_eq!(
            prepare_batch_dispatch(
                &[approved_plan_slice("a"), missing_sha],
                "proj-1",
                "plan-1",
                "sha-1",
                &tasks
            )
            .expect_err("missing plan sha must fail closed")
            .code,
            "batch_plan_mismatch"
        );

        let mut wrong_sha = approved_plan_slice("b");
        wrong_sha.plan_sha = Some("sha-stale".to_string());
        assert_eq!(
            prepare_batch_dispatch(
                &[approved_plan_slice("a"), wrong_sha],
                "proj-1",
                "plan-1",
                "sha-1",
                &tasks
            )
            .expect_err("wrong plan sha must fail closed")
            .code,
            "batch_plan_mismatch"
        );

        let mut incomplete_tasks = tasks.clone();
        incomplete_tasks.remove("b");
        assert_eq!(
            prepare_batch_dispatch(&valid, "proj-1", "plan-1", "sha-1", &incomplete_tasks)
                .expect_err("missing task must fail closed")
                .code,
            "invalid_plan"
        );

        let mut blank_tasks = tasks;
        blank_tasks.insert("b".to_string(), "   ".to_string());
        assert_eq!(
            prepare_batch_dispatch(&valid, "proj-1", "plan-1", "sha-1", &blank_tasks)
                .expect_err("blank task must fail closed")
                .code,
            "invalid_plan"
        );
    }

    const PLAN_AT: &str = "2026-12-24T00:00:00Z";

    fn work_task(n: usize, provider: &str) -> NewPmWorkTask {
        NewPmWorkTask {
            slice: NewPmSwarmSlice {
                slice_id: format!("work-{n}"),
                project_id: "p1".to_string(),
                mode: SliceMode::Plan,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: "[]".to_string(),
                plan_id: Some("plan-work".to_string()),
                plan_sha: Some("sha-work".to_string()),
                authorized_estop_epoch: 0,
                request_id: plan_slice_request_id("plan-work", &format!("w{n}"), 0),
                pinned_provider: provider.to_string(),
                pinned_model: "model-x".to_string(),
                pinned_effort: None,
            },
            completion: WorkCompletion::HumanApproval,
            kind: None,
            title: None,
            depends_on: Vec::new(),
        }
    }

    fn running_turn(db: &DeskDb, session_id: &str) {
        db.append_session_turn_message(
            session_id,
            "messages",
            &json!({ "input": { "text": "go" } }),
            TurnOrigin::Host,
        )
        .expect("turn");
    }

    fn work_desk(providers: &[&str]) -> (Arc<DeskDb>, Vec<String>) {
        let db = DeskDb::open_in_memory(None).expect("db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at) \
                 VALUES ('p1', 'local', 'p1', 'p1', '/nonexistent/p1', ?1, ?1)",
                [PLAN_AT],
            )?;
            Ok(())
        })
        .expect("project");
        let pm = db
            .create_session(
                &json!({ "projectId": "p1", "role": "pm", "provider": "claude" }),
                UsageInitiatorKind::Owner,
            )
            .expect("pm session")
            .0
            .id;
        let tasks: Vec<NewPmWorkTask> = (0..providers.len().max(2))
            .map(|n| work_task(n, "claude"))
            .collect();
        db.create_pm_work_plan(&PmWorkPlanInput {
            parent_session_id: &pm,
            project_id: "p1",
            plan_id: "plan-work",
            plan_sha: "sha-work",
            body_json: "{}",
            tasks: &tasks,
        })
        .expect("plan");
        db.decide_pm_batch("p1", "plan-work", "sha-work", true, |_, _| Ok(()))
            .expect("approve");
        let sessions = tasks
            .iter()
            .zip(providers)
            .map(|(task, provider)| {
                let started = db
                    .start_pm_work_session(&task.slice.slice_id, &[], "start")
                    .expect("work session");
                let session_id = started.session_id.expect("session");
                db.update_session(&session_id, &json!({ "provider": provider }))
                    .expect("switch provider");
                running_turn(&db, &session_id);
                session_id
            })
            .collect();
        (Arc::new(db), sessions)
    }

    fn end_turns(db: &DeskDb) {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'completed', completed_at = ?1 \
                 WHERE status IN ('queued', 'starting', 'running')",
                [PLAN_AT],
            )?;
            Ok(())
        })
        .expect("end turns");
    }

    fn starting_slice(name: &str, provider: &str) -> PmSwarmSlice {
        let mut slice = approved_plan_slice(name);
        slice.project_id = "p1".to_string();
        slice.pinned_provider = provider.to_string();
        slice
    }

    fn backend_over(
        db: &Arc<DeskDb>,
        rt: OrchestrationRuntime,
        data_dir: &Path,
    ) -> (Arc<SessionRuntimeState>, DeskPmBackend) {
        let mut state =
            SessionRuntimeState::new(Arc::new(crate::runtime_state::BotRuntimeState::new(
                Arc::new(crate::runtime_state::ExecEnvState::default()),
            )));
        state.orchestration = rt;
        let state = Arc::new(state);
        let backend = DeskPmBackend::new(
            Arc::clone(db),
            Arc::clone(&state),
            Arc::new(Batch4State::default()),
            data_dir.to_path_buf(),
            "p1".to_string(),
            None,
            &UnusedInbox,
        );
        (state, backend)
    }

    #[tokio::test]
    async fn starts_made_together_count_running_work_sessions() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            for (on_board, being_started) in [(4, 0), (0, 2)] {
                let rt = capped_runtime(8, 6, 0);
                let runs = [
                    ("r-1", "q-1"),
                    ("r-2", "q-2"),
                    ("r-3", "q-3"),
                    ("r-4", "q-4"),
                ];
                poll(&rt, "p2", &runs[..on_board]);
                let held: Vec<_> = (0..being_started)
                    .map(|n| start(&rt, "p2", &format!("held-{n}"), provider))
                    .collect();
                assert!(held.iter().all(|(verdict, _)| verdict.is_allowed()));
                let (db, _) = work_desk(&[provider; 3]);
                let slices = ["a", "b", "c"].map(|name| starting_slice(name, provider));
                let nowhere = Path::new("/nonexistent");

                let (a, b, c) = tokio::join!(
                    admit_queued_slice(&rt, &db, nowhere, &slices[0]),
                    admit_queued_slice(&rt, &db, nowhere, &slices[1]),
                    admit_queued_slice(&rt, &db, nowhere, &slices[2]),
                );

                let admitted = [a.is_some(), b.is_some(), c.is_some()];
                assert_eq!(
                    admitted.into_iter().filter(|started| *started).count(),
                    1,
                    "{provider}: {on_board} on the board, {being_started} being started"
                );
            }
        }
    }

    #[tokio::test]
    async fn a_work_session_holds_a_slot_only_while_its_turn_runs() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            let rt = capped_runtime(1, 0, 0);
            let (db, _) = work_desk(&[provider]);
            let slice = starting_slice("next", provider);
            let admit = || admit_queued_slice(&rt, &db, Path::new("/nonexistent"), &slice);

            assert!(admit().await.is_none(), "{provider}: the turn is running");
            end_turns(&db);
            assert!(admit().await.is_some(), "{provider}: a person is awaited");
        }
    }

    #[tokio::test]
    async fn an_unreadable_work_session_count_defers_every_start_without_af_start() {
        let data_dir = std::env::temp_dir().join(format!("af-count-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("data dir");
        crate::orchestration::run_start::fake_retro::install(&data_dir);
        std::fs::write(
            data_dir.join("fake-af"),
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}/af-calls'\n\
                 [ \"$1\" != host ] || echo 0190a1b2-c3d4-7e5f-8a9b-00000000f00d\n",
                data_dir.display()
            ),
        )
        .expect("fake af");
        let (db, _) = work_desk(&["claude"]);
        let path = data_dir.display().to_string();
        db.with_conn(|conn| {
            conn.execute("UPDATE projects SET path = ?1 WHERE id = 'p1'", [&path])?;
            Ok(())
        })
        .expect("project path");
        let slice = db
            .create_pm_swarm_slice(NewPmSwarmSlice {
                slice_id: "run-task".to_string(),
                project_id: "p1".to_string(),
                mode: SliceMode::Single,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: "[\"src/a.rs\"]".to_string(),
                plan_id: None,
                plan_sha: None,
                authorized_estop_epoch: 0,
                request_id: "run-task".to_string(),
                pinned_provider: "claude".to_string(),
                pinned_model: "model-x".to_string(),
                pinned_effort: None,
            })
            .expect("slice");
        for (from, to) in [
            (SliceState::Draft, SliceState::Scoped),
            (SliceState::Scoped, SliceState::Approved),
        ] {
            db.transition_pm_swarm_slice(&slice.slice_id, from, to)
                .expect("approve slice");
        }
        db.with_conn(|conn| {
            conn.execute_batch(
                "ALTER TABLE pm_swarm_slices RENAME COLUMN accepted_at TO accepted_at_gone",
            )?;
            Ok(())
        })
        .expect("break the count");
        assert!(db.active_pm_work_sessions().is_err());
        let (state, backend) = backend_over(&db, capped_runtime(8, 6, 0), &data_dir);
        let slice = db
            .get_pm_swarm_slice("run-task")
            .expect("read")
            .expect("slice");

        for refused in [
            backend.dispatch_batch_slice(&slice, "task").await,
            backend.dispatch_work_run(&slice, "task", Vec::new()).await,
        ] {
            assert_eq!(refused.expect_err("deferred").code, "admission_deferred");
        }
        assert!(backend.admit_work_session(&slice).await.is_none());
        assert!(
            admit_queued_slice(state.orchestration(), &db, &data_dir, &slice)
                .await
                .is_none()
        );
        let calls = std::fs::read_to_string(data_dir.join("af-calls")).unwrap_or_default();
        assert!(
            !calls.lines().any(|call| call.starts_with("start ")),
            "{calls}"
        );
        let after = db
            .get_pm_swarm_slice("run-task")
            .expect("read")
            .expect("slice");
        assert_eq!(after.state, SliceState::Approved);
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn work_sessions_do_not_pass_a_cap_held_by_starts_that_nothing_shows_yet() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            for (global, per_provider) in [(1, 0), (0, 1)] {
                let (db, sessions) = work_desk(&[provider]);
                end_turns(&db);
                let rt = capped_runtime(global, per_provider, 0);
                let (_state, backend) = backend_over(&db, rt.clone(), Path::new("/nonexistent"));
                let first = starting_slice("first", provider);
                let second = starting_slice("second", provider);
                let case = format!("{provider} ({global}, {per_provider})");

                let (_, unseen) = start(&rt, "p2", "af-start", provider);
                assert!(backend.admit_work_session(&first).await.is_none(), "{case}");
                drop(unseen);

                let (one, two) = tokio::join!(
                    backend.admit_work_session(&first),
                    backend.admit_work_session(&second),
                );
                assert_eq!(
                    usize::from(one.is_some()) + usize::from(two.is_some()),
                    1,
                    "{case}: two work sessions at once"
                );
                let held = one.or(two).expect("held");
                assert!(!start(&rt, "p2", "af-start", provider).0.is_allowed());

                running_turn(&db, &sessions[0]);
                held.release().await;
                assert!(
                    backend.admit_work_session(&second).await.is_none(),
                    "{case}"
                );
                end_turns(&db);
                assert!(
                    backend.admit_work_session(&second).await.is_some(),
                    "{case}"
                );
            }
        }
    }

    #[tokio::test]
    async fn a_switched_work_session_takes_the_slot_of_its_current_provider() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            let (db, sessions) = work_desk(&[provider; 2]);
            end_turns(&db);
            running_turn(&db, &sessions[0]);
            let rt = capped_runtime(0, 1, 0);
            let (_state, backend) = backend_over(&db, rt, Path::new("/nonexistent"));
            let idle = db
                .get_pm_swarm_slice("work-1")
                .expect("read")
                .expect("slice");

            assert!(
                backend.admit_work_session(&idle).await.is_none(),
                "{provider}: its one slot is taken"
            );
            end_turns(&db);
            assert!(
                backend.admit_work_session(&idle).await.is_some(),
                "{provider}: the slot is free"
            );
        }
    }

    struct LimitDesk {
        root: std::path::PathBuf,
        queue: LimitResumeQueue,
        runtime: LimitResumeRuntime,
        work: Vec<String>,
    }

    impl LimitDesk {
        fn new(provider: &str, work_sessions: usize, retry: std::time::Duration) -> Self {
            use std::os::unix::fs::PermissionsExt;

            let root = std::env::temp_dir().join(format!("af-limit-slot-{}", Uuid::new_v4()));
            let data_dir = root.join("data");
            let work_dir = root.join("work");
            std::fs::create_dir_all(&data_dir).expect("data dir");
            std::fs::create_dir_all(&work_dir).expect("work dir");
            std::fs::write(
                data_dir.join("settings.json"),
                json!({
                    "providers": { "agyReadOnlySandbox": true },
                    "sessions": { "pmWorkTasks": true, "limitResumeMode": "auto_resume" },
                })
                .to_string(),
            )
            .expect("settings");
            let hold = work_dir.join("hold");
            std::fs::write(&hold, "").expect("hold");
            let cli = work_dir.join("held-cli");
            std::fs::write(
                &cli,
                format!(
                    "#!/bin/sh\ncase \"${{1:-}}\" in\n  --version|-v) echo '9.9.9'; exit 0 ;;\n  \
                     auth|login) printf '%s\\n' '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\"}}'; \
                     exit 0 ;;\nesac\nwhile [ -f '{}' ]; do sleep 0.02; done\n\
                     echo 'held until released' >&2\nexit 1\n",
                    hold.display()
                ),
            )
            .expect("fake cli");
            std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755))
                .expect("chmod fake cli");

            let (db, work) = work_desk(&vec![provider; work_sessions]);
            db.ensure_limit_resume_install_origin(
                af_desk_db::settings::LimitResumeInstallOrigin::VerifiedExistingInstall,
            )
            .expect("install origin");
            let cwd = work_dir.display().to_string();
            db.with_conn(|conn| {
                conn.execute("UPDATE projects SET path = ?1", [&cwd])?;
                conn.execute("UPDATE sessions SET cwd = ?1, model = NULL", [&cwd])?;
                Ok(())
            })
            .expect("real directory");
            let mut state =
                SessionRuntimeState::new(Arc::new(crate::runtime_state::BotRuntimeState::new(
                    Arc::new(crate::runtime_state::ExecEnvState::default()),
                )));
            state.orchestration = capped_runtime(1, 0, 0);
            *state.env.test_provider_bin.lock().expect("bin") = Some(cli);
            *state.session_auto_retry_delays.lock().expect("delays") = Some(vec![retry]);
            Self {
                queue: LimitResumeQueue::default(),
                runtime: LimitResumeRuntime {
                    db,
                    state: Arc::new(state),
                    realtime: Arc::new(Batch4State::default()),
                    data_dir,
                },
                root,
                work,
            }
        }

        fn chat(&self, provider: &str) -> String {
            let chat = self
                .runtime
                .db
                .create_session(
                    &json!({ "provider": provider, "cwd": self.root.join("work").display().to_string() }),
                    UsageInitiatorKind::Owner,
                )
                .expect("chat")
                .0
                .id;
            running_turn(&self.runtime.db, &chat);
            chat
        }

        fn hit_limit(&self, session_id: &str, minutes_ago: i64) {
            let db = &self.runtime.db;
            let turn = db
                .list_turns(session_id)
                .expect("turns")
                .into_iter()
                .find(|turn| turn.status == "running")
                .expect("running turn");
            let session = db.get_session(session_id).expect("session");
            let accounts = db.list_provider_accounts().expect("accounts");
            let login_in_use = db
                .session_login_in_use(session_id, &session.provider)
                .expect("login in use");
            let account =
                crate::session_runner::next_turn_account(&session, &accounts, login_in_use)
                    .expect("next account");
            let resume_at = chrono::Utc::now() - chrono::TimeDelta::minutes(minutes_ago);
            db.fail_session_turn_with_params(FailSessionTurnParams {
                session_id,
                thread_id: &turn.thread_id,
                turn_id: &turn.id,
                error_code: USAGE_LIMIT_CODE,
                error_message: "usage limit reached",
                file_evidence: None,
                limit: LimitFailure {
                    resets_at: None,
                    resume: Some(LimitResumeRequest {
                        resume_at: Ok(resume_at),
                        target: LimitResumeTarget::new(&session, account),
                        provenance: crate::policy_shadow::TurnProvenance::for_actor(
                            "bot:pm_runtime",
                        )
                        .encode(),
                        turn_wake: None,
                    }),
                },
            })
            .expect("limit");
        }

        async fn resume_once(&mut self) {
            self.queue.run_next(&self.runtime).await;
        }

        fn turns(&self, session_id: &str) -> usize {
            self.runtime.db.list_turns(session_id).expect("turns").len()
        }

        fn view(&self, session_id: &str) -> serde_json::Value {
            crate::session_extensions::limit_resume_view(
                &self.runtime.db,
                &self.runtime.data_dir,
                session_id,
            )
            .expect("view")
        }
    }

    impl Drop for LimitDesk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const RETRY_SOON: std::time::Duration = std::time::Duration::from_millis(1);
    const RETRY_LATE: std::time::Duration = std::time::Duration::from_secs(3600);
    const AFTER_RETRY: std::time::Duration = std::time::Duration::from_millis(5);

    #[tokio::test]
    async fn pausing_a_work_task_ends_its_limit_resume() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            let mut desk = LimitDesk::new(provider, 1, RETRY_SOON);
            let session = desk.work[0].clone();
            desk.hit_limit(&session, 1);
            assert_eq!(desk.view(&session)["state"], "scheduled", "{provider}");

            desk.runtime.db.pause_pm_work_task("work-0").expect("pause");

            assert_eq!(desk.view(&session)["reason"], "stopped", "{provider}");
            let next = desk.runtime.db.next_limit_resume_except(&[]).expect("next");
            assert_eq!(next, None, "{provider}");
            desk.resume_once().await;
            assert_eq!(desk.turns(&session), 1, "{provider}");
        }
    }

    #[tokio::test]
    async fn a_work_task_that_is_over_starts_no_turn_after_a_limit() {
        type Change = fn(&LimitDesk);
        fn set_task(desk: &LimitDesk, sql: &str) {
            desk.runtime
                .db
                .with_conn(|conn| {
                    assert_eq!(conn.execute(sql, [])?, 1);
                    Ok(())
                })
                .expect("change task");
        }
        fn update_sessions(desk: &LimitDesk, value: serde_json::Value) {
            std::fs::write(
                desk.runtime.data_dir.join("settings.json"),
                json!({ "sessions": value }).to_string(),
            )
            .expect("settings");
        }
        let cases: [(&str, Change); 6] = [
            ("setting off", |desk| {
                update_sessions(desk, json!({ "pmWorkTasks": false }));
            }),
            ("invalid task setting", |desk| {
                update_sessions(desk, json!({ "pmWorkTasks": "true" }));
            }),
            ("invalid sessions", |desk| {
                update_sessions(desk, json!("bad"))
            }),
            ("project removed", |desk| {
                desk.runtime.db.archive_project("p1").expect("remove");
            }),
            ("accepted", |desk| {
                set_task(
                    desk,
                    "UPDATE pm_swarm_slices SET accepted_at = updated_at WHERE slice_id = 'work-0'",
                );
            }),
            ("withdrawn", |desk| {
                set_task(
                    desk,
                    "UPDATE pm_swarm_slices SET state = 'withdrawn' WHERE slice_id = 'work-0'",
                );
            }),
        ];
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            for (label, change) in cases {
                let mut desk = LimitDesk::new(provider, 1, RETRY_SOON);
                let session = desk.work[0].clone();
                desk.hit_limit(&session, 1);
                let state = desk.view(&session)["state"].clone();
                assert_eq!(state, "scheduled", "{provider} {label}");

                change(&desk);
                desk.resume_once().await;

                assert_eq!(desk.turns(&session), 1, "{provider} {label}");
                let next = desk.runtime.db.next_limit_resume_except(&[]).expect("next");
                let held = label == "invalid sessions";
                assert_eq!(next.is_some(), held, "{provider} {label}");
                let reason = if held { "policy_denied" } else { "stopped" };
                assert_eq!(desk.view(&session)["reason"], reason, "{provider} {label}");
            }
        }
    }

    #[tokio::test]
    async fn a_limit_recorded_after_a_pause_starts_no_turn() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            let mut desk = LimitDesk::new(provider, 1, RETRY_SOON);
            let session = desk.work[0].clone();
            desk.runtime.db.pause_pm_work_task("work-0").expect("pause");
            desk.hit_limit(&session, 1);
            let next = desk.runtime.db.next_limit_resume_except(&[]).expect("next");
            assert_eq!(next, None, "{provider}: the pause came first");

            desk.resume_once().await;

            assert_eq!(desk.turns(&session), 1, "{provider}");
            assert_eq!(desk.view(&session)["reason"], "stopped", "{provider}");
        }
    }

    #[tokio::test]
    async fn a_limit_resume_waits_for_a_free_slot_and_only_one_starts() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            let mut desk = LimitDesk::new(provider, 3, RETRY_SOON);
            let (first, second) = (desk.work[1].clone(), desk.work[2].clone());
            desk.hit_limit(&first, 2);
            desk.hit_limit(&second, 1);

            for _ in 0..4 {
                desk.resume_once().await;
                tokio::time::sleep(AFTER_RETRY).await;
            }
            let turns = desk.turns(&first) + desk.turns(&second);
            assert_eq!(turns, 2, "{provider}: the only slot is taken");
            for session in [&first, &second] {
                assert_eq!(desk.view(session)["state"], "scheduled", "{provider}");
            }

            end_turns(&desk.runtime.db);
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            while desk.turns(&first) + desk.turns(&second) == 2 {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "{provider}: nothing started"
                );
                desk.resume_once().await;
                tokio::time::sleep(AFTER_RETRY).await;
            }
            for _ in 0..4 {
                desk.resume_once().await;
                tokio::time::sleep(AFTER_RETRY).await;
            }
            for session in [&first, &second] {
                let resumed = desk.runtime.db.list_turns(session).expect("turns");
                for turn in resumed.iter().skip(1) {
                    assert_eq!(turn.status, "running", "{provider}: {:?}", turn.error);
                }
            }
            let turns = desk.turns(&first) + desk.turns(&second);
            assert_eq!(turns, 3, "{provider}: one slot, one start");

            std::fs::remove_file(desk.root.join("work/hold")).expect("release");
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            let ended = loop {
                let turn = [&first, &second]
                    .into_iter()
                    .find_map(|session| {
                        let turns = desk.runtime.db.list_turns(session).expect("turns");
                        turns.into_iter().nth(1)
                    })
                    .expect("resumed turn");
                if turn.status != "running" {
                    break turn;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "{provider}: the resumed turn never ended"
                );
                tokio::time::sleep(AFTER_RETRY).await;
            };
            let error = format!("{:?}", ended.error);
            assert!(error.contains("held until released"), "{provider}: {error}");
        }
    }

    #[tokio::test]
    async fn a_resume_waiting_for_a_slot_does_not_hold_back_a_chat() {
        for provider in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
        {
            let mut desk = LimitDesk::new(provider, 2, RETRY_LATE);
            let waiting = desk.work[1].clone();
            let chat = desk.chat(provider);
            desk.hit_limit(&waiting, 2);
            desk.hit_limit(&chat, 1);

            desk.resume_once().await;
            desk.resume_once().await;

            assert_eq!(desk.turns(&chat), 2, "{provider}: the chat starts on time");
            assert_eq!(desk.turns(&waiting), 1, "{provider}");
            assert_eq!(desk.view(&waiting)["state"], "scheduled", "{provider}");
        }
    }

    #[test]
    fn dispatch_error_json_preserves_missing_when_present() {
        let plain = PmToolError::new("provider_disabled", "disabled");
        assert_eq!(
            dispatch_error_json(&plain),
            json!({ "code": "provider_disabled", "message": "disabled" })
        );
        let with_missing = PmToolError {
            code: "unsupported_af_coding_provider".to_string(),
            message: "no attached".to_string(),
            missing: Some("attached".to_string()),
        };
        assert_eq!(
            dispatch_error_json(&with_missing),
            json!({
                "code": "unsupported_af_coding_provider",
                "message": "no attached",
                "missing": "attached",
            })
        );
    }

    #[test]
    fn a_reported_start_failure_keeps_its_reason_without_the_secret() {
        let failure = StartFailure::unclear(PmToolError::new(
            "af_start_declined",
            "af start exited with Some(2): dirty_base; password=hunter2hunter2",
        ));
        let reported = failure.into_reported();
        assert_eq!(reported.code, "af_start_declined");
        assert!(reported.message.contains("dirty_base"), "{reported:?}");
        assert!(!reported.message.contains("hunter2"), "{reported:?}");
    }

    #[tokio::test]
    async fn settle_failed_start_requeues_paused_not_called_slice_to_approved() {
        let root = std::env::temp_dir().join(format!("af-pm-requeue-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("mkdir");
        let mig = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&mig)).expect("db"));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        db.create_project(&json!({
            "id": "p1",
            "name": "P1",
            "path": repo.display().to_string(),
        }))
        .expect("project");
        let (pm_session, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "model": "default",
                    "role": "pm",
                    "projectId": "p1"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("pm session");
        let epoch = db.get_estop_state().expect("estop").2;
        db.create_pm_work_plan(&af_desk_db::PmWorkPlanInput {
            parent_session_id: &pm_session.id,
            project_id: "p1",
            plan_id: "plan-pause-requeue",
            plan_sha: "sha-pause-requeue",
            body_json: "{}",
            tasks: &[af_desk_db::NewPmWorkTask {
                slice: af_desk_db::NewPmSwarmSlice {
                    slice_id: "s-plan-pause".to_string(),
                    project_id: "p1".to_string(),
                    mode: af_desk_db::SliceMode::Plan,
                    provenance: af_desk_db::SliceProvenance::User,
                    declared_owned_paths_json: r#"["src/plan.rs"]"#.to_string(),
                    plan_id: Some("plan-pause-requeue".to_string()),
                    plan_sha: Some("sha-pause-requeue".to_string()),
                    authorized_estop_epoch: epoch,
                    request_id: af_desk_db::plan_slice_request_id(
                        "plan-pause-requeue",
                        "s-plan-pause",
                        0,
                    ),
                    pinned_provider: "codex".to_string(),
                    pinned_model: "default".to_string(),
                    pinned_effort: None,
                },
                completion: af_desk_db::WorkCompletion::Checks,
                kind: Some("code".to_string()),
                title: Some("plan slice".to_string()),
                depends_on: Vec::new(),
            }],
        })
        .expect("create plan");
        db.decide_pm_batch(
            "p1",
            "plan-pause-requeue",
            "sha-pause-requeue",
            true,
            |_, _| Ok(()),
        )
        .expect("approve plan");
        let claimed_plan = db
            .claim_pm_work_run("s-plan-pause", &[])
            .expect("claim plan");
        assert_eq!(claimed_plan.state, SliceState::Submitting);
        assert!(claimed_plan.start_attempted);

        let (_state, backend) = backend_over(&db, OrchestrationRuntime::default(), &root);
        backend
            .settle_failed_start(
                &claimed_plan,
                &StartFailure {
                    certainty: StartCertainty::NotCalled,
                    error: PmToolError::new("project_paused", "Project is paused"),
                },
            )
            .await
            .expect("settle paused plan");
        let requeued = db
            .get_pm_swarm_slice("s-plan-pause")
            .expect("get plan slice")
            .expect("present");
        assert_eq!(requeued.state, SliceState::Approved);
        assert!(!requeued.start_attempted);
        let (started_at, failure_code, failure_detail): (
            Option<String>,
            Option<String>,
            Option<String>,
        ) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT started_at, failure_code, failure_detail FROM pm_swarm_slices WHERE slice_id = 's-plan-pause'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .expect("plan row");
        assert_eq!(
            (started_at, failure_code, failure_detail),
            (None, None, None)
        );
        let reclaimed_plan = db
            .claim_pm_work_run("s-plan-pause", &[])
            .expect("reclaim plan after pause");
        assert_eq!(reclaimed_plan.state, SliceState::Submitting);

        db.create_pm_swarm_slice(af_desk_db::NewPmSwarmSlice {
            slice_id: "s-single-pause".to_string(),
            project_id: "p1".to_string(),
            mode: af_desk_db::SliceMode::Single,
            provenance: af_desk_db::SliceProvenance::User,
            declared_owned_paths_json: r#"["src/a.rs"]"#.to_string(),
            plan_id: None,
            plan_sha: None,
            authorized_estop_epoch: epoch,
            request_id: "req-s-single-pause".to_string(),
            pinned_provider: "codex".to_string(),
            pinned_model: "default".to_string(),
            pinned_effort: None,
        })
        .expect("create single slice");
        db.transition_pm_swarm_slice("s-single-pause", SliceState::Draft, SliceState::Scoped)
            .expect("scoped");
        db.transition_pm_swarm_slice("s-single-pause", SliceState::Scoped, SliceState::Approved)
            .expect("approved");
        let claimed_single = db
            .claim_pm_swarm_single_slice_slot("s-single-pause", "ut-single")
            .expect("claim single");
        assert_eq!(claimed_single.state, SliceState::Submitting);
        assert_eq!(db.count_pm_user_turn_slots("ut-single").expect("slot"), 1);

        backend
            .settle_failed_start(
                &claimed_single,
                &StartFailure {
                    certainty: StartCertainty::NotCalled,
                    error: PmToolError::new("project_paused", "Project is paused"),
                },
            )
            .await
            .expect("settle paused single");
        let settled_single = db
            .get_pm_swarm_slice("s-single-pause")
            .expect("get single slice")
            .expect("present");
        assert_eq!(settled_single.state, SliceState::Withdrawn);
        let single_leases =
            crate::orchestration::scope_runtime::active_leases_from_slices(&[settled_single]);
        assert!(
            single_leases.is_empty(),
            "withdrawn single must release src/a.rs lease"
        );
        let single_only_leases = crate::orchestration::scope_runtime::active_leases_from_slices(
            &db.list_pm_swarm_slices("p1")
                .expect("slices")
                .into_iter()
                .filter(|s| s.slice_id != "s-plan-pause")
                .collect::<Vec<_>>(),
        );
        let verdicts = crate::swarm_scope_core::plan_slices_scope_check(
            &[crate::swarm_scope_core::CandidateSliceScope {
                slice_id: "s-single-retry".to_string(),
                owned_paths: vec!["src/a.rs".to_string()],
            }],
            &single_only_leases,
            &[],
            &["src/a.rs".to_string()],
        );
        assert!(
            verdicts[0].accepted,
            "same owned_paths must not conflict after single withdrawal: {:?}",
            verdicts[0]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
