use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::{DbError, DeskDb, PmSwarmSlice, SliceState, slice_ref_for_plan};
use serde::Serialize;

use super::run_start::{ProjectRun, run_start_commits};
use crate::features::af_cli::attach_plan::{BoardProject, BoardSnapshot, parse_all_board_snapshot};
use crate::features::af_cli::cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};
use crate::http_primitives::run_db;
use crate::swarm_scope_core::{
    ActiveLease, ActiveRunScopeSnapshot, CandidateSliceScope, DEFAULT_FROZEN_PATHS,
    DEFAULT_STERILE_GIT_TIMEOUT, PlanSliceScopeVerdict, RuntimeConflict, ScopeDrift,
    WorktreeDirtyPaths, detect_worktree_dirty_paths_with_timeout, evaluate_runtime_overlaps,
    find_protected_root_hit, list_tracked_files_at_oid_with_timeout, normalize_scope_pattern,
    plan_slices_scope_check, resolve_frozen_paths_for_tree, resolve_head_oid_with_timeout,
    resolve_origin_default_oid_with_timeout, resolve_run_fork_points_with_timeout,
};

const AF_BOARD_TIMEOUT: Duration = Duration::from_secs(20);
const WHOLE_TREE_LEASE: &str = "**";
const OS_METADATA_FILES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// Future returned by `RunWorktreeResolver::run_worktrees`.
pub type RunWorktreeFuture<'a> =
    Pin<Box<dyn Future<Output = Result<BTreeMap<String, PathBuf>, String>> + Send + 'a>>;

/// Resolves `af` run ids to their worktree directories through `af` verbs only.
pub trait RunWorktreeResolver: Send + Sync {
    fn run_worktrees<'a>(&'a self, project_root: &'a Path) -> RunWorktreeFuture<'a>;
}

/// Resolver backed by the read-only `af status --all --board` verb.
#[derive(Debug, Clone)]
pub struct AfBoardRunWorktrees {
    home_dir: PathBuf,
}

impl AfBoardRunWorktrees {
    pub fn new(home_dir: PathBuf) -> Self {
        Self { home_dir }
    }
}

impl RunWorktreeResolver for AfBoardRunWorktrees {
    fn run_worktrees<'a>(&'a self, project_root: &'a Path) -> RunWorktreeFuture<'a> {
        Box::pin(async move {
            let argv = vec![
                "status".to_string(),
                "--all".to_string(),
                "--board".to_string(),
            ];
            let out = invoke_af_with_options(AfInvokeOptions {
                home_dir: &self.home_dir,
                cwd: project_root,
                argv: &argv,
                kind: AfCallKind::Read,
                human: false,
                timeout_override: Some(AF_BOARD_TIMEOUT),
                kill_grace_override: None,
                state_root_override: None,
                publish_credential: None,
            })
            .await
            .map_err(|err| format!("af_board_unavailable:{}", err.code))?;
            if out.timed_out || out.code != Some(0) {
                return Err("af_board_failed".to_string());
            }
            let board = parse_all_board_snapshot(&out.stdout)
                .map_err(|_| "af_board_unparseable".to_string())?;
            let mut map = BTreeMap::new();
            for project in &board.projects {
                for run in &project.runs {
                    if run.releases_lease() {
                        continue;
                    }
                    if let Some(worktree) = run.worktree.as_deref().filter(|w| !w.is_empty()) {
                        map.insert(run.run.clone(), PathBuf::from(worktree));
                    }
                }
            }
            Ok(map)
        })
    }
}

/// Runtime scope drift and computed conflicts for one project; observation only, never freezes or aborts a run.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ProjectScopeStatus {
    pub scope_drift: Vec<ScopeDrift>,
    pub conflicts: Vec<RuntimeConflict>,
    pub completion_withheld: bool,
    pub degraded: Option<String>,
}

/// Pure per-slice pre-check result plus any degradation noted while reading the project tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectPlanScopeCheck {
    pub verdicts: Vec<PlanSliceScopeVerdict>,
    pub degraded: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectBoardScopeMeasurement {
    pub status: ProjectScopeStatus,
    pub dirty_by_run: BTreeMap<String, Vec<String>>,
    pub released_run_ids: BTreeSet<String>,
}

fn slice_holds_lease(slice: &PmSwarmSlice) -> bool {
    let live = matches!(
        slice.state,
        SliceState::Approved | SliceState::Submitting | SliceState::Submitted | SliceState::Unknown
    );
    let owns_nothing = slice.af_run_id.is_none()
        && parse_declared(&slice.declared_owned_paths_json).is_some_and(|paths| paths.is_empty());
    live && !owns_nothing
}

fn parse_declared(raw: &str) -> Option<Vec<String>> {
    serde_json::from_str::<Vec<String>>(raw).ok()
}

/// Builds the ACTIVE lease set (approved, submitting, submitted slices) from a project's slices.
pub fn active_leases_from_slices(slices: &[PmSwarmSlice]) -> Vec<ActiveLease> {
    active_leases_from_slices_excluding_runs(slices, &BTreeSet::new())
}

fn latest_slice_id_by_plan_ref(slices: &[PmSwarmSlice]) -> BTreeMap<(String, String), String> {
    let mut latest = BTreeMap::new();
    for slice in slices {
        if let Some(plan_id) = slice.plan_id.as_deref()
            && let Some(slice_ref) = slice_ref_for_plan(plan_id, &slice.request_id)
        {
            latest.insert(
                (plan_id.to_string(), slice_ref.to_string()),
                slice.slice_id.clone(),
            );
        }
    }
    latest
}

fn is_superseded_plan_slice(
    slice: &PmSwarmSlice,
    latest_by_ref: &BTreeMap<(String, String), String>,
) -> bool {
    let Some(plan_id) = slice.plan_id.as_deref() else {
        return false;
    };
    let Some(slice_ref) = slice_ref_for_plan(plan_id, &slice.request_id) else {
        return false;
    };
    latest_by_ref
        .get(&(plan_id.to_string(), slice_ref.to_string()))
        .is_some_and(|latest_id| latest_id != &slice.slice_id)
}

pub fn active_leases_from_slices_excluding_runs(
    slices: &[PmSwarmSlice],
    released_run_ids: &BTreeSet<String>,
) -> Vec<ActiveLease> {
    let latest_by_ref = latest_slice_id_by_plan_ref(slices);
    slices
        .iter()
        .filter(|slice| slice_holds_lease(slice))
        .filter(|slice| !is_superseded_plan_slice(slice, &latest_by_ref))
        .filter(|slice| {
            !slice
                .af_run_id
                .as_deref()
                .is_some_and(|run_id| released_run_ids.contains(run_id))
        })
        .map(
            |slice| match parse_declared(&slice.declared_owned_paths_json) {
                Some(paths) => ActiveLease {
                    lease_id: slice.slice_id.clone(),
                    patterns: paths
                        .iter()
                        .map(|p| normalize_scope_pattern(p).unwrap_or_else(|_| p.clone()))
                        .collect(),
                    recovered_from_orphan: false,
                },
                None => ActiveLease {
                    lease_id: slice.slice_id.clone(),
                    patterns: vec![WHOLE_TREE_LEASE.to_string()],
                    recovered_from_orphan: true,
                },
            },
        )
        .collect()
}

pub fn live_dirty_leases(dirty_by_run: &BTreeMap<String, Vec<String>>) -> Vec<ActiveLease> {
    dirty_by_run
        .iter()
        .filter(|(_, paths)| !paths.is_empty())
        .map(|(run_id, paths)| ActiveLease {
            lease_id: format!("dirty:{run_id}"),
            patterns: paths.clone(),
            recovered_from_orphan: true,
        })
        .collect()
}

pub fn released_runs_from_board(board: &BoardSnapshot) -> BTreeSet<String> {
    board
        .projects
        .iter()
        .flat_map(released_runs_in_project)
        .collect()
}

pub fn released_runs_in_project(project: &BoardProject) -> BTreeSet<String> {
    let mut released = BTreeSet::new();
    for run in &project.runs {
        if run.releases_lease() {
            released.insert(run.run.clone());
        }
    }
    for card in &project.cards {
        if (card.card_state.eq_ignore_ascii_case("cancelled")
            || card.card_state.eq_ignore_ascii_case("canceled")
            || card.card_state.eq_ignore_ascii_case("aborted")
            || card.card_state.eq_ignore_ascii_case("failed")
            || card.card_state.eq_ignore_ascii_case("error")
            || card.card_state.eq_ignore_ascii_case("merged"))
            && let Some(run_id) = card.run.as_deref()
        {
            released.insert(run_id.to_string());
        }
    }
    released
}

struct ScopeEntry {
    slice_id: String,
    run_id: Option<String>,
    declared: Option<Vec<String>>,
    worktree: Option<PathBuf>,
    started_at: Option<String>,
}

struct ScopeMeasurement {
    runs: Vec<ActiveRunScopeSnapshot>,
    tracked: Vec<String>,
    degraded: BTreeSet<String>,
}

fn read_tracked_tree(
    project_root: &Path,
    degraded: &mut BTreeSet<String>,
) -> (Option<String>, Vec<String>) {
    let head = match resolve_head_oid_with_timeout(project_root, DEFAULT_STERILE_GIT_TIMEOUT) {
        Ok(oid) => oid,
        Err(err) => {
            degraded.insert(format!("project_head_unavailable:{err}"));
            return (None, Vec::new());
        }
    };
    match list_tracked_files_at_oid_with_timeout(project_root, &head, DEFAULT_STERILE_GIT_TIMEOUT) {
        Ok(tracked) => (Some(head), tracked),
        Err(err) => {
            degraded.insert(format!("tracked_tree_unavailable:{err}"));
            (Some(head), Vec::new())
        }
    }
}

fn is_os_metadata_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    OS_METADATA_FILES.contains(&name)
}

fn changed_from_every_fork(
    seen: WorktreeDirtyPaths,
    next: WorktreeDirtyPaths,
) -> WorktreeDirtyPaths {
    let committed: Vec<String> = seen
        .committed
        .into_iter()
        .filter(|path| next.committed.contains(path))
        .collect();
    let uncommitted: BTreeSet<String> = seen
        .uncommitted
        .into_iter()
        .chain(next.uncommitted)
        .collect();
    let all_paths: BTreeSet<String> = committed.iter().chain(&uncommitted).cloned().collect();
    WorktreeDirtyPaths {
        committed,
        uncommitted: uncommitted.into_iter().collect(),
        all_paths: all_paths.into_iter().collect(),
    }
}

pub(super) fn scan_run_changes(
    worktree: &Path,
    started_at: Option<&str>,
    project_head: &str,
    merged_from: Option<&str>,
) -> Result<WorktreeDirtyPaths, String> {
    if !worktree.is_dir() {
        return Err("worktree_missing".to_string());
    }
    let forks = resolve_run_fork_points_with_timeout(
        worktree,
        started_at,
        project_head,
        merged_from,
        DEFAULT_STERILE_GIT_TIMEOUT,
    )
    .map_err(|err| err.to_string())?;
    let mut changed: Option<WorktreeDirtyPaths> = None;
    for fork in &forks {
        let next =
            detect_worktree_dirty_paths_with_timeout(worktree, fork, DEFAULT_STERILE_GIT_TIMEOUT)
                .map_err(|err| err.to_string())?
                .without_harness_runtime_paths();
        changed = Some(match changed {
            Some(seen) => changed_from_every_fork(seen, next),
            None => next,
        });
    }
    changed.ok_or_else(|| "fork_point_unavailable".to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunPathConflicts {
    pub conflicts: Vec<RuntimeConflict>,
    pub unmeasured: BTreeSet<String>,
}

pub fn measure_run_path_conflicts(
    project_root: &Path,
    worktrees: &BTreeMap<String, PathBuf>,
    started_at: &BTreeMap<String, String>,
) -> RunPathConflicts {
    let Ok(project_head) = resolve_head_oid_with_timeout(project_root, DEFAULT_STERILE_GIT_TIMEOUT)
    else {
        return RunPathConflicts {
            conflicts: Vec::new(),
            unmeasured: worktrees.keys().cloned().collect(),
        };
    };
    let origin_default =
        resolve_origin_default_oid_with_timeout(project_root, DEFAULT_STERILE_GIT_TIMEOUT)
            .ok()
            .flatten();
    let mut runs = Vec::with_capacity(worktrees.len());
    let mut unmeasured = BTreeSet::new();
    for (run_id, worktree) in worktrees.iter().filter(|(_, path)| path.is_dir()) {
        match scan_run_changes(
            worktree,
            started_at.get(run_id).map(String::as_str),
            &project_head,
            origin_default.as_deref(),
        ) {
            Ok(paths) => runs.push(ActiveRunScopeSnapshot {
                run_id: run_id.clone(),
                slice_id: None,
                declared_owned_paths: None,
                dirty_paths: paths
                    .all_paths
                    .into_iter()
                    .filter(|path| {
                        find_protected_root_hit(path).is_none() && !is_os_metadata_file(path)
                    })
                    .collect(),
            }),
            Err(_) => {
                unmeasured.insert(run_id.clone());
            }
        }
    }
    RunPathConflicts {
        conflicts: evaluate_runtime_overlaps(&runs, &[], &[]).conflicts,
        unmeasured,
    }
}

fn measure_scope(project_root: &Path, entries: Vec<ScopeEntry>) -> ScopeMeasurement {
    let mut degraded = BTreeSet::new();
    let (project_head, tracked) = read_tracked_tree(project_root, &mut degraded);
    let mut runs = Vec::with_capacity(entries.len());
    for entry in entries {
        let label = entry
            .run_id
            .clone()
            .unwrap_or_else(|| entry.slice_id.clone());
        if entry.declared.is_none() {
            degraded.insert(format!("declared_scope_unparseable:{}", entry.slice_id));
        }
        let dirty_paths = match (&entry.worktree, &project_head) {
            (Some(worktree), Some(head)) => {
                match scan_run_changes(worktree, entry.started_at.as_deref(), head, None) {
                    Ok(dirty) => dirty.all_paths,
                    Err(err) => {
                        degraded.insert(format!("worktree_scan_failed:{label}:{err}"));
                        Vec::new()
                    }
                }
            }
            (Some(_), None) => {
                degraded.insert(format!("worktree_scan_skipped:{label}"));
                Vec::new()
            }
            (None, _) => {
                if entry.run_id.is_some() {
                    degraded.insert(format!("worktree_unresolved:{label}"));
                }
                Vec::new()
            }
        };
        runs.push(ActiveRunScopeSnapshot {
            run_id: label,
            slice_id: Some(entry.slice_id),
            declared_owned_paths: entry.declared,
            dirty_paths,
        });
    }
    ScopeMeasurement {
        runs,
        tracked,
        degraded,
    }
}

pub(super) fn default_frozen_for_tree(tracked: &[String]) -> Vec<String> {
    let templates: Vec<String> = DEFAULT_FROZEN_PATHS
        .iter()
        .map(|p| (*p).to_string())
        .collect();
    resolve_frozen_paths_for_tree(&templates, tracked)
}

fn join_degraded(degraded: BTreeSet<String>) -> Option<String> {
    if degraded.is_empty() {
        None
    } else {
        Some(degraded.into_iter().collect::<Vec<_>>().join("; "))
    }
}

/// Same as `compute_project_scope_status` with an explicit worktree resolver.
#[cfg(test)]
pub async fn compute_project_scope_status_with(
    db: &Arc<DeskDb>,
    project_id: &str,
    project_root: &Path,
    resolver: &dyn RunWorktreeResolver,
) -> Result<ProjectScopeStatus, DbError> {
    let listed_project = project_id.to_string();
    let active: Vec<PmSwarmSlice> = run_db(db, move |db| db.list_pm_swarm_slices(&listed_project))
        .await?
        .into_iter()
        .filter(slice_holds_lease)
        .collect();
    if active.is_empty() {
        return Ok(ProjectScopeStatus::default());
    }

    let mut degraded = BTreeSet::new();
    let worktrees = if active.iter().any(|slice| slice.af_run_id.is_some()) {
        match resolver.run_worktrees(project_root).await {
            Ok(map) => map,
            Err(reason) => {
                degraded.insert(reason);
                BTreeMap::new()
            }
        }
    } else {
        BTreeMap::new()
    };

    let entries: Vec<ScopeEntry> = active
        .iter()
        .map(|slice| ScopeEntry {
            slice_id: slice.slice_id.clone(),
            run_id: slice.af_run_id.clone(),
            declared: parse_declared(&slice.declared_owned_paths_json),
            worktree: slice
                .af_run_id
                .as_ref()
                .and_then(|run| worktrees.get(run).cloned()),
            started_at: None,
        })
        .collect();

    let root = project_root.to_path_buf();
    let measurement = match tokio::task::spawn_blocking(move || measure_scope(&root, entries)).await
    {
        Ok(measurement) => measurement,
        Err(err) => {
            degraded.insert(format!("scope_measure_failed:{err}"));
            return Ok(ProjectScopeStatus {
                degraded: join_degraded(degraded),
                ..ProjectScopeStatus::default()
            });
        }
    };
    degraded.extend(measurement.degraded);

    let frozen = default_frozen_for_tree(&measurement.tracked);
    let drift_report = evaluate_runtime_overlaps(&measurement.runs, &frozen, &measurement.tracked);
    let ownership_runs: Vec<ActiveRunScopeSnapshot> = measurement
        .runs
        .iter()
        .map(|run| ActiveRunScopeSnapshot {
            dirty_paths: run
                .dirty_paths
                .iter()
                .filter(|path| find_protected_root_hit(path).is_none())
                .cloned()
                .collect(),
            ..run.clone()
        })
        .collect();
    let conflict_report = evaluate_runtime_overlaps(&ownership_runs, &frozen, &measurement.tracked);

    let conflicts = conflict_report.conflicts;
    Ok(ProjectScopeStatus {
        scope_drift: drift_report.scope_drifts,
        completion_withheld: !conflicts.is_empty(),
        conflicts,
        degraded: join_degraded(degraded),
    })
}

pub async fn compute_project_scope_status_for_board(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_id: &str,
    project_root: &Path,
    board: Option<&BoardSnapshot>,
    extra_excluded_runs: &BTreeSet<String>,
) -> Result<ProjectBoardScopeMeasurement, DbError> {
    let mut released_run_ids = board.map(released_runs_from_board).unwrap_or_default();
    released_run_ids.extend(extra_excluded_runs.iter().cloned());

    let listed_project = project_id.to_string();
    let all_project_slices = run_db(db, move |db| db.list_pm_swarm_slices(&listed_project)).await?;
    let latest_by_ref = latest_slice_id_by_plan_ref(&all_project_slices);
    let active: Vec<PmSwarmSlice> = all_project_slices
        .into_iter()
        .filter(slice_holds_lease)
        .filter(|slice| !is_superseded_plan_slice(slice, &latest_by_ref))
        .filter(|slice| {
            !slice
                .af_run_id
                .as_deref()
                .is_some_and(|run_id| released_run_ids.contains(run_id))
        })
        .collect();
    if active.is_empty() {
        return Ok(ProjectBoardScopeMeasurement {
            status: ProjectScopeStatus::default(),
            dirty_by_run: BTreeMap::new(),
            released_run_ids,
        });
    }

    let mut degraded = BTreeSet::new();
    let mut worktrees = BTreeMap::new();
    match board {
        Some(snapshot) => {
            for project in &snapshot.projects {
                for run in &project.runs {
                    if released_run_ids.contains(&run.run) {
                        continue;
                    }
                    if let Some(worktree) = run.worktree.as_deref().filter(|w| !w.is_empty()) {
                        worktrees.insert(run.run.clone(), PathBuf::from(worktree));
                    }
                }
            }
        }
        None => {
            if active.iter().any(|slice| slice.af_run_id.is_some()) {
                degraded.insert("af_board_unavailable".to_string());
            }
        }
    }

    let project_run = |run: &String| -> ProjectRun { (project_root.to_path_buf(), run.clone()) };
    let runs = active
        .iter()
        .filter_map(|slice| slice.af_run_id.as_ref())
        .filter(|run| worktrees.contains_key(*run))
        .map(project_run)
        .collect();
    let started_at = run_start_commits(data_dir, runs).await;

    let entries: Vec<ScopeEntry> = active
        .iter()
        .map(|slice| ScopeEntry {
            slice_id: slice.slice_id.clone(),
            run_id: slice.af_run_id.clone(),
            declared: parse_declared(&slice.declared_owned_paths_json),
            worktree: slice
                .af_run_id
                .as_ref()
                .and_then(|run| worktrees.get(run).cloned()),
            started_at: slice
                .af_run_id
                .as_ref()
                .and_then(|run| started_at.get(&project_run(run)).cloned()),
        })
        .collect();

    let root = project_root.to_path_buf();
    let measurement = match tokio::task::spawn_blocking(move || measure_scope(&root, entries)).await
    {
        Ok(measurement) => measurement,
        Err(err) => {
            degraded.insert(format!("scope_measure_failed:{err}"));
            return Ok(ProjectBoardScopeMeasurement {
                status: ProjectScopeStatus {
                    completion_withheld: true,
                    degraded: join_degraded(degraded),
                    ..ProjectScopeStatus::default()
                },
                dirty_by_run: BTreeMap::new(),
                released_run_ids,
            });
        }
    };
    degraded.extend(measurement.degraded);

    let dirty_by_run: BTreeMap<String, Vec<String>> = measurement
        .runs
        .iter()
        .map(|run| (run.run_id.clone(), run.dirty_paths.clone()))
        .collect();
    let frozen = default_frozen_for_tree(&measurement.tracked);
    let drift_report = evaluate_runtime_overlaps(&measurement.runs, &frozen, &measurement.tracked);
    let ownership_runs: Vec<ActiveRunScopeSnapshot> = measurement
        .runs
        .iter()
        .map(|run| ActiveRunScopeSnapshot {
            dirty_paths: run
                .dirty_paths
                .iter()
                .filter(|path| find_protected_root_hit(path).is_none())
                .cloned()
                .collect(),
            ..run.clone()
        })
        .collect();
    let conflict_report = evaluate_runtime_overlaps(&ownership_runs, &frozen, &measurement.tracked);

    let degraded_reason = join_degraded(degraded);
    let conflicts = conflict_report.conflicts;
    let scope_drift = drift_report.scope_drifts;
    let completion_withheld =
        !conflicts.is_empty() || !scope_drift.is_empty() || degraded_reason.is_some();
    Ok(ProjectBoardScopeMeasurement {
        status: ProjectScopeStatus {
            scope_drift,
            completion_withheld,
            conflicts,
            degraded: degraded_reason,
        },
        dirty_by_run,
        released_run_ids,
    })
}

/// Runs the pure `plan_slices` scope pre-check against the project's ACTIVE leases and the tracked tree at `base_oid`; an unusable `base_oid` rejects every candidate with `invalid_base_oid`.
pub async fn plan_slices_scope_check_for_project_at_oid(
    db: &Arc<DeskDb>,
    project_id: &str,
    project_root: &Path,
    base_oid: &str,
    candidates: &[CandidateSliceScope],
) -> Result<ProjectPlanScopeCheck, DbError> {
    let listed_project = project_id.to_string();
    let slices = run_db(db, move |db| db.list_pm_swarm_slices(&listed_project)).await?;
    let leases = active_leases_from_slices(&slices);
    let root = project_root.to_path_buf();
    let oid = base_oid.to_string();
    let listed = tokio::task::spawn_blocking(move || {
        list_tracked_files_at_oid_with_timeout(&root, &oid, DEFAULT_STERILE_GIT_TIMEOUT)
    })
    .await;
    let tracked = match listed {
        Ok(Ok(tracked)) => tracked,
        Ok(Err(_)) | Err(_) => {
            return Ok(ProjectPlanScopeCheck {
                verdicts: candidates
                    .iter()
                    .map(|candidate| PlanSliceScopeVerdict {
                        slice_id: candidate.slice_id.clone(),
                        accepted: false,
                        reason_code: Some("invalid_base_oid"),
                        rejection: None,
                        normalized_owned_paths: Vec::new(),
                    })
                    .collect(),
                degraded: None,
            });
        }
    };
    let frozen = default_frozen_for_tree(&tracked);
    Ok(ProjectPlanScopeCheck {
        verdicts: plan_slices_scope_check(candidates, &leases, &frozen, &tracked),
        degraded: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestration::pm_runtime::diff_summary_lines;
    use crate::orchestration::run_start::fake_retro;
    use crate::swarm_scope_core::ScopeDriftKind;
    use af_desk_db::{NewPmSwarmSlice, SliceMode, SliceProvenance};
    use std::fs;
    use uuid::Uuid;

    struct FakeResolver(Result<BTreeMap<String, PathBuf>, String>);

    impl RunWorktreeResolver for FakeResolver {
        fn run_worktrees<'a>(&'a self, _project_root: &'a Path) -> RunWorktreeFuture<'a> {
            let result = self.0.clone();
            Box::pin(async move { result })
        }
    }

    struct TempRepo {
        root: PathBuf,
        main_dir: PathBuf,
        base_oid: String,
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = crate::git_env::git_std_command()
            .env("GIT_OPTIONAL_LOCKS", "0")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    impl TempRepo {
        fn init() -> Self {
            let root = std::env::temp_dir().join(format!("af-scope-runtime-{}", Uuid::new_v4()));
            let main_dir = root.join("main");
            for krate in ["a", "b"] {
                fs::create_dir_all(main_dir.join(format!("crates/{krate}/src"))).expect("mkdir");
                fs::write(
                    main_dir.join(format!("crates/{krate}/src/lib.rs")),
                    "pub fn f() {}\n",
                )
                .expect("write lib");
            }
            fs::write(main_dir.join("Cargo.lock"), "# lock\n").expect("write lock");
            fs::write(
                main_dir.join(".gitignore"),
                ".claude/settings.local.json\n.agent-flow/runs/\n",
            )
            .expect("write gitignore");
            git(&main_dir, &["init", "-b", "main"]);
            git(&main_dir, &["config", "user.name", "Test"]);
            git(&main_dir, &["config", "user.email", "test@example.com"]);
            git(&main_dir, &["add", "."]);
            git(&main_dir, &["commit", "-m", "init"]);
            let base_oid = git(&main_dir, &["rev-parse", "HEAD"]);
            fake_retro::install(&root);
            Self {
                root,
                main_dir,
                base_oid,
            }
        }

        fn add_worktree(&self, name: &str) -> PathBuf {
            let wt = self.root.join(name);
            git(
                &self.main_dir,
                &[
                    "worktree",
                    "add",
                    "-b",
                    name,
                    wt.to_str().expect("wt path"),
                    &self.base_oid,
                ],
            );
            wt
        }
    }

    fn test_db() -> Arc<DeskDb> {
        let db = DeskDb::open_in_memory(None).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) \
                 VALUES ('p1', 'p1', 'p1', '/tmp/p1', 'app', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed project");
        Arc::new(db)
    }

    fn add_slice(db: &DeskDb, id: &str, owned: &str, state: &str, run: Option<&str>) {
        db.create_pm_swarm_slice(NewPmSwarmSlice {
            slice_id: id.to_string(),
            project_id: "p1".to_string(),
            mode: SliceMode::Plan,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: owned.to_string(),
            plan_id: None,
            plan_sha: None,
            authorized_estop_epoch: 0,
            request_id: format!("req-{id}"),
            pinned_provider: "claude".to_string(),
            pinned_model: "m".to_string(),
            pinned_effort: None,
        })
        .expect("create slice");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE pm_swarm_slices SET state = ?2, af_run_id = ?3 WHERE slice_id = ?1",
                (id, state, run),
            )?;
            Ok(())
        })
        .expect("set slice state");
    }

    fn resolver(entries: &[(&str, &Path)]) -> FakeResolver {
        FakeResolver(Ok(entries
            .iter()
            .map(|(run, wt)| ((*run).to_string(), wt.to_path_buf()))
            .collect()))
    }

    #[tokio::test]
    async fn no_active_slices_yields_empty_status() {
        let repo = TempRepo::init();
        let db = test_db();
        add_slice(&db, "s1", "[\"crates/a/**\"]", "draft", None);
        let status = compute_project_scope_status_with(&db, "p1", &repo.main_dir, &resolver(&[]))
            .await
            .expect("status");
        assert_eq!(status, ProjectScopeStatus::default());
    }

    #[tokio::test]
    async fn disjoint_in_scope_edits_report_no_drift_or_conflict() {
        let repo = TempRepo::init();
        let wt_a = repo.add_worktree("wt-a");
        let wt_b = repo.add_worktree("wt-b");
        fs::write(wt_a.join("crates/a/src/lib.rs"), "pub fn f() { 1; }\n").expect("edit a");
        fs::write(wt_b.join("crates/b/src/lib.rs"), "pub fn f() { 2; }\n").expect("edit b");
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        add_slice(&db, "sb", "[\"crates/b/**\"]", "submitted", Some("run-b"));
        let status = compute_project_scope_status_with(
            &db,
            "p1",
            &repo.main_dir,
            &resolver(&[("run-a", &wt_a), ("run-b", &wt_b)]),
        )
        .await
        .expect("status");
        assert!(status.scope_drift.is_empty(), "{:?}", status.scope_drift);
        assert!(status.conflicts.is_empty(), "{:?}", status.conflicts);
        assert!(!status.completion_withheld);
        assert_eq!(status.degraded, None);
    }

    #[tokio::test]
    async fn cross_scope_edit_reports_drift_conflict_and_withholds_completion() {
        let repo = TempRepo::init();
        let wt_a = repo.add_worktree("wt-a");
        let wt_b = repo.add_worktree("wt-b");
        fs::write(wt_a.join("crates/b/src/lib.rs"), "pub fn f() { 9; }\n").expect("edit a->b");
        fs::write(wt_b.join("crates/b/src/lib.rs"), "pub fn f() { 2; }\n").expect("edit b");
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        add_slice(&db, "sb", "[\"crates/b/**\"]", "submitted", Some("run-b"));
        let status = compute_project_scope_status_with(
            &db,
            "p1",
            &repo.main_dir,
            &resolver(&[("run-a", &wt_a), ("run-b", &wt_b)]),
        )
        .await
        .expect("status");
        assert!(
            status.scope_drift.iter().any(|d| d.run_id == "run-a"
                && d.path == "crates/b/src/lib.rs"
                && d.kind == ScopeDriftKind::OutsideOwnedScope),
            "{:?}",
            status.scope_drift
        );
        assert_eq!(status.conflicts.len(), 1, "{:?}", status.conflicts);
        assert!(
            status.conflicts[0]
                .overlapping_paths
                .contains(&"crates/b/src/lib.rs".to_string())
        );
        assert!(status.completion_withheld);
    }

    #[tokio::test]
    async fn committed_edits_in_worktrees_are_measured_from_fork_point() {
        let repo = TempRepo::init();
        let wt_a = repo.add_worktree("wt-a");
        fs::write(wt_a.join("crates/b/src/lib.rs"), "pub fn f() { 7; }\n").expect("edit");
        git(&wt_a, &["add", "."]);
        git(&wt_a, &["commit", "-m", "stray commit"]);
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        let status = compute_project_scope_status_with(
            &db,
            "p1",
            &repo.main_dir,
            &resolver(&[("run-a", &wt_a)]),
        )
        .await
        .expect("status");
        assert!(
            status
                .scope_drift
                .iter()
                .any(|d| d.path == "crates/b/src/lib.rs"
                    && d.kind == ScopeDriftKind::OutsideOwnedScope),
            "{:?}",
            status.scope_drift
        );
    }

    #[tokio::test]
    async fn unresolvable_worktree_is_degraded_not_guessed() {
        let repo = TempRepo::init();
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        add_slice(&db, "sb", "[\"crates/b/**\"]", "approved", None);
        let status = compute_project_scope_status_with(&db, "p1", &repo.main_dir, &resolver(&[]))
            .await
            .expect("status");
        let degraded = status.degraded.expect("degraded");
        assert!(degraded.contains("worktree_unresolved:run-a"), "{degraded}");
        assert!(!degraded.contains("sb"), "{degraded}");
        assert!(status.conflicts.is_empty());
        assert!(!status.completion_withheld);
    }

    #[tokio::test]
    async fn resolver_failure_is_reported_as_degraded() {
        let repo = TempRepo::init();
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        let status = compute_project_scope_status_with(
            &db,
            "p1",
            &repo.main_dir,
            &FakeResolver(Err("af_board_failed".to_string())),
        )
        .await
        .expect("status");
        let degraded = status.degraded.expect("degraded");
        assert!(degraded.contains("af_board_failed"), "{degraded}");
    }

    #[tokio::test]
    async fn declared_overlap_between_active_slices_withholds_completion() {
        let repo = TempRepo::init();
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "approved", None);
        add_slice(&db, "sb", "[\"crates/a/src/**\"]", "submitting", None);
        let status = compute_project_scope_status_with(&db, "p1", &repo.main_dir, &resolver(&[]))
            .await
            .expect("status");
        assert_eq!(status.conflicts.len(), 1, "{:?}", status.conflicts);
        assert!(!status.conflicts[0].declared_overlaps.is_empty());
        assert!(status.completion_withheld);
    }

    #[tokio::test]
    async fn protected_ignored_writes_drift_without_false_conflict_and_harness_runs_are_ignored() {
        let repo = TempRepo::init();
        let wt_a = repo.add_worktree("wt-a");
        let wt_b = repo.add_worktree("wt-b");
        for wt in [&wt_a, &wt_b] {
            fs::create_dir_all(wt.join(".claude")).expect("mkdir .claude");
            fs::write(wt.join(".claude/settings.local.json"), "{}\n").expect("write protected");
            fs::create_dir_all(wt.join(".agent-flow/runs")).expect("mkdir runs");
            fs::write(wt.join(".agent-flow/runs/state.log"), "x\n").expect("write run log");
        }
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        add_slice(&db, "sb", "[\"crates/b/**\"]", "submitted", Some("run-b"));
        let status = compute_project_scope_status_with(
            &db,
            "p1",
            &repo.main_dir,
            &resolver(&[("run-a", &wt_a), ("run-b", &wt_b)]),
        )
        .await
        .expect("status");
        let protected: Vec<_> = status
            .scope_drift
            .iter()
            .filter(|d| d.kind == ScopeDriftKind::ProtectedPathTouched)
            .collect();
        assert_eq!(protected.len(), 2, "{:?}", status.scope_drift);
        assert!(
            protected
                .iter()
                .all(|d| d.path.eq_ignore_ascii_case(".claude/settings.local.json")),
            "{protected:?}"
        );
        assert!(status.conflicts.is_empty(), "{:?}", status.conflicts);
        assert!(!status.completion_withheld);
    }

    #[tokio::test]
    async fn plan_check_for_project_rejects_active_lease_overlap_and_accepts_disjoint() {
        let repo = TempRepo::init();
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "approved", None);
        add_slice(&db, "old", "[\"crates/b/**\"]", "withdrawn", None);
        let check = plan_slices_scope_check_for_project_at_oid(
            &db,
            "p1",
            &repo.main_dir,
            &repo.base_oid,
            &[
                CandidateSliceScope {
                    slice_id: "c1".to_string(),
                    owned_paths: vec!["crates/a/src/**".to_string()],
                },
                CandidateSliceScope {
                    slice_id: "c2".to_string(),
                    owned_paths: vec!["crates/b/**".to_string()],
                },
            ],
        )
        .await
        .expect("check");
        assert_eq!(check.degraded, None);
        assert_eq!(check.verdicts[0].reason_code, Some("overlaps_active_lease"));
        assert!(!check.verdicts[0].accepted);
        assert!(check.verdicts[1].accepted, "{:?}", check.verdicts[1]);
    }

    fn candidate(id: &str, path: &str) -> CandidateSliceScope {
        CandidateSliceScope {
            slice_id: id.to_string(),
            owned_paths: vec![path.to_string()],
        }
    }

    #[tokio::test]
    async fn plan_check_uses_the_tree_at_base_oid_not_head() {
        let repo = TempRepo::init();
        let db = test_db();
        fs::create_dir_all(repo.main_dir.join("sub")).expect("mkdir");
        fs::write(repo.main_dir.join("sub/pnpm-lock.yaml"), "fn x() {}\n").expect("write");
        git(&repo.main_dir, &["add", "."]);
        git(&repo.main_dir, &["commit", "-m", "add old"]);
        let with_old = git(&repo.main_dir, &["rev-parse", "HEAD"]);
        git(&repo.main_dir, &["rm", "-q", "sub/pnpm-lock.yaml"]);
        git(&repo.main_dir, &["commit", "-m", "drop old"]);
        let head = git(&repo.main_dir, &["rev-parse", "HEAD"]);
        let candidates = [candidate("c", "sub/pnpm-lock.yaml")];

        let at_old = plan_slices_scope_check_for_project_at_oid(
            &db,
            "p1",
            &repo.main_dir,
            &with_old,
            &candidates,
        )
        .await
        .expect("check");
        assert_eq!(at_old.verdicts[0].reason_code, Some("frozen_path"));
        assert!(!at_old.verdicts[0].accepted);

        let at_head = plan_slices_scope_check_for_project_at_oid(
            &db,
            "p1",
            &repo.main_dir,
            &head,
            &candidates,
        )
        .await
        .expect("check");
        assert!(at_head.verdicts[0].accepted, "{:?}", at_head.verdicts[0]);
    }

    #[tokio::test]
    async fn plan_check_rejects_every_slice_for_an_invalid_or_unknown_base_oid() {
        let repo = TempRepo::init();
        let db = test_db();
        let candidates = [
            candidate("c1", "crates/a/**"),
            candidate("c2", "crates/b/**"),
        ];
        for oid in ["not-hex", "", &"0".repeat(40)] {
            let check = plan_slices_scope_check_for_project_at_oid(
                &db,
                "p1",
                &repo.main_dir,
                oid,
                &candidates,
            )
            .await
            .expect("check");
            assert_eq!(check.verdicts.len(), 2);
            assert!(
                check
                    .verdicts
                    .iter()
                    .all(|v| !v.accepted && v.reason_code == Some("invalid_base_oid")),
                "{oid}: {:?}",
                check.verdicts
            );
        }
    }

    #[tokio::test]
    async fn a_task_that_owns_no_files_needs_no_repository() {
        let dir = std::env::temp_dir().join(format!("af-no-repo-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = test_db();
        add_slice(&db, "s-draft", "[]", "approved", None);
        add_slice(&db, "s-turn", "[]", "submitted", None);
        let none = BTreeSet::new();
        let measure = || compute_project_scope_status_for_board(&db, &dir, "p1", &dir, None, &none);
        let quiet = measure().await.expect("measure").status;
        assert!(!quiet.completion_withheld, "{:?}", quiet.degraded);
        assert!(quiet.degraded.is_none(), "{:?}", quiet.degraded);
        add_slice(&db, "s-code", "[\"a/**\"]", "approved", None);
        let held = measure().await.expect("measure").status;
        assert!(held.completion_withheld);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn board_with_run(run: &str, worktree: &Path, provider: &str) -> BoardSnapshot {
        BoardSnapshot {
            projects: vec![BoardProject {
                id: "p1".to_string(),
                runs: vec![crate::features::af_cli::attach_plan::BoardRun {
                    run: run.to_string(),
                    desired: Some("live".to_string()),
                    card_state: Some("WORKING".to_string()),
                    worktree: Some(worktree.display().to_string()),
                    provider: Some(provider.to_string()),
                    ..crate::features::af_cli::attach_plan::BoardRun::default()
                }],
                ..BoardProject::default()
            }],
        }
    }

    async fn measure_run_a(
        repo: &TempRepo,
        worktree: &Path,
        provider: &str,
    ) -> ProjectBoardScopeMeasurement {
        let db = test_db();
        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        compute_project_scope_status_for_board(
            &db,
            &repo.root,
            "p1",
            &repo.main_dir,
            Some(&board_with_run("run-a", worktree, provider)),
            &BTreeSet::new(),
        )
        .await
        .expect("measure")
    }

    fn run_started_while_the_project_is_on_an_older_branch() -> (TempRepo, PathBuf) {
        let mut repo = TempRepo::init();
        git(&repo.main_dir, &["branch", "old-feature"]);
        fs::write(
            repo.main_dir.join("crates/b/src/lib.rs"),
            "pub fn moved_on() {}\n",
        )
        .expect("advance main");
        git(&repo.main_dir, &["commit", "-q", "-am", "main moves on"]);
        repo.base_oid = git(&repo.main_dir, &["rev-parse", "HEAD"]);
        fake_retro::answer_base(&repo.root, &repo.base_oid);
        git(&repo.main_dir, &["checkout", "-q", "old-feature"]);
        let worktree = repo.add_worktree("int-run-a");
        (repo, worktree)
    }

    fn reattach(repo: &TempRepo, worktree: &Path, branch: &str) {
        let path = worktree.to_str().expect("worktree path");
        git(&repo.main_dir, &["worktree", "remove", "--force", path]);
        git(&repo.main_dir, &["worktree", "add", "-q", path, branch]);
    }

    fn recreate_the_run_branch(repo: &TempRepo, worktree: &Path) -> PathBuf {
        let head = git(worktree, &["rev-parse", "HEAD"]);
        git(worktree, &["checkout", "-q", "--detach"]);
        git(worktree, &["branch", "-D", "int-run-a"]);
        git(worktree, &["branch", "int-run-a"]);
        let log = repo.main_dir.join(".git/logs/refs/heads/int-run-a");
        let first = fs::read_to_string(&log).expect("read log");
        assert!(
            first.starts_with(&format!("{} {head} ", "0".repeat(40))),
            "{first}"
        );
        log
    }

    async fn summary_of_run_a(repo: &TempRepo, worktree: &Path) -> Vec<String> {
        let run = (repo.main_dir.clone(), "run-a".to_string());
        let started_at = run_start_commits(&repo.root, vec![run.clone()]).await;
        diff_summary_lines(
            &repo.main_dir,
            worktree,
            started_at.get(&run).map(String::as_str),
        )
        .expect("summary")
    }

    async fn assert_b_is_reported(repo: &TempRepo, worktree: &Path, case: &str) {
        let path = "crates/b/src/lib.rs";
        let measured = measure_run_a(repo, worktree, "never-seen-cli").await;
        assert!(
            measured.status.scope_drift.iter().any(|d| d.path == path),
            "{case}: {:?}",
            measured.status
        );
        assert!(measured.status.completion_withheld, "{case}");
        assert!(
            live_dirty_leases(&measured.dirty_by_run)
                .iter()
                .any(|lease| lease.patterns.iter().any(|p| p == path)),
            "{case}"
        );
        let summary = summary_of_run_a(repo, worktree).await;
        assert!(
            summary.iter().any(|line| line.ends_with(path)),
            "{case}: {summary:?}"
        );
    }

    #[tokio::test]
    async fn a_project_folder_on_an_older_branch_does_not_blame_a_run_for_older_commits() {
        let (repo, worktree) = run_started_while_the_project_is_on_an_older_branch();
        for provider in af_desk_db::settings::KNOWN_PROVIDER_IDS
            .iter()
            .chain(&["never-seen-cli"])
        {
            let measured = measure_run_a(&repo, &worktree, provider).await;
            assert!(
                measured.status.scope_drift.is_empty(),
                "{provider}: {:?}",
                measured.status
            );
            assert!(!measured.status.completion_withheld, "{provider}");
            assert!(
                live_dirty_leases(&measured.dirty_by_run).is_empty(),
                "{provider}"
            );
        }
        assert_eq!(summary_of_run_a(&repo, &worktree).await.len(), 1);
        assert_eq!(fake_retro::calls(&repo.root), ["retro --run run-a --json"]);
    }

    #[tokio::test]
    async fn a_real_edit_outside_the_owned_paths_is_still_reported() {
        let (repo, worktree) = run_started_while_the_project_is_on_an_older_branch();
        let outside = worktree.join("crates/b/src/lib.rs");
        fs::write(&outside, "pub fn trespass() {}\n").expect("edit outside");
        assert_b_is_reported(&repo, &worktree, "uncommitted").await;

        git(&worktree, &["commit", "-q", "-am", "outside"]);
        assert_b_is_reported(&repo, &worktree, "committed").await;

        reattach(&repo, &worktree, "int-run-a");
        assert_b_is_reported(&repo, &worktree, "on a re-attached worktree").await;

        git(&worktree, &["checkout", "-q", "-b", "branch-of-the-worker"]);
        assert_b_is_reported(&repo, &worktree, "on a new branch").await;

        let head = git(&worktree, &["rev-parse", "HEAD"]);
        git(
            &repo.main_dir,
            &["update-ref", "refs/remotes/origin/main", &head],
        );
        git(
            &repo.main_dir,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );
        assert_b_is_reported(&repo, &worktree, "on the remote").await;

        git(
            &worktree,
            &["branch", "-m", "int-run-a", "renamed-by-the-worker"],
        );
        assert_b_is_reported(&repo, &worktree, "run branch renamed").await;
        git(
            &worktree,
            &["branch", "-m", "renamed-by-the-worker", "int-run-a"],
        );

        let entries = git(&worktree, &["reflog", "show", "--format=%H", "int-run-a"])
            .lines()
            .count();
        let oldest = format!("int-run-a@{{{}}}", entries - 1);
        git(&worktree, &["reflog", "delete", &oldest]);
        assert_b_is_reported(&repo, &worktree, "oldest history removed").await;

        git(&worktree, &["reflog", "expire", "--expire=now", "--all"]);
        assert_b_is_reported(&repo, &worktree, "history removed").await;

        let log = recreate_the_run_branch(&repo, &worktree);
        assert_b_is_reported(&repo, &worktree, "run branch made again").await;

        let head = git(&worktree, &["rev-parse", "HEAD"]);
        fs::write(
            &log,
            format!("{} {head} t <t@t> 0 +0000\tforged\n", "0".repeat(40)),
        )
        .expect("forge log");
        assert_b_is_reported(&repo, &worktree, "first record forged").await;
    }

    #[tokio::test]
    async fn an_unusable_start_commit_does_not_hide_a_committed_trespass() {
        let one_run = |run: &str, base: &str| {
            format!("echo '{{\"runs\":[{{\"run\":\"{run}\",\"base_sha\":\"{base}\"}}]}}'")
        };
        for answer in [
            "exit 2".to_string(),
            "exec sleep 30".to_string(),
            "echo broken".to_string(),
            "echo '{\"runs\":[]}'".to_string(),
            one_run("run-a", "unknown"),
            one_run("run-a", "HEAD"),
            one_run("run-b", &"1".repeat(40)),
            one_run("run-a", &"1".repeat(40)),
        ] {
            let (repo, worktree) = run_started_while_the_project_is_on_an_older_branch();
            fake_retro::answer(&repo.root, &answer);
            fs::write(
                worktree.join("crates/b/src/lib.rs"),
                "pub fn trespass() {}\n",
            )
            .expect("edit outside");
            git(&worktree, &["commit", "-q", "-am", "outside"]);
            recreate_the_run_branch(&repo, &worktree);
            assert_b_is_reported(&repo, &worktree, &answer).await;
        }
    }

    #[tokio::test]
    async fn commits_already_on_a_reused_worktree_are_still_reported() {
        for branch in ["feature-a", "int-run-of-before"] {
            for start_is_readable in [true, false] {
                let repo = TempRepo::init();
                let worktree = repo.add_worktree(branch);
                fs::write(
                    worktree.join("crates/b/src/lib.rs"),
                    "pub fn feature() {}\n",
                )
                .expect("edit feature");
                git(&worktree, &["commit", "-q", "-am", "feature work"]);
                reattach(&repo, &worktree, branch);
                if start_is_readable {
                    let base = git(&worktree, &["merge-base", "HEAD", "refs/heads/main"]);
                    fake_retro::answer_base(&repo.root, &base);
                }
                let case = format!("{branch}, start readable: {start_is_readable}");
                assert_b_is_reported(&repo, &worktree, &case).await;
            }
        }
    }

    #[test]
    fn active_leases_cover_only_approved_submitting_submitted() {
        let db = test_db();
        add_slice(&db, "s-draft", "[\"a/**\"]", "draft", None);
        add_slice(&db, "s-appr", "[\"b/**\"]", "approved", None);
        add_slice(&db, "s-sub", "[\"c/**\"]", "submitting", None);
        add_slice(&db, "s-done", "[\"d/**\"]", "submitted", Some("r"));
        add_slice(&db, "s-gone", "[\"e/**\"]", "withdrawn", None);
        add_slice(&db, "s-bad", "{\"not\":\"array\"}", "approved", None);
        let slices = db.list_pm_swarm_slices("p1").expect("list");
        let leases = active_leases_from_slices(&slices);
        let mut ids: Vec<&str> = leases.iter().map(|l| l.lease_id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["s-appr", "s-bad", "s-done", "s-sub"]);
        let bad = leases.iter().find(|l| l.lease_id == "s-bad").expect("bad");
        assert!(bad.recovered_from_orphan);
        assert_eq!(bad.patterns, vec!["**".to_string()]);
    }

    #[tokio::test]
    async fn c53_unknown_slice_holds_lease_and_aborted_run_is_excluded_from_conflicts() {
        let repo = TempRepo::init();
        let wt_a = repo.add_worktree("wt-a");
        let wt_b = repo.add_worktree("wt-b");
        fs::write(wt_a.join("crates/a/src/lib.rs"), "pub fn f() { 1; }\n").expect("edit a");
        fs::write(wt_b.join("crates/a/src/lib.rs"), "pub fn f() { 9; }\n").expect("edit b->a");
        let db = test_db();
        add_slice(&db, "s-unk", "[\"crates/b/**\"]", "unknown", None);
        let check = plan_slices_scope_check_for_project_at_oid(
            &db,
            "p1",
            &repo.main_dir,
            &repo.base_oid,
            &[candidate("c-overlap", "crates/b/src/**")],
        )
        .await
        .expect("check");
        assert!(!check.verdicts[0].accepted);
        assert_eq!(check.verdicts[0].reason_code, Some("overlaps_active_lease"));

        add_slice(&db, "sa", "[\"crates/a/**\"]", "submitted", Some("run-a"));
        add_slice(&db, "sb", "[\"crates/b/**\"]", "submitted", Some("run-b"));
        let board = BoardSnapshot {
            projects: vec![crate::features::af_cli::attach_plan::BoardProject {
                id: "p1".to_string(),
                runs: vec![
                    crate::features::af_cli::attach_plan::BoardRun {
                        run: "run-a".to_string(),
                        desired: Some("done".to_string()),
                        card_state: Some("DONE".to_string()),
                        worktree: Some(wt_a.display().to_string()),
                        ..crate::features::af_cli::attach_plan::BoardRun::default()
                    },
                    crate::features::af_cli::attach_plan::BoardRun {
                        run: "run-b".to_string(),
                        desired: Some("aborted".to_string()),
                        card_state: Some("CANCELLED".to_string()),
                        worktree: Some(wt_b.display().to_string()),
                        ..crate::features::af_cli::attach_plan::BoardRun::default()
                    },
                ],
                ..crate::features::af_cli::attach_plan::BoardProject::default()
            }],
        };
        let measured = compute_project_scope_status_for_board(
            &db,
            &repo.root,
            "p1",
            &repo.main_dir,
            Some(&board),
            &BTreeSet::new(),
        )
        .await
        .expect("measure");
        assert!(measured.released_run_ids.contains("run-b"));
        assert!(
            measured.status.conflicts.is_empty(),
            "{:?}",
            measured.status
        );
        assert!(!measured.status.completion_withheld);
        assert_eq!(
            measured.dirty_by_run.get("run-a"),
            Some(&vec!["crates/a/src/lib.rs".to_string()])
        );
        assert!(!measured.dirty_by_run.contains_key("run-b"));
    }
}
