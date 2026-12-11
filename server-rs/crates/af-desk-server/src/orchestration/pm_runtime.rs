use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::{DbError, DeskDb, PmSwarmSlice, SliceState};
use serde::Serialize;
use serde_json::json;

use super::fair_limits::{
    GateDenyReason, LiveRunSlot, ProjectCapacitySnapshot, ProjectHealth, WaitingKind,
};
use super::fleet_projector::ProjectSyncHealth;
use super::fleet_runtime::{AdmissionVerdict, OrchestrationRuntime, admit_pm_slice};
use super::pm_mcp::{
    PmAdmission, PmAdmissionVerdict, PmDigestQuery, PmMcpBackend, PmMcpHandle, PmMcpTurn,
    PmMessage, PmMessageReceipt, PmMessageTarget, PmPlanCheck, PmPlanSlice, PmSliceVerdict,
    PmStartRun, PmStartedRun, PmStatusQuery, PmStatusRow, PmToolError, SharedReadBudget,
    WORKER_DIGEST_LABEL, start_pm_mcp_server,
};
use super::role_wake::{RoleTarget, TurnWake};
use super::scope_runtime::{
    AfBoardRunWorktrees, compute_project_scope_status_with,
    plan_slices_scope_check_for_project_at_oid,
};
use crate::event_hub::Batch4State;
use crate::features::af_cli::attach_plan::{
    BoardCard, BoardProject, BoardRun, BoardSnapshot, parse_all_board_snapshot,
};
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, ScopeExecRole, WorkerAutonomyPreset, apply_af_start_worker_pin,
    build_af_op_argv, desk_host_id, invoke_af_with_options, resolve_af_executable_with_default_xdg,
    resolve_af_project_cwd, resolve_project_autonomy_for_af_start, role_scope_exec_argv,
    start_provider_from_argv, with_exec_args, with_host_arg, worker_pin_from_start_body,
};
use crate::features::af_cli::delegation::parse_af_start_output;
use crate::features::af_cli::grade_d_model_preset::is_class_b_off;
use crate::providers::drivers::ProviderCli;
use crate::providers::{PmSwarmMcpAttachment, SupportedProvider, TurnTransport};
use crate::readonly_brief_mcp::{
    BoxBackendFuture, MAX_READONLY_CALLS_PER_TURN, TurnReadOnlyCallBudget,
};
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3State;
use crate::routes_batch3::sessions_inbox_orch::deliver_user_message_to_session;
use crate::swarm_scope_core::{
    CandidateSliceScope, DEFAULT_STERILE_GIT_TIMEOUT, detect_worktree_dirty_paths_with_timeout,
    resolve_fork_point_with_timeout, resolve_head_oid_with_timeout,
};

const UNATTRIBUTED_PROVIDER: &str = "unattributed";
const MAX_DIGEST_PATH_LINES: usize = 40;
const GLOBAL_ROLE_PROJECT: &str = "global";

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

/// Derives capacity snapshots for every tracked project, attributing each live run to the provider of the submitted slice with the same run id and leaving every other live run `unattributed`.
pub fn capacity_snapshots_from_fleet(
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
                    .map(|run| LiveRunSlot {
                        run_id: run.run_id.clone(),
                        request_id: None,
                        provider: providers
                            .and_then(|runs| runs.get(&run.run_id))
                            .cloned()
                            .unwrap_or_else(|| UNATTRIBUTED_PROVIDER.to_string()),
                        attached: true,
                        waiting: capacity_waiting(run.waiting),
                    })
                    .collect();
                snapshot
            })
            .collect()
    })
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

enum CardLookup<'a> {
    InProject {
        card: Option<&'a BoardCard>,
        run: Option<&'a BoardRun>,
    },
    OtherProject,
    Missing,
}

fn card_matches(card: &BoardCard, id: &str) -> bool {
    card.key == id || card.key.strip_prefix("card:") == Some(id) || card.run.as_deref() == Some(id)
}

fn run_matches(run: &BoardRun, id: &str) -> bool {
    run.run == id || run.origin.as_deref().and_then(|o| o.strip_prefix("card:")) == Some(id)
}

fn find_in_project<'a>(
    project: &'a BoardProject,
    id: &str,
) -> Option<(Option<&'a BoardCard>, Option<&'a BoardRun>)> {
    let card = project.cards.iter().find(|card| card_matches(card, id));
    let run = card
        .and_then(|card| card.run.as_deref())
        .and_then(|run_id| project.runs.iter().find(|run| run.run == run_id))
        .or_else(|| project.runs.iter().find(|run| run_matches(run, id)));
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

fn diff_summary_lines(project_root: &Path, worktree: &Path) -> Result<Vec<String>, String> {
    let head = resolve_head_oid_with_timeout(project_root, DEFAULT_STERILE_GIT_TIMEOUT)
        .map_err(|err| err.to_string())?;
    let fork = resolve_fork_point_with_timeout(worktree, &head, DEFAULT_STERILE_GIT_TIMEOUT)
        .map_err(|err| err.to_string())?;
    let dirty =
        detect_worktree_dirty_paths_with_timeout(worktree, &fork, DEFAULT_STERILE_GIT_TIMEOUT)
            .map_err(|err| err.to_string())?
            .without_harness_runtime_paths();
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
    state: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    project_id: String,
    session_id: Option<String>,
}

impl DeskPmBackend {
    pub fn new(
        db: Arc<DeskDb>,
        state: Arc<Batch3State>,
        realtime: Arc<Batch4State>,
        data_dir: PathBuf,
        project_id: String,
        session_id: impl Into<Option<String>>,
    ) -> Self {
        Self {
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

    async fn read_board(&self, project_root: &Path) -> Result<BoardSnapshot, PmToolError> {
        let argv = vec![
            "status".to_string(),
            "--all".to_string(),
            "--board".to_string(),
        ];
        let out = invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.data_dir,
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
        let resolver = AfBoardRunWorktrees::new(self.data_dir.clone());
        let status = match compute_project_scope_status_with(
            &self.db,
            &self.project_id,
            project_root,
            &resolver,
        )
        .await
        {
            Ok(status) => status,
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
        let mut lines = Vec::new();
        if let Some(card) = card {
            lines.push(format!(
                "- {WORKER_DIGEST_LABEL} card {} state {}",
                card.key, card.card_state
            ));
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
                match tokio::task::spawn_blocking(move || diff_summary_lines(&root, &tree)).await {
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
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PlanBody {
            base_oid: String,
            slices: Vec<PmPlanSlice>,
        }
        let body: PlanBody = serde_json::from_str(&plan.body_json)
            .map_err(|_| PmToolError::new("invalid_plan", "Stored plan is invalid"))?;
        let project_id = self.project_id.clone();
        let state = Arc::clone(&self.state);
        let root = self.project_root().await?;
        let commands: BTreeMap<_, _> = body
            .slices
            .iter()
            .map(|s| {
                (
                    format!("{plan_id}:{}", s.slice_ref),
                    s.acceptance_command.clone(),
                )
            })
            .collect();
        let slices = run_db(&self.db, move |db| {
            let tracked = approve
                .then(|| crate::swarm_scope_core::list_tracked_files_at_oid(&root, &body.base_oid));
            db.decide_pm_batch(&project_id, &plan_id, &sha, approve, |project, estop| {
                crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
                    host_mode: state.current_host_mode(),
                    estop,
                    scope_paused: false,
                    project_paused: false,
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
                let tracked = tracked
                    .and_then(Result::ok)
                    .ok_or_else(|| DbError::Conflict {
                        code: "invalid_base_oid",
                        message: "Cannot resolve the plan base".into(),
                    })?;
                let batch: BTreeMap<_, _> = project
                    .iter()
                    .filter(|s| s.plan_id.as_deref() == Some(&plan_id))
                    .map(|s| (s.request_id.as_str(), s))
                    .collect();
                if batch.len() < 2
                    || batch.len() != body.slices.len()
                    || body.slices.iter().any(|planned| {
                        batch
                            .get(format!("{plan_id}:{}", planned.slice_ref).as_str())
                            .is_none_or(|stored| {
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
                        message: "A batch requires at least two slices matching the approved plan"
                            .into(),
                    });
                }
                let candidates = body
                    .slices
                    .iter()
                    .map(|s| CandidateSliceScope {
                        slice_id: s.slice_ref.clone(),
                        owned_paths: s.owned_paths.clone(),
                    })
                    .collect::<Vec<_>>();
                let verdicts = crate::swarm_scope_core::plan_slices_scope_check(
                    &candidates,
                    &super::scope_runtime::active_leases_from_slices(project),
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
        if !approve {
            return Ok(json!({"slices": slices}));
        }
        let mut submitted = Vec::new();
        for (index, slice) in slices.iter().enumerate() {
            let result = match commands.get(&slice.request_id) {
                Some(command) => self.dispatch_batch_slice(slice, command).await,
                None => Err(PmToolError::new(
                    "invalid_plan",
                    "Missing slice acceptance command",
                )),
            };
            match result {
                Ok(slice) => submitted.push(slice),
                Err(err) => {
                    let remaining = slices[index..].to_vec();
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
                    if !submitted.is_empty() {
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
                        return Ok(
                            json!({"slices":outcomes,"dispatchError":{"code":err.code,"message":err.message}}),
                        );
                    }
                    return Err(err);
                }
            }
        }
        Ok(json!({"slices":submitted}))
    }

    async fn dispatch_batch_slice(
        &self,
        slice: &PmSwarmSlice,
        command: &str,
    ) -> Result<PmSwarmSlice, PmToolError> {
        match self
            .admit(PmAdmission {
                project_id: slice.project_id.clone(),
                request_id: slice.request_id.clone(),
                provider: slice.pinned_provider.clone(),
                model: slice.pinned_model.clone(),
            })
            .await
        {
            PmAdmissionVerdict::Admitted => {}
            PmAdmissionVerdict::Deferred { reason } => {
                return Err(PmToolError::new("admission_deferred", reason));
            }
            PmAdmissionVerdict::Rejected { code, message } => {
                return Err(PmToolError::new(code, message));
            }
        }
        let id = slice.slice_id.clone();
        run_db(&self.db, move |db| db.claim_pm_swarm_slice_slot(&id))
            .await
            .map_err(db_error)?;
        let prompt = format!(
            "Implement slice {} within {}. Acceptance command: {}",
            slice.request_id, slice.declared_owned_paths_json, command
        );
        let id = slice.slice_id.clone();
        match self.start_pinned_slice(slice, &prompt).await {
            Ok(run) => run_db(&self.db, move |db| {
                db.record_pm_swarm_slice_run(&id, &run.run_id)
            })
            .await
            .map_err(db_error),
            Err(err) => {
                run_db(&self.db, move |db| {
                    db.transition_pm_swarm_slice(&id, SliceState::Submitting, SliceState::Unknown)
                })
                .await
                .map_err(db_error)?;
                Err(err)
            }
        }
    }

    async fn start_pinned_slice(
        &self,
        slice: &PmSwarmSlice,
        prompt: &str,
    ) -> Result<PmStartedRun, PmToolError> {
        let project_root = self.project_root().await?;
        let cwd = resolve_af_project_cwd(&self.data_dir, &slice.project_id).unwrap_or(project_root);
        let body = json!({
            "requestId": slice.request_id,
            "origin": format!("card:{}", slice.slice_id),
            "provider": slice.pinned_provider,
            "task": prompt,
            "model": slice.pinned_model,
            "effort": slice.pinned_effort,
        });
        let (argv, _) = match build_af_op_argv("start", &body) {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                return Err(PmToolError::new(
                    "unknown_af_op",
                    "af start is not supported",
                ));
            }
            Err((code, message)) => return Err(PmToolError::new(code, message)),
        };
        let Some(host_id) = desk_host_id(&self.data_dir, &cwd, None).await else {
            return Err(PmToolError::new(
                "host_id_unavailable",
                "af host id could not be resolved; af start was not called",
            ));
        };
        let argv = with_host_arg(argv, &host_id);
        let autonomy =
            resolve_project_autonomy_for_af_start(&self.db, &slice.project_id, &cwd).await;
        let preset = WorkerAutonomyPreset::from_project_autonomy(autonomy.as_deref());
        let provider = start_provider_from_argv(&argv);
        let argv = with_exec_args(argv, preset.exec_args(provider));
        let pin = worker_pin_from_start_body(&body, &argv);
        let argv = apply_af_start_worker_pin(argv, pin.as_ref(), false, is_class_b_off())
            .map_err(|(code, message)| PmToolError::new(code, message))?;
        let estop_epoch = slice.authorized_estop_epoch;
        let pm_host_mode = self.state.current_host_mode();
        let pm_data_dir = self.data_dir.clone();
        let pm_cwd = cwd.clone();
        let pm_explicit_provider =
            crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
                .map(ToString::to_string);
        let pm_explicit_model = crate::policy_shadow::extract_explicit_worker_model(&argv);
        run_db(&self.db, move |db| {
            if let Err(reason) = crate::policy_shadow::enforce_af_start_policy(
                crate::policy_shadow::AfStartPolicyParams {
                    db,
                    data_dir: &pm_data_dir,
                    host_mode: pm_host_mode,
                    scope_paused: false,
                    project_paused: false,
                    explicit_provider: pm_explicit_provider.as_deref(),
                    explicit_model: pm_explicit_model.as_deref(),
                    write_target: Some(&pm_cwd),
                },
            ) {
                return Err(crate::policy_shadow::stop_deny_db_error(reason));
            }
            db.recheck_estop_epoch(estop_epoch)
        })
        .await
        .map_err(db_error)?;
        let shadow_db = Arc::clone(&self.db);
        let shadow_data_dir = self.data_dir.clone();
        let shadow_host_mode = self.state.current_host_mode();
        let shadow_project_id = slice.project_id.clone();
        let shadow_cwd = cwd.clone();
        let shadow_explicit_provider =
            crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
                .map(ToString::to_string);
        let shadow_explicit_model = crate::policy_shadow::extract_explicit_worker_model(&argv);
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
                    project_paused: false,
                    explicit_provider: shadow_explicit_provider.as_deref(),
                    explicit_model: shadow_explicit_model.as_deref(),
                    write_target: Some(&shadow_cwd),
                    actual: crate::policy_shadow::ActualExecution {
                        will_start: true,
                        deny_reason: None,
                        provider: shadow_explicit_provider.clone(),
                        model: shadow_explicit_model.clone(),
                        account: None,
                        autonomy: None,
                        ask: None,
                    },
                },
            );
        });
        let out = invoke_af_with_options(AfInvokeOptions {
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
        .await
        .map_err(|err| PmToolError::new(err.code, err.message))?;
        if out.timed_out {
            return Err(PmToolError::new(
                "af_start_timeout",
                "af start did not finish in time",
            ));
        }
        if out.code != Some(0) {
            let detail = if out.stderr.trim().is_empty() {
                out.stdout.trim()
            } else {
                out.stderr.trim()
            };
            return Err(PmToolError::new(
                "af_start_declined",
                format!("af start exited with {:?}: {detail}", out.code),
            ));
        }
        let Some(meta) = parse_af_start_output(&out.stdout) else {
            return Err(PmToolError::new(
                "af_run_id_missing",
                "af start reported no run id",
            ));
        };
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
                deliver_user_message_to_session(
                    &self.db,
                    &self.state,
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
                        "no af verb delivers a message to a card's worker; message a session instead",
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
                    owned_paths,
                    acceptance_command: String::new(),
                    provider: String::new(),
                    model: String::new(),
                    effort: None,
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
        Box::pin(async move {
            let slice = run_db(&self.db, move |db| db.get_pm_swarm_slice(&run.slice_id))
                .await
                .map_err(db_error)?
                .ok_or_else(|| PmToolError::new("slice_not_found", "Claimed slice is missing"))?;
            self.start_pinned_slice(&slice, &run.prompt).await
        })
    }

    fn admit(&self, request: PmAdmission) -> BoxBackendFuture<'_, PmAdmissionVerdict> {
        Box::pin(async move {
            let rt = self.state.orchestration();
            let tracked: Vec<String> = rt.fleet.with_projector(|projector| {
                projector.register_project(request.project_id.clone(), Instant::now());
                projector.projects().keys().cloned().collect()
            });
            let mut submitted = BTreeMap::new();
            for project_id in tracked {
                let lookup = project_id.clone();
                if let Ok(slices) =
                    run_db(&self.db, move |db| db.list_pm_swarm_slices(&lookup)).await
                {
                    submitted.insert(project_id, submitted_slice_runs(&slices));
                }
            }
            let snapshots = capacity_snapshots_from_fleet(rt, &submitted);
            admission_to_pm(admit_pm_slice(
                rt,
                &snapshots,
                &request.project_id,
                &request.provider,
            ))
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

/// Per-turn inputs for starting `afdesk_pm` on a PM role session.
pub struct PmTurnSpec<'a> {
    pub session: &'a af_desk_db::SessionRecord,
    pub turn_wake: Option<&'a TurnWake>,
    pub provider: SupportedProvider,
    pub read_budget: SharedReadBudget,
}

pub async fn start_pm_turn_mcp(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    spec: PmTurnSpec<'_>,
) -> Option<PmTurnMcp> {
    let PmTurnSpec {
        session,
        turn_wake,
        provider,
        read_budget,
    } = spec;
    if !crate::providers::read_only_supported(provider) || is_class_b_off() {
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
                crate::routes_batch3::sessions_inbox_orch::EnvRoleWakePort {
                    db: Arc::clone(db),
                    state: Arc::clone(state),
                    realtime: Arc::clone(realtime),
                    data_dir: data_dir.to_owned(),
                },
            )
            .await
        }
    }
    .ok()?;
    if provider == SupportedProvider::Claude {
        let dir = crate::workspace_isolation::ensure_isolated_mcp_tmp_dir().ok()?;
        handle.write_claude_mcp_config(&dir).ok()?;
    }
    Some(PmTurnMcp { handle })
}

/// Per-turn PM role additions shared by every launch path of one turn: the `afdesk_pm` attachment, the shared read budget, and the Linux role scope.
#[derive(Debug, Clone, Default)]
pub struct RoleTurnExtras {
    pub pm_swarm: Option<PmSwarmMcpAttachment>,
    pub read_budget: Option<SharedReadBudget>,
    pub role_scope: Option<RoleScopeExec>,
}

impl RoleTurnExtras {
    /// Returns the `afdesk_ro` budget that consumes the same per-turn read budget as `afdesk_pm`.
    pub fn read_only_budget(&self) -> Option<TurnReadOnlyCallBudget> {
        self.read_budget.clone().map(|shared| {
            TurnReadOnlyCallBudget::with_shared_reads(MAX_READONLY_CALLS_PER_TURN, shared)
        })
    }

    /// Returns the CLI and transport to spawn, wrapped by the role scope when available.
    pub fn exec_target<'a>(
        &self,
        cli: &'a ProviderCli,
        transport: &'a TurnTransport,
    ) -> (Cow<'a, ProviderCli>, Cow<'a, TurnTransport>) {
        match self
            .role_scope
            .as_ref()
            .and_then(|scope| scope.wrap(cli, transport))
        {
            Some((wrapped_cli, wrapped_transport)) => {
                (Cow::Owned(wrapped_cli), Cow::Owned(wrapped_transport))
            }
            None => (Cow::Borrowed(cli), Cow::Borrowed(transport)),
        }
    }
}

/// Linux scope wrapper that runs a PM or Orchestrator provider process under `af scope exec --role`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleScopeExec {
    af_bin: PathBuf,
    provider_bin: PathBuf,
    role: ScopeExecRole,
    project: String,
}

/// Builds the `af` arguments that run `provider_bin args…` under a role scope; `None` off Linux or for unsafe inputs.
pub fn role_scope_exec_args(
    linux: bool,
    role: ScopeExecRole,
    project: &str,
    provider_bin: &Path,
    args: &[String],
) -> Option<Vec<String>> {
    if !linux {
        return None;
    }
    let mut argv = vec![provider_bin.display().to_string()];
    argv.extend(args.iter().cloned());
    role_scope_exec_argv(role, project, None, &argv)
}

impl RoleScopeExec {
    /// Returns the wrapper for a PM or Orchestrator session when running on Linux with a resolvable `af` binary.
    pub fn for_session(
        linux: bool,
        home_dir: &Path,
        role: &str,
        project_id: Option<&str>,
        provider_bin: &Path,
    ) -> Option<Self> {
        if !linux {
            return None;
        }
        let (role, project) = match role.trim().to_ascii_lowercase().as_str() {
            "pm" => (ScopeExecRole::Pm, project_id?.trim().to_string()),
            "orchestrator" => (ScopeExecRole::Orchestrator, GLOBAL_ROLE_PROJECT.to_string()),
            _ => return None,
        };
        let af_bin = resolve_af_executable_with_default_xdg(home_dir, None).ok()?;
        Some(Self {
            af_bin,
            provider_bin: provider_bin.to_path_buf(),
            role,
            project,
        })
    }

    /// Rewrites a one-shot transport so the provider runs under `af scope exec`; ACP transports are left untouched.
    pub fn wrap(
        &self,
        cli: &ProviderCli,
        transport: &TurnTransport,
    ) -> Option<(ProviderCli, TurnTransport)> {
        let TurnTransport::OneShotCli {
            spawn,
            dialect,
            startup_timeout,
            interactive_control,
        } = transport
        else {
            return None;
        };
        let args = role_scope_exec_args(
            true,
            self.role,
            &self.project,
            &self.provider_bin,
            &spawn.args,
        )?;
        let mut wrapped_cli = cli.clone();
        wrapped_cli.binary = self.af_bin.clone();
        let mut wrapped_spawn = spawn.clone();
        wrapped_spawn.args = args;
        Some((
            wrapped_cli,
            TurnTransport::OneShotCli {
                spawn: wrapped_spawn,
                dialect: *dialect,
                startup_timeout: *startup_timeout,
                interactive_control: interactive_control.clone(),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::fair_limits::FairLimitsConfig;
    use super::super::fleet_projector::{
        FleetProjectorConfig, ProjectBoardSnapshot, ProjectPollResult,
    };
    use super::super::wake_coalesce::WakeCoalesceConfig;
    use super::*;
    use crate::features::af_cli::attach_plan::BoardProject;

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
    fn pm_turn_fixture() -> (Arc<DeskDb>, af_desk_db::SessionRecord, String) {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        let dir = std::env::temp_dir().join(format!("af-pm-turn-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (project, _) = db
            .create_project(&json!({ "name": "pm-turn", "path": dir.to_string_lossy() }))
            .expect("project");
        let (session, _, _) = db
            .ensure_role_session_with_archived("pm", Some(&project.id), false, &json!({}))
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

    #[tokio::test]
    async fn pm_turn_serves_only_the_grant_delivered_with_the_turn() {
        use super::super::role_wake::{WakeOrigin, WakeProvenance, authorize_role_wake};

        let (db, session, project_id) = pm_turn_fixture();
        let state = Arc::new(Batch3State::default());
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
}
