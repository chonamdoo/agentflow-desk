use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(test)]
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_adr_lint::lint_comments_in_diff_with_files;
use af_desk_db::factory::{
    DrainCompletion, FactoryInboxNoticeInput, FactoryItemStateRow, FactoryReviewGateReportInput,
    parse_factory_drain,
};
use af_desk_db::models::ProjectRecord;
use af_desk_db::settings::try_read_settings_json;
use af_desk_db::write::new_uuid;
use af_desk_db::{DbError, DeskDb};
use af_factory_core::{
    AutonomyMode, CiStatus, DiffIntegrity, Effect, FactoryLimits, GateReport, HeldPreviousStage,
    HeldReason, InboxKind, InboxPriority, ItemEvent, ItemStage, ItemState, LocalDay, LoopPhase,
    LoopState, MAX_FACTORY_FIX_ATTEMPTS, Observations, PauseReason, PrRef, ReviewManifest,
    ReviseFeedback, RunDesired, RunEndOutcome, StageData, StopReason, Timestamp, VerifySubstage,
    WORKER_REFUSED_CODE, WaitingKind, WorkType, admit_issue, classify_by_labels,
    counts_as_consecutive_failure, evaluate_ci, is_issue_eligible_for_intake,
    is_transient_start_code, is_trusted_author, plan as plan_factory_effects, sort_queued_items,
};
use af_protocol::{FactoryStartThrottle, FactoryThrottleReason, FactoryWorkerRefusal};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, OwnedMutexGuard, watch};
use tokio::task::JoinHandle;

use crate::capability::State;
use crate::config::HostMode;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::factory::af_port::is_valid_commit_sha;
use crate::factory::health_port::{HealthPort, HttpsHealth};
use crate::factory::ports::{
    AbortOutcome, AfPort, BoardCapacity, BoardRunEntry, BoardRunObservation, BoardSnapshot,
    CostAmount, DoneSha, FactoryClock, GithubPort, InboxNotice, InboxPort, InboxPrRef,
    IssueSnapshot, IssueState, PortError, PortFuture, PrSnapshot, PrState, ProjectRef, RepoRef,
    RunId, StartOutcome, StartRequest,
};
use crate::factory::vision::{
    DEFAULT_VISION_REL_PATH, ProjectDiffGateInput, VisionPolicyError,
    evaluate_project_diff_gates_with_manifest, resolve_project_effective_limits,
    resolve_start_protected_paths,
};
use crate::features::af_cli::attach::AfAttachSupervisor;
use crate::features::af_cli::coding_worker::{configured_provider, select_coding_worker};
use crate::features::af_cli::unrecorded_run::{
    RunProvider, observed_run_provider, unrecorded_run_notice,
};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::providers::SupportedProvider;
use crate::routes_wave0::HostModeHandle;

mod post_merge_revert;
pub mod post_merge_watch;

pub const FACTORY_WORKER_GH_UNAUTHENTICATED_REASON: &str = "gh_unauthenticated";
pub const FACTORY_WORKER_DETACHED_REASON: &str = "no_autonomous_worker_attached";
pub const AFDESK_FACTORY_PASS_MS_ENV: &str = "AFDESK_FACTORY_PASS_MS";
pub const DEFAULT_PASS_INTERVAL: Duration = Duration::from_secs(30);
pub const MIN_PASS_INTERVAL: Duration = Duration::from_millis(20);
const MIN_DRAIN_RETRY_WAIT: Duration = Duration::from_secs(1);
pub const DEFAULT_INTAKE_INTERVAL_SECS: i64 = 300;
pub const DEFAULT_VIEWER_LOGIN_TTL_SECS: i64 = 300;
const MAX_GATE_COMMENT_POLICY_SUMMARY: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryWorkerStatus {
    pub attached: bool,
    pub reason: String,
}

impl FactoryWorkerStatus {
    pub fn attached() -> Self {
        Self {
            attached: true,
            reason: String::new(),
        }
    }

    pub fn gh_unauthenticated() -> Self {
        Self {
            attached: false,
            reason: FACTORY_WORKER_GH_UNAUTHENTICATED_REASON.to_string(),
        }
    }

    pub fn detached() -> Self {
        Self {
            attached: false,
            reason: FACTORY_WORKER_DETACHED_REASON.to_string(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "attached": self.attached,
            "reason": self.reason
        })
    }
}

#[derive(Debug, Clone)]
pub struct FactoryLoopConfig {
    pub pass_interval: Duration,
    pub intake_interval_secs: i64,
    pub viewer_login_ttl_secs: i64,
    pub spawn_background_tasks: bool,
}

impl Default for FactoryLoopConfig {
    fn default() -> Self {
        Self {
            pass_interval: DEFAULT_PASS_INTERVAL,
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: true,
        }
    }
}

impl FactoryLoopConfig {
    pub fn from_env() -> Self {
        let pass_interval = std::env::var(AFDESK_FACTORY_PASS_MS_ENV)
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .map(|ms| Duration::from_millis(ms).max(MIN_PASS_INTERVAL))
            .unwrap_or(DEFAULT_PASS_INTERVAL);
        Self {
            pass_interval,
            ..Self::default()
        }
    }
}

fn with_inbox_input<T>(
    notice: &InboxNotice,
    save: impl FnOnce(&FactoryInboxNoticeInput<'_>) -> Result<T, DbError>,
) -> Result<T, DbError> {
    let pr_value = notice.pr.as_ref().map(serde_json::to_value).transpose()?;
    let wire_kind = match &notice.kind {
        InboxKind::ReadyToMerge => "pr_review",
        InboxKind::Held { .. } => "conflict",
        InboxKind::LoopPaused { .. } | InboxKind::WorkerNotice => "message",
        InboxKind::SpecApproval => "spec_approval",
    };
    let priority = match notice.priority {
        InboxPriority::High => "high",
        InboxPriority::Normal => "normal",
    };
    save(&FactoryInboxNoticeInput {
        project_id: &notice.project_id,
        item_id: &notice.item_id,
        core_kind: &notice.kind,
        wire_kind,
        priority,
        title: &notice.title,
        body: notice.detail.as_deref(),
        pr: pr_value.as_ref(),
    })
}

pub struct DbInboxPort {
    db: Arc<DeskDb>,
}

impl DbInboxPort {
    pub fn new(db: Arc<DeskDb>) -> Self {
        Self { db }
    }
}

impl InboxPort for DbInboxPort {
    fn raise<'a>(&'a self, notice: InboxNotice) -> PortFuture<'a, Result<(), PortError>> {
        Box::pin(async move {
            run_db(&self.db, move |db| {
                with_inbox_input(&notice, |input| {
                    db.raise_factory_inbox_notice(input).map(|_| ())
                })
            })
            .await
            .map_err(|err| PortError::Io(err.to_string()))
        })
    }

    fn resolve<'a>(
        &'a self,
        project_id: &'a str,
        item_id: &'a str,
    ) -> PortFuture<'a, Result<(), PortError>> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        Box::pin(async move {
            let db = Arc::clone(&self.db);
            run_db(&db, move |conn| {
                conn.resolve_factory_inbox_notice(&pid, &iid).map(|_| ())
            })
            .await
            .map_err(|err| PortError::Io(err.to_string()))
        })
    }

    fn open_kind<'a>(
        &'a self,
        project_id: &'a str,
        item_id: &'a str,
    ) -> PortFuture<'a, Result<Option<InboxKind>, PortError>> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        Box::pin(async move {
            let db = Arc::clone(&self.db);
            run_db(&db, move |conn| {
                conn.get_open_factory_inbox_kind(&pid, &iid)
            })
            .await
            .map_err(|err| PortError::Io(err.to_string()))
        })
    }
}

#[derive(Default)]
pub struct NoopInboxPort;

impl InboxPort for NoopInboxPort {
    fn raise<'a>(&'a self, _notice: InboxNotice) -> PortFuture<'a, Result<(), PortError>> {
        Box::pin(async { Ok(()) })
    }

    fn resolve<'a>(
        &'a self,
        _project_id: &'a str,
        _item_id: &'a str,
    ) -> PortFuture<'a, Result<(), PortError>> {
        Box::pin(async { Ok(()) })
    }

    fn open_kind<'a>(
        &'a self,
        _project_id: &'a str,
        _item_id: &'a str,
    ) -> PortFuture<'a, Result<Option<InboxKind>, PortError>> {
        Box::pin(async { Ok(None) })
    }
}

#[derive(Clone)]
pub struct FactoryPorts {
    pub github: Arc<dyn GithubPort>,
    pub af: Arc<dyn AfPort>,
    pub clock: Arc<dyn FactoryClock>,
    pub inbox: Arc<dyn InboxPort>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassTrigger {
    Scheduled,
    Tick,
    Event,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassReport {
    pub project_id: String,
    pub phase: LoopPhase,
    pub draining: bool,
    pub stop_reason: Option<StopReason>,
    pub worker: FactoryWorkerStatus,
    pub intaken_queued: usize,
    pub intaken_ignored: usize,
    pub duplicates_skipped: usize,
    pub cleanup_events: usize,
    pub builds_started: usize,
    pub spec_requests: usize,
    pub runs_adopted: usize,
    pub runs_completed: usize,
    pub published_prs: usize,
    pub aborted_runs: usize,
    pub gates_evaluated: usize,
    pub ready_items: usize,
    pub head_moves: usize,
    pub inbox_raised: usize,
    pub inbox_resolved: usize,
    pub rolled_new_day: bool,
    pub gh_calls_attempted: bool,
}

#[derive(Clone, Copy)]
struct ResumeCursor {
    epoch: u64,
    seq: u64,
}

struct GhUnauthContext<'a> {
    project_id: &'a str,
    settings: &'a Value,
    existing_loop_obj: &'a Map<String, Value>,
    entry: &'a ProjectWorkerHandle,
    mode: AutonomyMode,
    loop_state: &'a mut LoopState,
    limits: &'a FactoryLimits,
    items: &'a [FactoryItemStateRow],
    now_rfc3339: &'a str,
    last_intake_at: Option<Timestamp>,
    last_issue_sync_at: Option<Timestamp>,
    factory_enabled_at: Option<Timestamp>,
    progress: PassProgress,
    resume: &'a mut ResumeCursor,
}

#[derive(Default, Clone, Copy)]
struct PassProgress {
    intaken_queued: usize,
    intaken_ignored: usize,
    duplicates_skipped: usize,
    cleanup_events: usize,
    builds_started: usize,
    spec_requests: usize,
    runs_adopted: usize,
    runs_completed: usize,
    published_prs: usize,
    aborted_runs: usize,
    gates_evaluated: usize,
    ready_items: usize,
    head_moves: usize,
    inbox_raised: usize,
    inbox_resolved: usize,
    rolled_new_day: bool,
    gh_calls_attempted: bool,
}

#[derive(Clone, Copy)]
enum GhRepoState<'a> {
    Unconfigured,
    Unavailable,
    Ready(&'a RepoRef),
}

struct WorkerNotice {
    key: String,
    state: String,
    title: String,
    detail: String,
}

struct PassWorkCtx<'a> {
    project_id: &'a str,
    project: &'a ProjectRecord,
    settings: &'a Value,
    project_ref: &'a ProjectRef,
    entry: &'a ProjectWorkerHandle,
    worker: &'a FactoryWorkerStatus,
    limits: &'a FactoryLimits,
    now: Timestamp,
    now_rfc3339: &'a str,
    gh_repo: GhRepoState<'a>,
    observed_issues: &'a BTreeMap<u64, IssueSnapshot>,
    observed_prs: &'a BTreeMap<u64, PrSnapshot>,
    closed_prs: &'a HashSet<u64>,
    awaiting_merge_commit: &'a HashSet<String>,
    loop_state: &'a mut LoopState,
    progress: &'a mut PassProgress,
    last_error: &'a mut Option<String>,
    board_dirty: &'a mut bool,
    resume: &'a mut ResumeCursor,
    live_worker_refusal: &'a mut Option<FactoryWorkerRefusal>,
    drain_item_ids: Option<&'a HashSet<String>>,
}

impl PassWorkCtx<'_> {
    fn is_draining(&self) -> bool {
        self.drain_item_ids.is_some()
    }

    fn is_drain_allowed_item(&self, item_id: &str) -> bool {
        self.drain_item_ids.is_none_or(|ids| ids.contains(item_id))
    }
}

fn clears_drain_on_stop(reason: StopReason) -> bool {
    matches!(
        reason,
        StopReason::ProjectKillSwitch | StopReason::ManualOrAssisted
    )
}

struct MidPassStopArgs<'a> {
    project_id: &'a str,
    entry: &'a ProjectWorkerHandle,
    worker: &'a FactoryWorkerStatus,
    limits: &'a FactoryLimits,
    now_rfc3339: &'a str,
    progress: PassProgress,
    loop_state: &'a mut LoopState,
    resume: &'a mut ResumeCursor,
}

struct RunSpendArgs<'a> {
    project_id: &'a str,
    project_ref: &'a ProjectRef,
    entry: &'a ProjectWorkerHandle,
    worker: &'a FactoryWorkerStatus,
    limits: &'a FactoryLimits,
    now_rfc3339: &'a str,
    progress: PassProgress,
    loop_state: &'a mut LoopState,
    resume: &'a mut ResumeCursor,
    last_error: &'a mut Option<String>,
}

enum CumulativeSpendOutcome {
    Stopped(PassReport),
    Spend(Option<f64>),
}

enum StartCallResult {
    Stopped(PassReport),
    Continued,
    StopStartingMore,
}

enum IssueBodyResolution {
    Ready(Option<String>),
    Closed,
    StopStartingMore,
    Stopped(PassReport),
}

impl PassReport {
    fn with_draining(mut self, draining: bool) -> Self {
        self.draining = draining;
        self
    }
}

impl PassProgress {
    fn into_report(
        self,
        project_id: &str,
        phase: LoopPhase,
        stop_reason: Option<StopReason>,
        worker: FactoryWorkerStatus,
    ) -> PassReport {
        PassReport {
            project_id: project_id.to_string(),
            phase,
            draining: false,
            stop_reason,
            worker,
            intaken_queued: self.intaken_queued,
            intaken_ignored: self.intaken_ignored,
            duplicates_skipped: self.duplicates_skipped,
            cleanup_events: self.cleanup_events,
            builds_started: self.builds_started,
            spec_requests: self.spec_requests,
            runs_adopted: self.runs_adopted,
            runs_completed: self.runs_completed,
            published_prs: self.published_prs,
            aborted_runs: self.aborted_runs,
            gates_evaluated: self.gates_evaluated,
            ready_items: self.ready_items,
            head_moves: self.head_moves,
            inbox_raised: self.inbox_raised,
            inbox_resolved: self.inbox_resolved,
            rolled_new_day: self.rolled_new_day,
            gh_calls_attempted: self.gh_calls_attempted,
        }
    }
}

fn record_error(slot: &mut Option<String>, message: String) {
    if slot.is_none() {
        *slot = Some(message);
    }
}

#[derive(Debug, Clone)]
struct CachedViewerLogin {
    login: String,
    fetched_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MidPassGate {
    Continue,
    Stopped(StopReason),
    ProjectRemoved,
}

async fn wait_for_true(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    loop {
        if rx.changed().await.is_err() || *rx.borrow() {
            return;
        }
    }
}

const CLOSED_PR_CACHE_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CachedPrTerminal {
    Merged,
    ClosedUntil(std::time::Instant),
}

struct ProjectWorkerHandle {
    notify: Arc<Notify>,
    force_intake: Arc<AtomicBool>,
    kill_switch: Arc<AtomicBool>,
    draining: Arc<AtomicBool>,
    drain_deadline: Arc<Mutex<Option<Timestamp>>>,
    resume_epoch: Arc<AtomicU64>,
    stop_tx: watch::Sender<bool>,
    pass_lock: Arc<tokio::sync::Mutex<()>>,
    worker_status: Arc<Mutex<Option<FactoryWorkerStatus>>>,
    publish_failures: Mutex<HashMap<String, u8>>,
    closed_prs: Mutex<HashMap<u64, CachedPrTerminal>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl ProjectWorkerHandle {
    pub fn new() -> Self {
        let (stop_tx, _) = watch::channel(false);
        Self {
            notify: Arc::new(Notify::new()),
            force_intake: Arc::new(AtomicBool::new(false)),
            kill_switch: Arc::new(AtomicBool::new(false)),
            draining: Arc::new(AtomicBool::new(false)),
            drain_deadline: Arc::new(Mutex::new(None)),
            resume_epoch: Arc::new(AtomicU64::new(0)),
            stop_tx,
            pass_lock: Arc::new(tokio::sync::Mutex::new(())),
            worker_status: Arc::new(Mutex::new(None)),
            publish_failures: Mutex::new(HashMap::new()),
            closed_prs: Mutex::new(HashMap::new()),
            task: Mutex::new(None),
        }
    }

    fn next_drain_wait(&self, now: Timestamp, max_wait: Duration) -> Option<Duration> {
        if !self.draining.load(Ordering::Acquire) {
            return None;
        }
        let deadline = *self
            .drain_deadline
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let deadline = deadline?;
        let remaining_secs = deadline.saturating_sub(now);
        let wait = if remaining_secs <= 0 {
            MIN_DRAIN_RETRY_WAIT.min(max_wait)
        } else {
            Duration::from_secs(u64::try_from(remaining_secs).unwrap_or(u64::MAX))
        };
        (wait < max_wait).then_some(wait)
    }

    fn known_closed_prs(&self) -> HashSet<u64> {
        let now = std::time::Instant::now();
        let mut guard = self.closed_prs.lock().unwrap_or_else(|p| p.into_inner());
        guard.retain(|_, state| match *state {
            CachedPrTerminal::Merged => true,
            CachedPrTerminal::ClosedUntil(deadline) => deadline > now,
        });
        guard.keys().copied().collect()
    }

    fn record_merged_pr(&self, pr_number: u64) {
        self.closed_prs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(pr_number, CachedPrTerminal::Merged);
    }

    fn record_closed_pr(&self, pr_number: u64) {
        let mut guard = self.closed_prs.lock().unwrap_or_else(|p| p.into_inner());
        if !matches!(guard.get(&pr_number), Some(CachedPrTerminal::Merged)) {
            guard.insert(
                pr_number,
                CachedPrTerminal::ClosedUntil(std::time::Instant::now() + CLOSED_PR_CACHE_TTL),
            );
        }
    }

    fn remove_closed_pr(&self, pr_number: u64) {
        self.closed_prs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&pr_number);
    }

    fn record_publish_failure(&self, item_id: &str) -> u8 {
        let mut guard = self
            .publish_failures
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let count = guard.entry(item_id.to_string()).or_insert(0);
        *count = count.saturating_add(1);
        *count
    }

    fn clear_publish_failures(&self, item_id: &str) {
        self.publish_failures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(item_id);
    }
}

pub struct FactorySupervisor {
    evidence_root: Option<PathBuf>,
    history_root: Option<PathBuf>,
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    host_mode: HostModeHandle,
    realtime: Arc<Batch4State>,
    ports: FactoryPorts,
    config: FactoryLoopConfig,
    attach_supervisor: Mutex<Option<Arc<AfAttachSupervisor>>>,
    session_state: Mutex<Option<Arc<crate::session_state::SessionRuntimeState>>>,
    utility_executor: Mutex<Option<Arc<dyn crate::utility_model::UtilityModelExecutor>>>,
    global_kill_switch: AtomicBool,
    post_merge_watch_open: AtomicBool,
    health_port: Mutex<Arc<dyn HealthPort>>,
    health_answers: Mutex<HashMap<String, (Timestamp, post_merge_watch::HealthAnswer)>>,
    viewer_login_cache: Mutex<Option<CachedViewerLogin>>,
    local_shutdown_tx: watch::Sender<bool>,
    server_shutdown_rx: watch::Receiver<bool>,
    projects: Mutex<HashMap<String, Arc<ProjectWorkerHandle>>>,
    notice_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    reconciler_task: Mutex<Option<JoinHandle<()>>>,
    #[cfg(test)]
    on_test_hook: Option<Arc<dyn Fn(&'static str) + Send + Sync>>,
}

impl FactorySupervisor {
    pub fn new(
        db: Arc<DeskDb>,
        data_dir: PathBuf,
        host_mode: HostModeHandle,
        realtime: Arc<Batch4State>,
        ports: FactoryPorts,
        config: FactoryLoopConfig,
        server_shutdown_rx: watch::Receiver<bool>,
    ) -> Arc<Self> {
        let (local_shutdown_tx, _) = watch::channel(false);
        Arc::new(Self {
            db,
            data_dir,
            host_mode,
            realtime,
            ports,
            config,
            evidence_root: std::env::var_os(af_review_gate::readiness::DIRECTORY_ENV)
                .map(PathBuf::from),
            history_root: None,
            attach_supervisor: Mutex::new(None),
            session_state: Mutex::new(None),
            utility_executor: Mutex::new(None),
            global_kill_switch: AtomicBool::new(false),
            post_merge_watch_open: AtomicBool::new(
                post_merge_watch::capability_state() == State::Available,
            ),
            health_port: Mutex::new(Arc::new(HttpsHealth)),
            health_answers: Mutex::new(HashMap::new()),
            viewer_login_cache: Mutex::new(None),
            local_shutdown_tx,
            server_shutdown_rx,
            projects: Mutex::new(HashMap::new()),
            notice_locks: Mutex::new(HashMap::new()),
            reconciler_task: Mutex::new(None),
            #[cfg(test)]
            on_test_hook: None,
        })
    }

    pub fn set_attach_supervisor(&self, attach: Option<Arc<AfAttachSupervisor>>) {
        *self
            .attach_supervisor
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = attach;
    }

    pub fn set_session_state(&self, state: Option<Arc<crate::session_state::SessionRuntimeState>>) {
        *self.session_state.lock().unwrap_or_else(|p| p.into_inner()) = state;
    }

    async fn abort_completion_checks_if_stopped(&self) {
        let state = self
            .session_state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(state) = state {
            crate::completion_checks::abort_running_checks_if_stopped(&self.db, &state).await;
        }
    }

    pub fn set_utility_executor(
        &self,
        exec: Option<Arc<dyn crate::utility_model::UtilityModelExecutor>>,
    ) {
        *self
            .utility_executor
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = exec;
    }

    fn utility_executor(&self) -> Option<Arc<dyn crate::utility_model::UtilityModelExecutor>> {
        self.utility_executor
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn attach_supervisor(&self) -> Option<Arc<AfAttachSupervisor>> {
        self.attach_supervisor
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn resolve_worker_status(&self) -> FactoryWorkerStatus {
        let Some(attach) = self.attach_supervisor() else {
            return FactoryWorkerStatus::attached();
        };
        let st = attach.attach_status();
        match (st.running, st.reason) {
            (true, None) => FactoryWorkerStatus::attached(),
            (_, reason) => FactoryWorkerStatus {
                attached: false,
                reason: reason.unwrap_or_else(|| FACTORY_WORKER_DETACHED_REASON.to_string()),
            },
        }
    }

    fn notify_attach_start(&self, repo_path: &Path) {
        if let Some(attach) = self.attach_supervisor() {
            attach.notify_start(Some(repo_path), None);
        }
    }

    pub fn clock_now(&self) -> Timestamp {
        self.ports.clock.now()
    }

    pub fn spawn(self: &Arc<Self>) {
        if !self.config.spawn_background_tasks {
            return;
        }
        let mut guard = self
            .reconciler_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_some() {
            return;
        }
        let sup = Arc::clone(self);
        let mut local_rx = self.local_shutdown_tx.subscribe();
        let mut server_rx = self.server_shutdown_rx.clone();
        let interval = self.config.pass_interval.max(MIN_PASS_INTERVAL);
        let handle = tokio::spawn(async move {
            let start = tokio::time::Instant::now() + interval;
            let mut ticker = tokio::time::interval_at(start, interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                if *local_rx.borrow() || *server_rx.borrow() {
                    break;
                }
                sup.reconcile_project_tasks().await;
                tokio::select! {
                    biased;
                    _ = wait_for_true(&mut local_rx) => {
                        break;
                    }
                    _ = wait_for_true(&mut server_rx) => {
                        break;
                    }
                    _ = ticker.tick() => {}
                }
            }
        });
        *guard = Some(handle);
    }

    async fn reconcile_project_tasks(self: &Arc<Self>) {
        let projects = match run_db(&self.db, |db| db.list_projects(false)).await {
            Ok(list) => list,
            Err(_) => return,
        };
        let mut active_autonomous = HashSet::new();
        for project in projects {
            if project.archived_at.is_none()
                && matches!(
                    project.autonomy_mode.as_str(),
                    "software_factory" | "dark_factory"
                )
            {
                active_autonomous.insert(project.id.clone());
                self.ensure_project_task(&project.id);
            }
        }
        let tracked_ids: Vec<String> = {
            let map = self
                .projects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.keys().cloned().collect()
        };
        for tracked_id in tracked_ids {
            if !active_autonomous.contains(&tracked_id) {
                let notice_lock = self.notice_lock(&tracked_id);
                let _notice_guard = notice_lock.lock().await;
                self.stop_project_task(&tracked_id);
            }
        }
    }

    fn notice_lock(&self, project_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .notice_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(locks.entry(project_id.to_string()).or_default())
    }

    fn get_or_create_project_handle(&self, project_id: &str) -> Arc<ProjectWorkerHandle> {
        let mut map = self
            .projects
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            map.entry(project_id.to_string())
                .or_insert_with(|| Arc::new(ProjectWorkerHandle::new())),
        )
    }

    fn get_project_handle(&self, project_id: &str) -> Option<Arc<ProjectWorkerHandle>> {
        let map = self
            .projects
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.get(project_id).cloned()
    }

    fn remove_project_handle_if_same(&self, project_id: &str, target: &Arc<ProjectWorkerHandle>) {
        let mut map = self
            .projects
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if map
            .get(project_id)
            .is_some_and(|existing| Arc::ptr_eq(existing, target))
        {
            map.remove(project_id);
        }
    }

    fn ensure_project_task_inner(
        self: &Arc<Self>,
        project_id: &str,
        notify_on_spawn: bool,
    ) -> Arc<ProjectWorkerHandle> {
        let entry = self.get_or_create_project_handle(project_id);
        if !self.config.spawn_background_tasks {
            return entry;
        }
        let mut task_guard = entry
            .task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = task_guard.as_ref()
            && !existing.is_finished()
        {
            drop(task_guard);
            return entry;
        }
        let sup = Arc::clone(self);
        let pid = project_id.to_string();
        let entry_ref = Arc::clone(&entry);
        let mut project_stop_rx = entry.stop_tx.subscribe();
        let mut local_rx = self.local_shutdown_tx.subscribe();
        let mut server_rx = self.server_shutdown_rx.clone();
        let interval = self.config.pass_interval.max(MIN_PASS_INTERVAL);
        let handle = tokio::spawn(async move {
            let start = tokio::time::Instant::now() + interval;
            let mut ticker = tokio::time::interval_at(start, interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let drain_wait = entry_ref.next_drain_wait(sup.clock_now(), interval);
                tokio::select! {
                    biased;
                    _ = wait_for_true(&mut project_stop_rx) => {
                        break;
                    }
                    _ = wait_for_true(&mut local_rx) => {
                        break;
                    }
                    _ = wait_for_true(&mut server_rx) => {
                        break;
                    }
                    _ = entry_ref.notify.notified() => {}
                    _ = async {
                        match drain_wait {
                            Some(wait) => tokio::time::sleep(wait).await,
                            None => std::future::pending::<()>().await,
                        }
                    } => {}
                    _ = ticker.tick() => {}
                }
                if *project_stop_rx.borrow() || *local_rx.borrow() || *server_rx.borrow() {
                    break;
                }
                let trigger = if entry_ref.force_intake.swap(false, Ordering::AcqRel) {
                    PassTrigger::Tick
                } else {
                    PassTrigger::Scheduled
                };
                let pass_outcome = tokio::select! {
                    biased;
                    _ = wait_for_true(&mut project_stop_rx) => {
                        break;
                    }
                    _ = wait_for_true(&mut local_rx) => {
                        break;
                    }
                    _ = wait_for_true(&mut server_rx) => {
                        break;
                    }
                    res = sup.run_pass_for_handle(&pid, Arc::clone(&entry_ref), trigger) => res,
                };
                match pass_outcome {
                    Ok(report)
                        if matches!(report.stop_reason, Some(StopReason::ManualOrAssisted)) =>
                    {
                        sup.remove_project_handle_if_same(&pid, &entry_ref);
                        break;
                    }
                    Err(ref msg) if msg == "project_not_found" || msg == "project_archived" => {
                        sup.remove_project_handle_if_same(&pid, &entry_ref);
                        break;
                    }
                    _ => {}
                }
            }
        });
        *task_guard = Some(handle);
        drop(task_guard);
        if notify_on_spawn {
            entry.notify.notify_one();
        }
        entry
    }

    pub fn ensure_project_task(self: &Arc<Self>, project_id: &str) {
        let _ = self.ensure_project_task_inner(project_id, true);
    }

    pub fn notify_project(self: &Arc<Self>, project_id: &str) {
        let entry = self.ensure_project_task_inner(project_id, false);
        entry.notify.notify_one();
    }

    pub fn notify_project_if_tracked(&self, project_id: &str) {
        if let Some(entry) = self.get_project_handle(project_id) {
            entry.notify.notify_one();
        }
    }

    #[cfg(test)]
    async fn request_tick(self: &Arc<Self>, project_id: &str) {
        let pid = project_id.to_string();
        let is_autonomous = run_db(&self.db, move |db| db.get_project(&pid))
            .await
            .ok()
            .is_some_and(|project| {
                project.archived_at.is_none()
                    && parse_autonomy_mode(&project.autonomy_mode).is_autonomous_factory()
            });
        if !is_autonomous {
            return;
        }
        let entry = self.ensure_project_task_inner(project_id, false);
        entry.force_intake.store(true, Ordering::Release);
        entry.notify.notify_one();
    }

    pub fn stop_project_task(&self, project_id: &str) {
        let removed = {
            let mut map = self
                .projects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.remove(project_id)
        };
        if let Some(entry) = removed {
            let _ = entry.stop_tx.send(true);
            entry.notify.notify_waiters();
            if let Some(handle) = entry
                .task
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                handle.abort();
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn has_project_task(&self, project_id: &str) -> bool {
        let map = self
            .projects
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.contains_key(project_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn active_project_task_count(&self) -> usize {
        let map = self
            .projects
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.len()
    }

    pub fn set_global_kill_switch(self: &Arc<Self>, active: bool) {
        self.global_kill_switch.store(active, Ordering::Release);
        let handles: Vec<Arc<ProjectWorkerHandle>> = {
            let map = self
                .projects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.values().cloned().collect()
        };
        for handle in handles {
            handle.notify.notify_one();
        }
    }

    pub fn set_project_kill_switch(self: &Arc<Self>, project_id: &str, active: bool) {
        if let Some(entry) = self.get_project_handle(project_id) {
            entry.kill_switch.store(active, Ordering::Release);
            if active {
                entry.draining.store(false, Ordering::Release);
                *entry
                    .drain_deadline
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = None;
            }
            entry.notify.notify_one();
        }
    }

    pub fn set_project_draining(self: &Arc<Self>, project_id: &str, draining: bool) {
        if let Some(entry) = self.get_project_handle(project_id) {
            entry.draining.store(draining, Ordering::Release);
            if !draining {
                *entry
                    .drain_deadline
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = None;
            }
            entry.notify.notify_one();
        }
    }

    pub fn set_project_drain_deadline(&self, project_id: &str, deadline: Option<Timestamp>) {
        if let Some(entry) = self.get_project_handle(project_id) {
            *entry
                .drain_deadline
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = deadline;
            entry.notify.notify_one();
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_project_draining(&self, project_id: &str) -> bool {
        self.get_project_handle(project_id)
            .is_some_and(|entry| entry.draining.load(Ordering::Acquire))
    }

    pub fn mark_project_resumed(&self, project_id: &str) {
        if let Some(entry) = self.get_project_handle(project_id) {
            entry.resume_epoch.fetch_add(1, Ordering::AcqRel);
        }
    }

    pub fn live_worker_status_for_project(&self, project_id: &str) -> Option<FactoryWorkerStatus> {
        let map = self
            .projects
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = map.get(project_id)?;
        entry
            .worker_status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn worker_status_for_project(&self, project_id: &str) -> FactoryWorkerStatus {
        self.live_worker_status_for_project(project_id)
            .unwrap_or_else(FactoryWorkerStatus::detached)
    }

    fn set_worker_status(&self, entry: &ProjectWorkerHandle, status: &FactoryWorkerStatus) {
        let mut guard = entry
            .worker_status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(status.clone());
    }

    fn cached_viewer_login(&self, now: Timestamp) -> Option<String> {
        let ttl = self.config.viewer_login_ttl_secs;
        if ttl <= 0 {
            return None;
        }
        let guard = self
            .viewer_login_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cached = guard.as_ref()?;
        if now >= cached.fetched_at && now.saturating_sub(cached.fetched_at) < ttl {
            Some(cached.login.clone())
        } else {
            None
        }
    }

    fn store_viewer_login(&self, login: &str, now: Timestamp) {
        let mut guard = self
            .viewer_login_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(CachedViewerLogin {
            login: login.to_string(),
            fetched_at: now,
        });
    }

    fn clear_viewer_login_cache(&self) {
        let mut guard = self
            .viewer_login_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
    }

    pub async fn shutdown(&self) {
        let _ = self.local_shutdown_tx.send(true);
        let reconciler = self
            .reconciler_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(handle) = reconciler {
            let _ = handle.await;
        }
        let project_handles: Vec<Arc<ProjectWorkerHandle>> = {
            let mut map = self
                .projects
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.drain().map(|(_, v)| v).collect()
        };
        for entry in &project_handles {
            let _ = entry.stop_tx.send(true);
            entry.notify.notify_waiters();
        }
        for entry in project_handles {
            let task = entry
                .task
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(handle) = task {
                let _ = handle.await;
            }
        }
    }

    async fn await_cancellable<T, F>(
        &self,
        entry: &ProjectWorkerHandle,
        fut: F,
    ) -> Result<T, String>
    where
        F: Future<Output = T>,
    {
        let mut project_stop_rx = entry.stop_tx.subscribe();
        let mut local_rx = self.local_shutdown_tx.subscribe();
        let mut server_rx = self.server_shutdown_rx.clone();
        tokio::select! {
            biased;
            _ = wait_for_true(&mut project_stop_rx) => Err("project_task_stopped".to_string()),
            _ = wait_for_true(&mut local_rx) => Err("supervisor_shutdown".to_string()),
            _ = wait_for_true(&mut server_rx) => Err("server_shutdown".to_string()),
            val = fut => Ok(val),
        }
    }

    async fn recheck_mid_pass_gate(
        &self,
        project_id: &str,
        entry: &ProjectWorkerHandle,
    ) -> Result<MidPassGate, String> {
        if self.host_mode.current_mode() != HostMode::Normal {
            return Ok(MidPassGate::Stopped(StopReason::BootHold));
        }
        let pid = project_id.to_string();
        let data_dir = self.data_dir.clone();
        let checked = run_db(&self.db, move |db| {
            let estop = db.is_estop_active()?;
            let project = match db.get_project(&pid) {
                Ok(proj) => Some(proj),
                Err(DbError::NotFound { .. }) => None,
                Err(err) => return Err(err),
            };
            let settings = try_read_settings_json(&data_dir)?;
            Ok((estop, project, settings))
        })
        .await
        .map_err(|err| err.to_string())?;
        let (estop, project_opt, settings) = checked;
        let Some(project) = project_opt else {
            return Ok(MidPassGate::ProjectRemoved);
        };
        if project.archived_at.is_some() {
            return Ok(MidPassGate::ProjectRemoved);
        }
        if estop {
            return Ok(MidPassGate::Stopped(StopReason::Estop));
        }
        let factory_settings = settings.get("factory");
        let global_enabled = factory_settings
            .and_then(|f| f.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !global_enabled {
            return Ok(MidPassGate::Stopped(StopReason::Disabled));
        }
        let settings_global_ks = factory_settings
            .and_then(|f| f.get("killSwitch"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if settings_global_ks || self.global_kill_switch.load(Ordering::Acquire) {
            return Ok(MidPassGate::Stopped(StopReason::GlobalKillSwitch));
        }
        if project.kill_switch || entry.kill_switch.load(Ordering::Acquire) {
            return Ok(MidPassGate::Stopped(StopReason::ProjectKillSwitch));
        }
        if !parse_autonomy_mode(&project.autonomy_mode).is_autonomous_factory() {
            return Ok(MidPassGate::Stopped(StopReason::ManualOrAssisted));
        }
        Ok(MidPassGate::Continue)
    }

    pub async fn run_pass(
        &self,
        project_id: &str,
        trigger: PassTrigger,
    ) -> Result<PassReport, String> {
        let entry = self.get_or_create_project_handle(project_id);
        self.run_pass_for_handle(project_id, entry, trigger).await
    }

    async fn run_pass_for_handle(
        &self,
        project_id: &str,
        entry: Arc<ProjectWorkerHandle>,
        trigger: PassTrigger,
    ) -> Result<PassReport, String> {
        let _pass_guard = entry.pass_lock.lock().await;
        let force_intake =
            trigger == PassTrigger::Tick || entry.force_intake.swap(false, Ordering::AcqRel);
        let resume_epoch = entry.resume_epoch.load(Ordering::Acquire);

        let pid = project_id.to_string();
        let data_dir = self.data_dir.clone();
        let snapshot = run_db(&self.db, move |db| {
            let project = Registry::project(db, &pid)?;
            let estop = db.is_estop_active()?;
            let loop_row = db.get_factory_loop_row(&pid)?;
            let items = db.list_factory_item_states(&pid)?;
            let settings = try_read_settings_json(&data_dir)?;
            Ok((project, estop, loop_row, items, settings))
        })
        .await
        .map_err(|err| match err {
            DbError::NotFound { .. } => "project_not_found".to_string(),
            other => other.to_string(),
        })?;
        let (project, estop, loop_row, mut items, settings) = snapshot;
        if project.archived_at.is_some() {
            return Err("project_archived".to_string());
        }

        let now = self.ports.clock.now();
        let today = self.ports.clock.local_day();
        let now_rfc3339 = format_timestamp_rfc3339(now);

        let factory_settings = settings.get("factory");
        let global_enabled = factory_settings
            .and_then(|f| f.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let settings_global_ks = factory_settings
            .and_then(|f| f.get("killSwitch"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let global_kill_switch =
            settings_global_ks || self.global_kill_switch.load(Ordering::Acquire);
        let project_kill_switch = project.kill_switch || entry.kill_switch.load(Ordering::Acquire);
        let boot_hold = self.host_mode.current_mode() != HostMode::Normal;
        let mode = parse_autonomy_mode(&project.autonomy_mode);
        let limits = parse_factory_limits(project.factory_limits.as_ref());

        let existing_loop_obj = loop_row
            .as_ref()
            .and_then(|r| r.loop_data.as_object())
            .cloned()
            .unwrap_or_default();
        let mut resume = ResumeCursor {
            epoch: resume_epoch,
            seq: existing_loop_obj
                .get("resumeSeq")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        };
        let persisted_day = existing_loop_obj
            .get("currentDay")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(LocalDay::new);
        let mut loop_state = build_loop_state(
            LoopStateBuildInput {
                mode,
                enabled: global_enabled,
                global_kill_switch,
                project_kill_switch,
                boot_hold,
                estop,
                current_day: persisted_day.clone().unwrap_or_else(|| today.clone()),
            },
            &existing_loop_obj,
            &items,
        );

        let persisted_worker = existing_worker_status(&existing_loop_obj);
        let mut worker = persisted_worker
            .clone()
            .unwrap_or_else(FactoryWorkerStatus::detached);
        let mut last_intake_at = parse_optional_timestamp(existing_loop_obj.get("lastIntakeAt"));
        let mut last_issue_sync_at =
            parse_optional_timestamp(existing_loop_obj.get("lastIssueSyncAt"));
        let mut factory_enabled_at =
            parse_optional_timestamp(existing_loop_obj.get("factoryEnabledAt"));

        let project_ref = ProjectRef::new(&project.id, &project.path);

        let drain_record = parse_factory_drain(existing_loop_obj.get("drain"));
        let mut drain_allowed_ids: Option<HashSet<String>> = None;
        if let Some(stop_reason) = loop_state.gate_stop_reason() {
            if clears_drain_on_stop(stop_reason) {
                entry.draining.store(false, Ordering::Release);
                *entry
                    .drain_deadline
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = None;
            } else {
                entry
                    .draining
                    .store(drain_record.is_some(), Ordering::Release);
                *entry
                    .drain_deadline
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = None;
            }
        } else if let Some(record) = drain_record {
            let deadline_ts = record.deadline_ts();
            entry.draining.store(true, Ordering::Release);
            *entry
                .drain_deadline
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = deadline_ts;
            let pid_drain = project_id.to_string();
            let completion = run_db(&self.db, move |db| {
                db.complete_project_drain_if_ready(&pid_drain, now)
            })
            .await
            .map_err(|err| err.to_string())?;
            match completion {
                DrainCompletion::NotDraining => {
                    entry.draining.store(false, Ordering::Release);
                    *entry
                        .drain_deadline
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = None;
                }
                DrainCompletion::StillDraining { .. } => {
                    drain_allowed_ids = Some(record.item_ids.into_iter().collect());
                }
                DrainCompletion::Stopped { .. } => {
                    entry.draining.store(false, Ordering::Release);
                    *entry
                        .drain_deadline
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = None;
                    self.abort_completion_checks_if_stopped().await;
                    loop_state.project_kill_switch = true;
                }
            }
        } else {
            entry.draining.store(false, Ordering::Release);
            *entry
                .drain_deadline
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = None;
        }

        if let Some(stop_reason) = loop_state.gate_stop_reason() {
            let mut progress = PassProgress::default();
            if matches!(
                stop_reason,
                StopReason::GlobalKillSwitch | StopReason::ProjectKillSwitch
            ) {
                let empty_issues = BTreeMap::new();
                let empty_prs = BTreeMap::new();
                let empty_closed = HashSet::new();
                let no_merge_wait = HashSet::new();
                let mut err_slot = None;
                let mut dirty = false;
                let mut abort_refusal = None;
                let mut abort_ctx = PassWorkCtx {
                    project_id,
                    project: &project,
                    settings: &settings,
                    project_ref: &project_ref,
                    entry: &entry,
                    worker: &worker,
                    limits: &limits,
                    now,
                    now_rfc3339: &now_rfc3339,
                    gh_repo: GhRepoState::Unconfigured,
                    observed_issues: &empty_issues,
                    observed_prs: &empty_prs,
                    closed_prs: &empty_closed,
                    awaiting_merge_commit: &no_merge_wait,
                    loop_state: &mut loop_state,
                    progress: &mut progress,
                    last_error: &mut err_slot,
                    board_dirty: &mut dirty,
                    resume: &mut resume,
                    live_worker_refusal: &mut abort_refusal,
                    drain_item_ids: None,
                };
                self.abort_unpublished_builds_under_kill_switch(&mut abort_ctx, &mut items)
                    .await?;
            }
            recompute_loop_counts(&mut loop_state, &items, &HashSet::new());
            let core_items: Vec<ItemState> = items.iter().map(|r| r.state.clone()).collect();
            normalize_sticky_pause(&mut loop_state, &limits);
            let phase = loop_state.compute_phase(&core_items, &limits);
            let mut next_loop = Map::new();
            write_common_loop_fields(
                &mut next_loop,
                LoopSummaryPatch {
                    mode,
                    loop_state: &loop_state,
                    worker: &worker,
                    reason: Some(stop_reason_wire(stop_reason)),
                    last_pass_at: &now_rfc3339,
                    last_intake_at,
                    last_issue_sync_at,
                    factory_enabled_at,
                },
            );
            let worker_fields = self
                .retire_worker_state(project_id, stop_reason, &mut progress)
                .await?;
            next_loop.extend(worker_fields.clone());
            let mut resumed_loop_state = loop_state.apply_resume();
            normalize_sticky_pause(&mut resumed_loop_state, &limits);
            let mut resumed_next_loop = Map::new();
            write_common_loop_fields(
                &mut resumed_next_loop,
                LoopSummaryPatch {
                    mode,
                    loop_state: &resumed_loop_state,
                    worker: &worker,
                    reason: Some(stop_reason_wire(stop_reason)),
                    last_pass_at: &now_rfc3339,
                    last_intake_at,
                    last_issue_sync_at,
                    factory_enabled_at,
                },
            );
            if clears_drain_on_stop(stop_reason) {
                next_loop.insert("drain".to_string(), Value::Null);
                resumed_next_loop.insert("drain".to_string(), Value::Null);
            }
            resumed_next_loop.extend(worker_fields);
            self.persist_loop_summary_checked(
                project_id,
                resume.seq,
                loop_phase_wire(phase),
                Value::Object(next_loop),
                phase,
                Value::Object(resumed_next_loop),
            )
            .await?;
            if let Some(existing_w) = persisted_worker {
                self.set_worker_status(&entry, &existing_w);
            }
            return Ok(progress.into_report(project_id, phase, Some(stop_reason), worker));
        }

        if factory_enabled_at.is_none() {
            factory_enabled_at = Some(now);
        }
        let enabled_at = factory_enabled_at.unwrap_or(now);

        let repo = resolve_project_repo(&project);
        let mut progress = PassProgress::default();
        let mut viewer_login: Option<String> = None;
        let mut last_gh_error: Option<String> = None;
        let healthy_worker = self.resolve_worker_status();

        if items
            .iter()
            .any(|row| row.state.stage() == ItemStage::Watching)
        {
            let mut watch_refusal = None;
            let mut watch_ctx = PassWorkCtx {
                project_id,
                project: &project,
                settings: &settings,
                project_ref: &project_ref,
                entry: &entry,
                worker: &worker,
                limits: &limits,
                now,
                now_rfc3339: &now_rfc3339,
                gh_repo: repo
                    .as_ref()
                    .map_or(GhRepoState::Unconfigured, GhRepoState::Ready),
                observed_issues: &BTreeMap::new(),
                observed_prs: &BTreeMap::new(),
                closed_prs: &HashSet::new(),
                awaiting_merge_commit: &HashSet::new(),
                loop_state: &mut loop_state,
                progress: &mut progress,
                last_error: &mut last_gh_error,
                board_dirty: &mut false,
                resume: &mut resume,
                live_worker_refusal: &mut watch_refusal,
                drain_item_ids: drain_allowed_ids.as_ref(),
            };
            if let Some(report) = self
                .process_post_merge_watches(&mut watch_ctx, &mut items)
                .await?
            {
                return Ok(report);
            }
        }

        if repo.is_some() {
            if let Some(cached) = self.cached_viewer_login(now) {
                viewer_login = Some(cached);
                worker = healthy_worker;
            } else {
                if let Some(report) = self
                    .check_mid_pass_or_stop(MidPassStopArgs {
                        project_id,
                        entry: &entry,
                        worker: &worker,
                        limits: &limits,
                        now_rfc3339: &now_rfc3339,
                        progress,
                        loop_state: &mut loop_state,
                        resume: &mut resume,
                    })
                    .await?
                {
                    return Ok(report);
                }
                progress.gh_calls_attempted = true;
                match self
                    .await_cancellable(&entry, self.ports.github.viewer_login())
                    .await?
                {
                    Ok(login) => {
                        self.store_viewer_login(&login, now);
                        viewer_login = Some(login);
                        worker = healthy_worker;
                    }
                    Err(err @ (PortError::GhUnauthenticated(..) | PortError::GhNotFound)) => {
                        return self
                            .finish_gh_unauthenticated(
                                GhUnauthContext {
                                    project_id,
                                    settings: &settings,
                                    existing_loop_obj: &existing_loop_obj,
                                    entry: &entry,
                                    mode,
                                    loop_state: &mut loop_state,
                                    limits: &limits,
                                    items: &items,
                                    now_rfc3339: &now_rfc3339,
                                    last_intake_at,
                                    last_issue_sync_at,
                                    factory_enabled_at,
                                    progress,
                                    resume: &mut resume,
                                },
                                err.to_string(),
                            )
                            .await;
                    }
                    Err(err) => {
                        record_error(&mut last_gh_error, err.to_string());
                        worker = healthy_worker;
                    }
                }
            }
        } else {
            worker = healthy_worker;
        }

        let has_active_run_item = items.iter().any(|row| {
            matches!(
                row.state.stage(),
                ItemStage::Building | ItemStage::Verifying | ItemStage::Ready | ItemStage::Held
            )
        });
        let mut board_snapshot = if has_active_run_item {
            if let Some(report) = self
                .check_mid_pass_or_stop(MidPassStopArgs {
                    project_id,
                    entry: &entry,
                    worker: &worker,
                    limits: &limits,
                    now_rfc3339: &now_rfc3339,
                    progress,
                    loop_state: &mut loop_state,
                    resume: &mut resume,
                })
                .await?
            {
                return Ok(report);
            }
            match self
                .await_cancellable(&entry, self.ports.af.board(&project_ref))
                .await?
            {
                Ok(snap) => Some(snap),
                Err(err) => {
                    record_error(&mut last_gh_error, err.to_string());
                    None
                }
            }
        } else {
            None
        };

        let mut observed_prs: BTreeMap<u64, PrSnapshot> = BTreeMap::new();
        let mut closed_prs = entry.known_closed_prs();
        let mut observed_issues: BTreeMap<u64, IssueSnapshot> = BTreeMap::new();
        let mut listed_issues: Option<Vec<IssueSnapshot>> = None;

        if let (Some(repo_ref), Some(_)) = (repo.as_ref(), viewer_login.as_ref()) {
            for row in &items {
                let mut pr_numbers: Vec<u64> = Vec::new();
                if !row.state.is_terminal()
                    && matches!(
                        row.state.stage(),
                        ItemStage::Verifying | ItemStage::Ready | ItemStage::Held
                    )
                    && let Some(pr) = row.state.attached_pr()
                {
                    pr_numbers.push(pr.number);
                }
                for prev in &row.state.previous_prs {
                    if !closed_prs.contains(&prev.number) && !pr_numbers.contains(&prev.number) {
                        pr_numbers.push(prev.number);
                    }
                }
                for pr_number in pr_numbers {
                    if observed_prs.contains_key(&pr_number) {
                        continue;
                    }
                    if let Some(report) = self
                        .check_mid_pass_or_stop(MidPassStopArgs {
                            project_id,
                            entry: &entry,
                            worker: &worker,
                            limits: &limits,
                            now_rfc3339: &now_rfc3339,
                            progress,
                            loop_state: &mut loop_state,
                            resume: &mut resume,
                        })
                        .await?
                    {
                        return Ok(report);
                    }
                    progress.gh_calls_attempted = true;
                    match self
                        .await_cancellable(&entry, self.ports.github.pr_status(repo_ref, pr_number))
                        .await?
                    {
                        Ok(snap) => {
                            match snap.state {
                                PrState::Merged => {
                                    entry.record_merged_pr(pr_number);
                                    closed_prs.insert(pr_number);
                                }
                                PrState::Closed => {
                                    entry.record_closed_pr(pr_number);
                                    closed_prs.insert(pr_number);
                                }
                                PrState::Open => {
                                    entry.remove_closed_pr(pr_number);
                                    closed_prs.remove(&pr_number);
                                }
                            }
                            observed_prs.insert(pr_number, snap);
                        }
                        Err(err @ (PortError::GhUnauthenticated(..) | PortError::GhNotFound)) => {
                            return self
                                .finish_gh_unauthenticated(
                                    GhUnauthContext {
                                        project_id,
                                        settings: &settings,
                                        existing_loop_obj: &existing_loop_obj,
                                        entry: &entry,
                                        mode,
                                        loop_state: &mut loop_state,
                                        limits: &limits,
                                        items: &items,
                                        now_rfc3339: &now_rfc3339,
                                        last_intake_at,
                                        last_issue_sync_at,
                                        factory_enabled_at,
                                        progress,
                                        resume: &mut resume,
                                    },
                                    err.to_string(),
                                )
                                .await;
                        }
                        Err(err) => {
                            record_error(&mut last_gh_error, err.to_string());
                        }
                    }
                }
            }

            let intake_loop_state = if persisted_day.as_ref().is_some_and(|prev| prev != &today) {
                loop_state.roll_new_day(today.clone())
            } else if matches!(loop_state.paused_reason, Some(PauseReason::DailyBudget))
                && !limits.is_daily_budget_exceeded(loop_state.spend_today_usd)
            {
                let mut cleared = loop_state.clone();
                cleared.paused_reason = None;
                cleared
            } else {
                loop_state.clone()
            };
            let intake_allowed = drain_allowed_ids.is_none()
                && intake_loop_state.effective_pause_reason(&limits).is_none()
                && limits.intake_batch_limit > 0;
            let intake_due = intake_allowed
                && (force_intake
                    || last_intake_at.is_none()
                    || last_intake_at.is_some_and(|prev| {
                        now.saturating_sub(prev) >= self.config.intake_interval_secs
                    }));
            if intake_due {
                if let Some(report) = self
                    .check_mid_pass_or_stop(MidPassStopArgs {
                        project_id,
                        entry: &entry,
                        worker: &worker,
                        limits: &limits,
                        now_rfc3339: &now_rfc3339,
                        progress,
                        loop_state: &mut loop_state,
                        resume: &mut resume,
                    })
                    .await?
                {
                    return Ok(report);
                }
                let since = last_intake_at
                    .map(|prev| prev.saturating_sub(60).max(0))
                    .unwrap_or(0);
                progress.gh_calls_attempted = true;
                match self
                    .await_cancellable(&entry, self.ports.github.list_issues(repo_ref, since))
                    .await?
                {
                    Ok(mut fetched) => {
                        fetched.sort_by_key(|issue| (issue.created_at, issue.number));
                        for issue in &fetched {
                            observed_issues.insert(issue.number, issue.clone());
                        }
                        listed_issues = Some(fetched);
                        last_issue_sync_at = Some(now);
                    }
                    Err(err @ (PortError::GhUnauthenticated(..) | PortError::GhNotFound)) => {
                        return self
                            .finish_gh_unauthenticated(
                                GhUnauthContext {
                                    project_id,
                                    settings: &settings,
                                    existing_loop_obj: &existing_loop_obj,
                                    entry: &entry,
                                    mode,
                                    loop_state: &mut loop_state,
                                    limits: &limits,
                                    items: &items,
                                    now_rfc3339: &now_rfc3339,
                                    last_intake_at,
                                    last_issue_sync_at,
                                    factory_enabled_at,
                                    progress,
                                    resume: &mut resume,
                                },
                                err.to_string(),
                            )
                            .await;
                    }
                    Err(err) => {
                        record_error(&mut last_gh_error, err.to_string());
                    }
                }
            } else if items.iter().any(|row| is_active_tracked_item(&row.state)) {
                if let Some(report) = self
                    .check_mid_pass_or_stop(MidPassStopArgs {
                        project_id,
                        entry: &entry,
                        worker: &worker,
                        limits: &limits,
                        now_rfc3339: &now_rfc3339,
                        progress,
                        loop_state: &mut loop_state,
                        resume: &mut resume,
                    })
                    .await?
                {
                    return Ok(report);
                }
                let sync_since = last_issue_sync_at
                    .or(last_intake_at)
                    .map(|prev| prev.saturating_sub(60).max(0))
                    .unwrap_or(0);
                progress.gh_calls_attempted = true;
                match self
                    .await_cancellable(&entry, self.ports.github.list_issues(repo_ref, sync_since))
                    .await?
                {
                    Ok(fetched) => {
                        for issue in fetched {
                            observed_issues.insert(issue.number, issue);
                        }
                        last_issue_sync_at = Some(now);
                    }
                    Err(err @ (PortError::GhUnauthenticated(..) | PortError::GhNotFound)) => {
                        return self
                            .finish_gh_unauthenticated(
                                GhUnauthContext {
                                    project_id,
                                    settings: &settings,
                                    existing_loop_obj: &existing_loop_obj,
                                    entry: &entry,
                                    mode,
                                    loop_state: &mut loop_state,
                                    limits: &limits,
                                    items: &items,
                                    now_rfc3339: &now_rfc3339,
                                    last_intake_at,
                                    last_issue_sync_at,
                                    factory_enabled_at,
                                    progress,
                                    resume: &mut resume,
                                },
                                err.to_string(),
                            )
                            .await;
                    }
                    Err(err) => {
                        record_error(&mut last_gh_error, err.to_string());
                    }
                }
            }
        }

        if let Some(prev_day) = persisted_day
            && prev_day != today
        {
            if let Some(report) = self
                .check_mid_pass_or_stop(MidPassStopArgs {
                    project_id,
                    entry: &entry,
                    worker: &worker,
                    limits: &limits,
                    now_rfc3339: &now_rfc3339,
                    progress,
                    loop_state: &mut loop_state,
                    resume: &mut resume,
                })
                .await?
            {
                return Ok(report);
            }
            let pid_day = project_id.to_string();
            let prev_str = prev_day.as_str().to_string();
            let already_has = run_db(&self.db, move |db| {
                db.has_factory_digest_for_day(&pid_day, &prev_str)
            })
            .await
            .map_err(|err| err.to_string())?;
            if !already_has {
                let pid_digest = project_id.to_string();
                let digest_body = json!({ "day": prev_day.as_str() });
                run_db(&self.db, move |db| {
                    db.create_factory_digest(&pid_digest, &digest_body)
                })
                .await
                .map_err(|err| err.to_string())?;
            }
            loop_state = loop_state.roll_new_day(today.clone());
            progress.rolled_new_day = true;
        } else {
            loop_state.current_day = today;
        }

        let mut awaiting_merge_commit = HashSet::new();
        for row in &mut items {
            if row.state.is_terminal() {
                continue;
            }
            let mut current_rev = row.rev;
            let mut current_state = row.state.clone();

            if matches!(
                current_state.stage(),
                ItemStage::Ready | ItemStage::Held | ItemStage::Verifying
            ) && let Some(pr) = current_state.attached_pr()
            {
                let pr_snap = observed_prs.get(&pr.number);
                let merged = pr_snap.is_some_and(|snap| snap.state == PrState::Merged)
                    || board_snapshot.as_ref().is_some_and(|board| {
                        board
                            .prs
                            .iter()
                            .any(|entry| entry.number == pr.number && entry.merged)
                    });
                if merged {
                    let Some(sha) = pr_snap.and_then(|snap| snap.merge_sha.clone()) else {
                        let message = if repo.is_none() {
                            format!(
                                "cannot read merge commit for PR #{}: project remote repository is unknown",
                                pr.number
                            )
                        } else {
                            format!("merge commit for PR #{} is not available yet", pr.number)
                        };
                        record_error(&mut last_gh_error, message);
                        awaiting_merge_commit.insert(row.id.clone());
                        continue;
                    };
                    let prev_stage = current_state.stage();
                    if let Some(report) = self
                        .check_mid_pass_or_stop(MidPassStopArgs {
                            project_id,
                            entry: &entry,
                            worker: &worker,
                            limits: &limits,
                            now_rfc3339: &now_rfc3339,
                            progress,
                            loop_state: &mut loop_state,
                            resume: &mut resume,
                        })
                        .await?
                    {
                        return Ok(report);
                    }
                    match self
                        .observe_merge(row, &limits, sha, now, &now_rfc3339)
                        .await?
                    {
                        Some(updated) => {
                            entry.clear_publish_failures(&row.id);
                            current_rev = updated.rev;
                            current_state = updated.state.clone();
                            *row = updated;
                            progress.cleanup_events = progress.cleanup_events.saturating_add(1);
                            if prev_stage == ItemStage::Verifying
                                && matches!(
                                    current_state.stage(),
                                    ItemStage::Merged | ItemStage::Watching
                                )
                            {
                                self.record_success_with_resume_sync(
                                    project_id,
                                    &entry,
                                    &mut loop_state,
                                    &limits,
                                    &mut resume,
                                )
                                .await?;
                            }
                        }
                        None => continue,
                    }
                }
            }

            if current_state.is_terminal() {
                continue;
            }

            if let Some(pr) = current_state.attached_pr()
                && let Some(pr_snap) = observed_prs.get(&pr.number)
                && pr_snap.state == PrState::Closed
            {
                if let Some(report) = self
                    .check_mid_pass_or_stop(MidPassStopArgs {
                        project_id,
                        entry: &entry,
                        worker: &worker,
                        limits: &limits,
                        now_rfc3339: &now_rfc3339,
                        progress,
                        loop_state: &mut loop_state,
                        resume: &mut resume,
                    })
                    .await?
                {
                    return Ok(report);
                }
                match self
                    .apply_event_or_skip(
                        project_id,
                        &row.id,
                        current_rev,
                        ItemEvent::PrClosedObserved,
                        &now_rfc3339,
                    )
                    .await?
                {
                    Some(updated) => {
                        entry.clear_publish_failures(&row.id);
                        current_rev = updated.rev;
                        current_state = updated.state.clone();
                        *row = updated;
                        progress.cleanup_events = progress.cleanup_events.saturating_add(1);
                    }
                    None => continue,
                }
            }

            if current_state.is_terminal() {
                continue;
            }

            let matches_project_repo = current_state.issue.repo != "local"
                && repo
                    .as_ref()
                    .is_some_and(|r| current_state.issue.repo.eq_ignore_ascii_case(&r.slug()));
            if matches_project_repo
                && let Some(issue_snap) = observed_issues.get(&current_state.issue.number)
                && issue_snap.state == IssueState::Closed
                && !matches!(
                    current_state.data,
                    StageData::Held {
                        reason: af_factory_core::HeldReason::IssueClosed,
                        ..
                    }
                )
            {
                if let Some(report) = self
                    .check_mid_pass_or_stop(MidPassStopArgs {
                        project_id,
                        entry: &entry,
                        worker: &worker,
                        limits: &limits,
                        now_rfc3339: &now_rfc3339,
                        progress,
                        loop_state: &mut loop_state,
                        resume: &mut resume,
                    })
                    .await?
                {
                    return Ok(report);
                }
                match self
                    .apply_event_or_skip(
                        project_id,
                        &row.id,
                        current_rev,
                        ItemEvent::IssueClosedObserved,
                        &now_rfc3339,
                    )
                    .await?
                {
                    Some(updated) => {
                        entry.clear_publish_failures(&row.id);
                        current_rev = updated.rev;
                        current_state = updated.state.clone();
                        *row = updated;
                        progress.cleanup_events = progress.cleanup_events.saturating_add(1);
                    }
                    None => continue,
                }
            }

            if current_state.is_terminal() {
                continue;
            }

            if let Some(board) = board_snapshot.as_ref()
                && matches!(current_state.stage(), ItemStage::Building | ItemStage::Held)
                && current_state.is_unpublished_build()
            {
                let live_run = current_state.live_build_run().map(RunId::new);
                let obs = board.observe_run(
                    live_run.as_ref(),
                    Some(&current_state.origin()),
                    current_state.last_request_id.as_deref(),
                );
                if let BoardRunObservation::Known(board_run) = obs
                    && board_run.desired == RunDesired::Aborted
                {
                    if let Some(report) = self
                        .check_mid_pass_or_stop(MidPassStopArgs {
                            project_id,
                            entry: &entry,
                            worker: &worker,
                            limits: &limits,
                            now_rfc3339: &now_rfc3339,
                            progress,
                            loop_state: &mut loop_state,
                            resume: &mut resume,
                        })
                        .await?
                    {
                        return Ok(report);
                    }
                    let outcome = aborted_outcome_for_run(board, &RunId::new(board_run.run));
                    if let Some(updated) = self
                        .apply_event_or_skip(
                            project_id,
                            &row.id,
                            current_rev,
                            ItemEvent::RunEnded {
                                outcome,
                                code: None,
                            },
                            &now_rfc3339,
                        )
                        .await?
                    {
                        entry.clear_publish_failures(&row.id);
                        self.record_failure_with_resume_sync(
                            project_id,
                            &entry,
                            &mut loop_state,
                            &limits,
                            counts_as_consecutive_failure(&updated.state),
                            &mut resume,
                        )
                        .await?;
                        *row = updated;
                        progress.cleanup_events = progress.cleanup_events.saturating_add(1);
                    }
                }
            }
        }

        let has_budget_checkable_item = items.iter().any(|row| {
            matches!(
                row.state.data,
                StageData::Building { run: Some(_), .. }
                    | StageData::Verifying { .. }
                    | StageData::Ready { .. }
                    | StageData::Queued { .. }
            ) && !row.state.all_run_ids().is_empty()
        });
        let should_check_cost = (limits.item_budget_usd.is_some() && has_budget_checkable_item)
            || limits.has_valid_daily_budget();
        let mut cost_unverified_throttle: Option<FactoryStartThrottle> = None;
        if should_check_cost {
            if let Some(report) = self
                .check_mid_pass_or_stop(MidPassStopArgs {
                    project_id,
                    entry: &entry,
                    worker: &worker,
                    limits: &limits,
                    now_rfc3339: &now_rfc3339,
                    progress,
                    loop_state: &mut loop_state,
                    resume: &mut resume,
                })
                .await?
            {
                return Ok(report);
            }
            let day_start = self.ports.clock.local_day_start();
            let cost_snap = match self
                .await_cancellable(&entry, self.ports.af.cost_since(&project_ref, day_start))
                .await?
            {
                Ok(snap) => {
                    match &snap.total {
                        CostAmount::Known { usd } => {
                            loop_state.spend_today_usd = *usd;
                            reconcile_daily_budget_pause(&mut loop_state, &limits, true);
                        }
                        CostAmount::Unknown { reason } => {
                            record_error(&mut last_gh_error, format!("cost_unknown: {reason}"));
                            cost_unverified_throttle = Some(FactoryStartThrottle::new(
                                FactoryThrottleReason::CostUnknown,
                                reason,
                            ));
                        }
                    }
                    Some(snap)
                }
                Err(err) => {
                    let detail = err.to_string();
                    cost_unverified_throttle = Some(FactoryStartThrottle::new(
                        FactoryThrottleReason::CostReadFailed,
                        &detail,
                    ));
                    record_error(&mut last_gh_error, detail);
                    None
                }
            };
            if limits.item_budget_usd.is_some() {
                for row in items
                    .iter_mut()
                    .filter(|row| !awaiting_merge_commit.contains(&row.id))
                {
                    if !matches!(
                        row.state.data,
                        StageData::Building { run: Some(_), .. }
                            | StageData::Verifying { .. }
                            | StageData::Ready { .. }
                            | StageData::Queued { .. }
                    ) {
                        continue;
                    }
                    let all_runs = row.state.all_run_ids();
                    if all_runs.is_empty() {
                        continue;
                    }
                    let mut spend_args = RunSpendArgs {
                        project_id,
                        project_ref: &project_ref,
                        entry: &entry,
                        worker: &worker,
                        limits: &limits,
                        now_rfc3339: &now_rfc3339,
                        progress,
                        loop_state: &mut loop_state,
                        resume: &mut resume,
                        last_error: &mut last_gh_error,
                    };
                    let spent_usd = match self
                        .sum_item_runs_spend_usd(&mut spend_args, &all_runs, cost_snap.as_ref())
                        .await?
                    {
                        CumulativeSpendOutcome::Stopped(report) => return Ok(report),
                        CumulativeSpendOutcome::Spend(Some(usd)) => usd,
                        CumulativeSpendOutcome::Spend(None) => continue,
                    };
                    if !limits.is_item_budget_exceeded(spent_usd) {
                        continue;
                    }
                    if let Some(report) = self
                        .check_mid_pass_or_stop(MidPassStopArgs {
                            project_id,
                            entry: &entry,
                            worker: &worker,
                            limits: &limits,
                            now_rfc3339: &now_rfc3339,
                            progress,
                            loop_state: &mut loop_state,
                            resume: &mut resume,
                        })
                        .await?
                    {
                        return Ok(report);
                    }
                    if let Some(updated) = self
                        .apply_event_or_skip(
                            project_id,
                            &row.id,
                            row.rev,
                            ItemEvent::ItemBudgetExceeded { spent_usd },
                            &now_rfc3339,
                        )
                        .await?
                    {
                        entry.clear_publish_failures(&row.id);
                        *row = updated;
                        progress.cleanup_events = progress.cleanup_events.saturating_add(1);
                    }
                }
            }
        }

        if let Some(board) = board_snapshot.as_ref() {
            self.record_observed_providers(&project, &settings, board, &mut items, &now_rfc3339)
                .await?;
        }

        recompute_loop_counts_with_prs(
            &mut loop_state,
            &items,
            &awaiting_merge_commit,
            Some(&observed_prs),
            Some(&closed_prs),
        );
        let mut board_dirty = false;
        let mut start_throttled = cost_unverified_throttle.is_some();

        let gh_repo = match (repo.as_ref(), viewer_login.as_ref()) {
            (None, _) => GhRepoState::Unconfigured,
            (Some(_), None) => GhRepoState::Unavailable,
            (Some(repo_ref), Some(_)) => GhRepoState::Ready(repo_ref),
        };

        let mut live_worker_refusal: Option<FactoryWorkerRefusal> = None;
        {
            let mut work_ctx = PassWorkCtx {
                project_id,
                project: &project,
                settings: &settings,
                project_ref: &project_ref,
                entry: &entry,
                worker: &worker,
                limits: &limits,
                now,
                now_rfc3339: &now_rfc3339,
                gh_repo,
                observed_issues: &observed_issues,
                observed_prs: &observed_prs,
                closed_prs: &closed_prs,
                awaiting_merge_commit: &awaiting_merge_commit,
                loop_state: &mut loop_state,
                progress: &mut progress,
                last_error: &mut last_gh_error,
                board_dirty: &mut board_dirty,
                resume: &mut resume,
                live_worker_refusal: &mut live_worker_refusal,
                drain_item_ids: drain_allowed_ids.as_ref(),
            };
            match self
                .process_active_board_items(
                    &mut work_ctx,
                    &mut items,
                    board_snapshot.as_ref(),
                    start_throttled,
                )
                .await?
            {
                StartCallResult::Stopped(report) => return Ok(report),
                StartCallResult::Continued => {}
                StartCallResult::StopStartingMore => start_throttled = true,
            }
        }

        if drain_allowed_ids.is_none()
            && !entry.draining.load(Ordering::Acquire)
            && loop_state.effective_pause_reason(&limits).is_none()
            && limits.intake_batch_limit > 0
            && let (Some(repo_ref), Some(viewer), Some(issues)) = (
                repo.as_ref(),
                viewer_login.as_deref(),
                listed_issues.as_ref(),
            )
        {
            let batch_limit = usize::try_from(limits.intake_batch_limit).unwrap_or(usize::MAX);
            let mut batch_count = 0usize;
            let mut hit_batch_limit = false;
            for issue_snap in issues {
                if issue_snap.state != IssueState::Open {
                    continue;
                }
                let issue_ref = issue_snap.to_issue_ref(repo_ref);
                if !is_issue_eligible_for_intake(&issue_ref, enabled_at) {
                    continue;
                }
                if batch_count >= batch_limit {
                    hit_batch_limit = true;
                    break;
                }
                if let Some(report) = self
                    .check_mid_pass_or_stop(MidPassStopArgs {
                        project_id,
                        entry: &entry,
                        worker: &worker,
                        limits: &limits,
                        now_rfc3339: &now_rfc3339,
                        progress,
                        loop_state: &mut loop_state,
                        resume: &mut resume,
                    })
                    .await?
                {
                    return Ok(report);
                }
                let trusted = is_trusted_author(&issue_ref.author, Some(viewer), &limits);
                let work_type = classify_by_labels(&issue_ref.labels)
                    .unwrap_or_else(|| classify_by_keywords(&issue_ref.title));
                let request_id = trusted.then(new_uuid);
                let item_id = new_uuid();
                let item_state =
                    admit_issue(item_id, issue_ref, trusted, work_type, request_id.clone())
                        .map_err(|err| err.to_string())?;
                let event = ItemEvent::IssueSeen {
                    trusted,
                    work_type,
                    request_id,
                };
                let pid_insert = project_id.to_string();
                let ts_insert = now_rfc3339.clone();
                let insert_res = run_db(&self.db, move |db| {
                    db.insert_factory_item_from_issue(&pid_insert, &item_state, &event, &ts_insert)
                })
                .await;
                match insert_res {
                    Ok(_) => {
                        batch_count = batch_count.saturating_add(1);
                        if trusted {
                            progress.intaken_queued = progress.intaken_queued.saturating_add(1);
                        } else {
                            progress.intaken_ignored = progress.intaken_ignored.saturating_add(1);
                        }
                    }
                    Err(DbError::Conflict {
                        code: "factory_item_work_key_exists",
                        ..
                    }) => {
                        progress.duplicates_skipped = progress.duplicates_skipped.saturating_add(1);
                    }
                    Err(err) => return Err(err.to_string()),
                }
            }
            if !hit_batch_limit {
                last_intake_at = Some(now);
            }
        }

        if progress.intaken_queued > 0 || progress.intaken_ignored > 0 {
            let pid_reload = project_id.to_string();
            items = run_db(&self.db, move |db| db.list_factory_item_states(&pid_reload))
                .await
                .map_err(|err| err.to_string())?;
        }
        recompute_loop_counts_with_prs(
            &mut loop_state,
            &items,
            &awaiting_merge_commit,
            Some(&observed_prs),
            Some(&closed_prs),
        );

        if drain_allowed_ids.is_some() || !entry.draining.load(Ordering::Acquire) {
            let mut work_ctx = PassWorkCtx {
                project_id,
                project: &project,
                settings: &settings,
                project_ref: &project_ref,
                entry: &entry,
                worker: &worker,
                limits: &limits,
                now,
                now_rfc3339: &now_rfc3339,
                gh_repo,
                observed_issues: &observed_issues,
                observed_prs: &observed_prs,
                closed_prs: &closed_prs,
                awaiting_merge_commit: &awaiting_merge_commit,
                loop_state: &mut loop_state,
                progress: &mut progress,
                last_error: &mut last_gh_error,
                board_dirty: &mut board_dirty,
                resume: &mut resume,
                live_worker_refusal: &mut live_worker_refusal,
                drain_item_ids: drain_allowed_ids.as_ref(),
            };
            if let Some(report) = self
                .process_queued_slots(
                    &mut work_ctx,
                    &mut items,
                    &mut board_snapshot,
                    start_throttled,
                )
                .await?
            {
                return Ok(report);
            }
        }

        if let Some(report) = self
            .check_mid_pass_or_stop(MidPassStopArgs {
                project_id,
                entry: &entry,
                worker: &worker,
                limits: &limits,
                now_rfc3339: &now_rfc3339,
                progress,
                loop_state: &mut loop_state,
                resume: &mut resume,
            })
            .await?
        {
            return Ok(report);
        }

        self.sync_resume_from_db(project_id, &entry, &mut loop_state, &mut resume)
            .await?;
        let pid_reload = project_id.to_string();
        let (latest_project, reloaded_items) = run_db(&self.db, move |db| {
            let proj = db.get_project(&pid_reload)?;
            let list = db.list_factory_item_states(&pid_reload)?;
            Ok((proj, list))
        })
        .await
        .map_err(|err| err.to_string())?;
        items = reloaded_items;
        let limits = parse_factory_limits(latest_project.factory_limits.as_ref());
        reconcile_daily_budget_pause(
            &mut loop_state,
            &limits,
            should_check_cost && cost_unverified_throttle.is_none(),
        );
        let core_items: Vec<ItemState> = items.iter().map(|r| r.state.clone()).collect();
        recompute_loop_counts_with_prs(
            &mut loop_state,
            &items,
            &awaiting_merge_commit,
            Some(&observed_prs),
            Some(&closed_prs),
        );
        let (inbox_raised, inbox_resolved, inbox_err) = self
            .reconcile_inboxes(project_id, &items, &loop_state, &limits, now)
            .await;
        progress.inbox_raised = progress.inbox_raised.saturating_add(inbox_raised);
        progress.inbox_resolved = progress.inbox_resolved.saturating_add(inbox_resolved);
        if let Some(err) = inbox_err {
            record_error(&mut last_gh_error, err);
        }
        let notice_lock = self.notice_lock(project_id);
        let notice_guard = notice_lock.lock().await;
        let pid_mode = project_id.to_string();
        let current_mode = run_db(&self.db, move |db| db.get_project(&pid_mode))
            .await
            .map_err(|err| err.to_string())?
            .autonomy_mode;
        let factory_on = parse_autonomy_mode(&current_mode).is_autonomous_factory();
        if !factory_on {
            return Ok(progress.into_report(
                project_id,
                LoopPhase::Stopped,
                Some(StopReason::ManualOrAssisted),
                worker,
            ));
        }
        let judge = || {
            live_worker_refusal.clone().or_else(|| {
                waiting_worker_refusal(&core_items, &latest_project, &settings, &limits)
            })
        };
        let worker_refusal = if loop_state.effective_pause_reason(&limits).is_some() {
            persisted_worker_refusal(&existing_loop_obj).and_then(|_| judge())
        } else {
            judge()
        };
        let mut worker_notices: Vec<WorkerNotice> = worker_refusal
            .iter()
            .map(|refusal| worker_refusal_notice(&latest_project, refusal))
            .collect();
        let mut unobserved_notices = HashSet::new();
        for row in items
            .iter()
            .filter(|row| row.state.provider.is_none() && row.state.live_build_run().is_some())
        {
            match board_snapshot
                .as_ref()
                .and_then(|board| board_run_of(board, &row.state))
            {
                Some(run) => worker_notices.extend(self.unrecorded_run_notice_for(
                    &latest_project,
                    &settings,
                    &row.state,
                    run,
                    &mut unobserved_notices,
                )),
                None => {
                    unobserved_notices.insert(unrecorded_notice_key(&row.id));
                }
            }
        }
        let worker_notices_val = self
            .reconcile_worker_notices(
                project_id,
                worker_notices,
                &unobserved_notices,
                &mut progress,
                &mut last_gh_error,
            )
            .await?;
        normalize_sticky_pause(&mut loop_state, &limits);
        let phase = loop_state.compute_phase(&core_items, &limits);
        let mut next_loop = Map::new();
        write_common_loop_fields(
            &mut next_loop,
            LoopSummaryPatch {
                mode,
                loop_state: &loop_state,
                worker: &worker,
                reason: (!worker.reason.is_empty()).then_some(worker.reason.as_str()),
                last_pass_at: &now_rfc3339,
                last_intake_at,
                last_issue_sync_at,
                factory_enabled_at,
            },
        );
        let err_val = last_gh_error
            .as_ref()
            .map_or(Value::Null, |err_msg| Value::String(err_msg.clone()));
        next_loop.insert("lastError".to_string(), err_val.clone());
        let start_throttle_val = json!(cost_unverified_throttle);
        next_loop.insert("startThrottle".to_string(), start_throttle_val.clone());
        let worker_refusal_val = json!(worker_refusal);
        next_loop.insert("workerRefusal".to_string(), worker_refusal_val.clone());
        next_loop.insert("workerNotices".to_string(), worker_notices_val.clone());

        let mut resumed_loop_state = loop_state.apply_resume();
        normalize_sticky_pause(&mut resumed_loop_state, &limits);
        let resumed_phase = resumed_loop_state.compute_phase(&core_items, &limits);
        let mut resumed_next_loop = Map::new();
        write_common_loop_fields(
            &mut resumed_next_loop,
            LoopSummaryPatch {
                mode,
                loop_state: &resumed_loop_state,
                worker: &worker,
                reason: (!worker.reason.is_empty()).then_some(worker.reason.as_str()),
                last_pass_at: &now_rfc3339,
                last_intake_at,
                last_issue_sync_at,
                factory_enabled_at,
            },
        );
        resumed_next_loop.insert("lastError".to_string(), err_val);
        resumed_next_loop.insert("startThrottle".to_string(), start_throttle_val);
        resumed_next_loop.insert("workerRefusal".to_string(), worker_refusal_val);
        resumed_next_loop.insert("workerNotices".to_string(), worker_notices_val.clone());

        let mut is_draining = drain_allowed_ids.is_some();
        if is_draining || entry.draining.load(Ordering::Acquire) {
            let pid_drain = project_id.to_string();
            let drain_now = self.ports.clock.now();
            match run_db(&self.db, move |db| {
                db.complete_project_drain_if_ready(&pid_drain, drain_now)
            })
            .await
            .map_err(|err| err.to_string())?
            {
                DrainCompletion::NotDraining => {
                    is_draining = false;
                    entry.draining.store(false, Ordering::Release);
                    *entry
                        .drain_deadline
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = None;
                }
                DrainCompletion::StillDraining { .. } => {
                    is_draining = true;
                }
                DrainCompletion::Stopped { expired, .. } => {
                    entry.draining.store(false, Ordering::Release);
                    *entry
                        .drain_deadline
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = None;
                    loop_state.project_kill_switch = true;
                    if expired {
                        let empty_issues = BTreeMap::new();
                        let empty_prs = BTreeMap::new();
                        let empty_closed = HashSet::new();
                        let no_merge_wait = HashSet::new();
                        let mut err_slot = None;
                        let mut dirty = false;
                        let mut abort_refusal = None;
                        let mut abort_ctx = PassWorkCtx {
                            project_id,
                            project: &latest_project,
                            settings: &settings,
                            project_ref: &project_ref,
                            entry: &entry,
                            worker: &worker,
                            limits: &limits,
                            now: drain_now,
                            now_rfc3339: &now_rfc3339,
                            gh_repo: GhRepoState::Unconfigured,
                            observed_issues: &empty_issues,
                            observed_prs: &empty_prs,
                            closed_prs: &empty_closed,
                            awaiting_merge_commit: &no_merge_wait,
                            loop_state: &mut loop_state,
                            progress: &mut progress,
                            last_error: &mut err_slot,
                            board_dirty: &mut dirty,
                            resume: &mut resume,
                            live_worker_refusal: &mut abort_refusal,
                            drain_item_ids: None,
                        };
                        self.abort_unpublished_builds_under_kill_switch(&mut abort_ctx, &mut items)
                            .await?;
                        recompute_loop_counts_with_prs(
                            &mut loop_state,
                            &items,
                            &awaiting_merge_commit,
                            Some(&observed_prs),
                            Some(&closed_prs),
                        );
                    }
                    self.abort_completion_checks_if_stopped().await;
                    let core_items: Vec<ItemState> =
                        items.iter().map(|r| r.state.clone()).collect();
                    let err_val = last_gh_error
                        .as_ref()
                        .map_or(Value::Null, |err_msg| Value::String(err_msg.clone()));
                    let start_throttle_val = json!(cost_unverified_throttle);
                    let worker_refusal_val = json!(worker_refusal);
                    let mut next_loop = Map::new();
                    write_common_loop_fields(
                        &mut next_loop,
                        LoopSummaryPatch {
                            mode,
                            loop_state: &loop_state,
                            worker: &worker,
                            reason: Some(stop_reason_wire(StopReason::ProjectKillSwitch)),
                            last_pass_at: &now_rfc3339,
                            last_intake_at,
                            last_issue_sync_at,
                            factory_enabled_at,
                        },
                    );
                    next_loop.insert("drain".to_string(), Value::Null);
                    next_loop.insert("lastError".to_string(), err_val.clone());
                    next_loop.insert("startThrottle".to_string(), start_throttle_val.clone());
                    next_loop.insert("workerRefusal".to_string(), worker_refusal_val.clone());
                    next_loop.insert("workerNotices".to_string(), worker_notices_val.clone());
                    let mut resumed_loop_state = loop_state.apply_resume();
                    resumed_loop_state.project_kill_switch = false;
                    normalize_sticky_pause(&mut resumed_loop_state, &limits);
                    let resumed_phase = resumed_loop_state.compute_phase(&core_items, &limits);
                    let mut resumed_next_loop = Map::new();
                    write_common_loop_fields(
                        &mut resumed_next_loop,
                        LoopSummaryPatch {
                            mode,
                            loop_state: &resumed_loop_state,
                            worker: &worker,
                            reason: (!worker.reason.is_empty()).then_some(worker.reason.as_str()),
                            last_pass_at: &now_rfc3339,
                            last_intake_at,
                            last_issue_sync_at,
                            factory_enabled_at,
                        },
                    );
                    resumed_next_loop.insert("drain".to_string(), Value::Null);
                    resumed_next_loop.insert("lastError".to_string(), err_val);
                    resumed_next_loop.insert("startThrottle".to_string(), start_throttle_val);
                    resumed_next_loop.insert("workerRefusal".to_string(), worker_refusal_val);
                    resumed_next_loop.insert("workerNotices".to_string(), worker_notices_val);
                    let persisted = self
                        .persist_loop_summary_checked(
                            project_id,
                            resume.seq,
                            loop_phase_wire(LoopPhase::Stopped),
                            Value::Object(next_loop),
                            resumed_phase,
                            Value::Object(resumed_next_loop),
                        )
                        .await?;
                    drop(notice_guard);
                    self.set_worker_status(&entry, &worker);
                    let persisted_state = persisted.get("state").and_then(Value::as_str);
                    if persisted_state == Some("stopped") {
                        return Ok(progress.into_report(
                            project_id,
                            LoopPhase::Stopped,
                            Some(StopReason::ProjectKillSwitch),
                            worker,
                        ));
                    }
                    let final_phase = persisted_state
                        .and_then(parse_loop_phase_wire)
                        .unwrap_or(resumed_phase);
                    return Ok(progress.into_report(project_id, final_phase, None, worker));
                }
            }
        }
        let summary_state =
            if is_draining && !matches!(phase, LoopPhase::Stopped | LoopPhase::Paused) {
                "draining"
            } else {
                loop_phase_wire(phase)
            };
        let persisted = self
            .persist_loop_summary_checked(
                project_id,
                resume.seq,
                summary_state,
                Value::Object(next_loop),
                resumed_phase,
                Value::Object(resumed_next_loop),
            )
            .await?;
        drop(notice_guard);
        let persisted_state = persisted.get("state").and_then(Value::as_str);
        let final_draining = persisted_state == Some("draining");
        let final_phase = persisted_state
            .and_then(parse_loop_phase_wire)
            .unwrap_or(phase);
        self.set_worker_status(&entry, &worker);

        Ok(progress
            .into_report(project_id, final_phase, None, worker)
            .with_draining(final_draining))
    }

    async fn mid_pass_stop(&self, ctx: &mut PassWorkCtx<'_>) -> Result<Option<PassReport>, String> {
        self.check_mid_pass_or_stop(MidPassStopArgs {
            project_id: ctx.project_id,
            entry: ctx.entry,
            worker: ctx.worker,
            limits: ctx.limits,
            now_rfc3339: ctx.now_rfc3339,
            progress: *ctx.progress,
            loop_state: ctx.loop_state,
            resume: ctx.resume,
        })
        .await
    }

    async fn apply_row_event(
        &self,
        ctx: &PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        event: ItemEvent,
    ) -> Result<bool, String> {
        if let Some(updated) = self
            .apply_event_or_skip(ctx.project_id, &row.id, row.rev, event, ctx.now_rfc3339)
            .await?
        {
            *row = updated;
            return Ok(true);
        }
        Ok(false)
    }

    async fn check_kill_switch_abort_gate(
        &self,
        project_id: &str,
        entry: &ProjectWorkerHandle,
    ) -> Result<bool, String> {
        Ok(matches!(
            self.recheck_mid_pass_gate(project_id, entry).await?,
            MidPassGate::Stopped(StopReason::GlobalKillSwitch | StopReason::ProjectKillSwitch)
        ))
    }

    async fn abort_unpublished_builds_under_kill_switch(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        items: &mut [FactoryItemStateRow],
    ) -> Result<(), String> {
        if !items.iter().any(|r| r.state.is_unpublished_build())
            || !self
                .check_kill_switch_abort_gate(ctx.project_id, ctx.entry)
                .await?
        {
            return Ok(());
        }
        let Ok(board) = self
            .await_cancellable(ctx.entry, self.ports.af.board(ctx.project_ref))
            .await?
        else {
            return Ok(());
        };
        for row in items.iter_mut().filter(|r| r.state.is_unpublished_build()) {
            let obs_raw = match row.state.live_build_run() {
                Some(run) => board.observe_run(Some(&RunId::new(run)), None, None),
                None => observe_board_for_unattached(
                    &board,
                    &row.state.origin(),
                    row.state.last_request_id.as_deref(),
                    false,
                ),
            };
            if obs_raw.is_unknown() {
                continue;
            }
            let board_run = obs_raw.known().cloned();
            let obs = Observations {
                now: ctx.now,
                board_run: board_run.clone(),
                ..Observations::default()
            };
            let planned = plan_factory_effects(&row.state, ctx.loop_state, ctx.limits, &obs)
                .into_iter()
                .find_map(|e| match e {
                    Effect::AfAbort { run, cause, .. } => Some((run, cause)),
                    _ => None,
                });
            let (should_mark, aborted_live) = if let Some((run, cause)) = planned {
                if !board_run
                    .as_ref()
                    .is_some_and(|br| br.is_live() && br.pr_url.is_none())
                {
                    continue;
                }
                if !self
                    .check_kill_switch_abort_gate(ctx.project_id, ctx.entry)
                    .await?
                {
                    break;
                }
                let res = self
                    .await_cancellable(
                        ctx.entry,
                        self.ports
                            .af
                            .abort(ctx.project_ref, &RunId::new(run), cause),
                    )
                    .await?;
                (
                    matches!(
                        res,
                        Ok(AbortOutcome::Converged | AbortOutcome::AcceptedPending)
                    ),
                    true,
                )
            } else if row.state.has_unconfirmed_build_run()
                && board_run.is_none()
                && !board.has_any_queued_request(&row.state.origin())
            {
                if !self
                    .check_kill_switch_abort_gate(ctx.project_id, ctx.entry)
                    .await?
                {
                    break;
                }
                (true, false)
            } else {
                (false, false)
            };
            if should_mark
                && self
                    .apply_row_event(
                        ctx,
                        row,
                        ItemEvent::KillSwitchAborted {
                            next_request_id: new_uuid(),
                        },
                    )
                    .await?
                && aborted_live
            {
                ctx.progress.aborted_runs = ctx.progress.aborted_runs.saturating_add(1);
            }
        }
        Ok(())
    }

    async fn process_active_board_items(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        items: &mut [FactoryItemStateRow],
        board: Option<&BoardSnapshot>,
        initial_start_throttled: bool,
    ) -> Result<StartCallResult, String> {
        let mut stepped = ctx.awaiting_merge_commit.clone();
        for idx in 0..items.len() {
            if !stepped.contains(&items[idx].id)
                && matches!(
                    items[idx].state.data,
                    StageData::Verifying {
                        substage: VerifySubstage::Gates,
                        ..
                    }
                )
            {
                if let Some(report) = self.process_verifying_gates(ctx, &mut items[idx]).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                stepped.insert(items[idx].id.clone());
                recompute_loop_counts_with_prs(
                    ctx.loop_state,
                    items,
                    ctx.awaiting_merge_commit,
                    Some(ctx.observed_prs),
                    Some(ctx.closed_prs),
                );
            }
        }
        for idx in 0..items.len() {
            if !stepped.contains(&items[idx].id)
                && matches!(
                    items[idx].state.data,
                    StageData::Verifying {
                        substage: VerifySubstage::Ci,
                        ..
                    }
                )
            {
                if let Some(report) = self.process_verifying_ci(ctx, &mut items[idx]).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                stepped.insert(items[idx].id.clone());
                recompute_loop_counts_with_prs(
                    ctx.loop_state,
                    items,
                    ctx.awaiting_merge_commit,
                    Some(ctx.observed_prs),
                    Some(ctx.closed_prs),
                );
            }
        }
        for idx in 0..items.len() {
            if !stepped.contains(&items[idx].id)
                && matches!(items[idx].state.data, StageData::Ready { .. })
            {
                if let Some(report) = self.process_ready_item(ctx, &mut items[idx]).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                stepped.insert(items[idx].id.clone());
                recompute_loop_counts_with_prs(
                    ctx.loop_state,
                    items,
                    ctx.awaiting_merge_commit,
                    Some(ctx.observed_prs),
                    Some(ctx.closed_prs),
                );
            }
        }
        for idx in 0..items.len() {
            if !stepped.contains(&items[idx].id)
                && matches!(
                    &items[idx].state.data,
                    StageData::Held {
                        reason: HeldReason::TooLarge
                            | HeldReason::DiffIncomplete
                            | HeldReason::CommentPolicy,
                        previous,
                    } if matches!(
                        previous.as_ref(),
                        HeldPreviousStage::Verifying { pr: Some(_), .. }
                    )
                )
            {
                if let Some(report) = self
                    .process_held_recoverable_gate_item(ctx, &mut items[idx])
                    .await?
                {
                    return Ok(StartCallResult::Stopped(report));
                }
                stepped.insert(items[idx].id.clone());
                recompute_loop_counts_with_prs(
                    ctx.loop_state,
                    items,
                    ctx.awaiting_merge_commit,
                    Some(ctx.observed_prs),
                    Some(ctx.closed_prs),
                );
            }
        }
        for item in items.iter_mut() {
            if !ctx.is_drain_allowed_item(&item.id) {
                continue;
            }
            let queued_changes = matches!(item.state.data, StageData::Queued { .. })
                && item.state.has_spec_changes_requested();
            if !ctx.limits.spec_approval && (item.state.is_spec_blocking_build() || queued_changes)
            {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                let _ = self
                    .apply_row_event(
                        ctx,
                        item,
                        ItemEvent::SpecDecided {
                            decision: af_factory_core::SpecDecision::Approve,
                            by: "auto".to_string(),
                            feedback: None,
                            decided_at: ctx.now_rfc3339.to_string(),
                        },
                    )
                    .await?;
            }
        }
        let Some(board) = board else {
            for item in items.iter_mut() {
                if !ctx.is_drain_allowed_item(&item.id) {
                    continue;
                }
                if item.state.is_spec_changes_requested()
                    && ctx.limits.spec_approval
                    && find_planned_spec_request(&item.state, ctx)
                {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(StartCallResult::Stopped(report));
                    }
                    let prev_requested_at = item
                        .state
                        .spec_approval
                        .as_ref()
                        .and_then(|s| s.requested_at.as_deref());
                    let requested_at = next_spec_requested_at(
                        ctx.now_rfc3339,
                        prev_requested_at,
                        Some(&item.updated_at),
                    );
                    if self
                        .apply_row_event(ctx, item, ItemEvent::SpecRequested { requested_at })
                        .await?
                    {
                        ctx.progress.spec_requests = ctx.progress.spec_requests.saturating_add(1);
                    }
                }
            }
            return Ok(StartCallResult::Continued);
        };
        for idx in 0..items.len() {
            if !stepped.contains(&items[idx].id)
                && matches!(
                    items[idx].state.data,
                    StageData::Verifying {
                        substage: VerifySubstage::Publish,
                        ..
                    }
                )
            {
                if let Some(report) = self
                    .process_verifying_publish(ctx, &mut items[idx], board)
                    .await?
                {
                    return Ok(StartCallResult::Stopped(report));
                }
                recompute_loop_counts_with_prs(
                    ctx.loop_state,
                    items,
                    ctx.awaiting_merge_commit,
                    Some(ctx.observed_prs),
                    Some(ctx.closed_prs),
                );
            }
        }
        for idx in 0..items.len() {
            if matches!(
                items[idx].state.data,
                StageData::Building { run: Some(_), .. }
                    | StageData::Held {
                        reason: HeldReason::NeedsHuman,
                        ..
                    }
            ) {
                if let Some(report) = self
                    .process_attached_build_run(ctx, &mut items[idx], board)
                    .await?
                {
                    return Ok(StartCallResult::Stopped(report));
                }
                recompute_loop_counts_with_prs(
                    ctx.loop_state,
                    items,
                    ctx.awaiting_merge_commit,
                    Some(ctx.observed_prs),
                    Some(ctx.closed_prs),
                );
            }
        }
        let mut throttled = initial_start_throttled;
        if ctx.is_draining() || !ctx.entry.draining.load(Ordering::Acquire) {
            for idx in 0..items.len() {
                if !ctx.is_drain_allowed_item(&items[idx].id) {
                    continue;
                }
                if matches!(items[idx].state.data, StageData::Building { run: None, .. })
                    && !items[idx].state.is_spec_pending()
                {
                    match self
                        .process_unattached_or_queued(ctx, &mut items[idx], board, throttled)
                        .await?
                    {
                        StartCallResult::Stopped(report) => {
                            return Ok(StartCallResult::Stopped(report));
                        }
                        StartCallResult::Continued => {}
                        StartCallResult::StopStartingMore => throttled = true,
                    }
                    recompute_loop_counts_with_prs(
                        ctx.loop_state,
                        items,
                        ctx.awaiting_merge_commit,
                        Some(ctx.observed_prs),
                        Some(ctx.closed_prs),
                    );
                }
            }
        }
        Ok(if throttled {
            StartCallResult::StopStartingMore
        } else {
            StartCallResult::Continued
        })
    }

    async fn process_verifying_gates(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
    ) -> Result<Option<PassReport>, String> {
        let StageData::Verifying {
            substage: VerifySubstage::Gates,
            run,
            pr: Some(pr),
            ..
        } = &row.state.data
        else {
            return Ok(None);
        };
        let run_id = run.clone();
        let pr_number = pr.number;
        let mut head_sha = pr.head_sha.clone();
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }

        if let Some(next_sha) = detect_open_pr_head_drift(ctx.observed_prs, pr_number, &head_sha) {
            if !self
                .apply_row_event(
                    ctx,
                    row,
                    ItemEvent::HeadMoved {
                        sha: next_sha.clone(),
                    },
                )
                .await?
            {
                return Ok(None);
            }
            ctx.progress.head_moves = ctx.progress.head_moves.saturating_add(1);
            head_sha = next_sha;
        }

        let project_root = Path::new(&ctx.project.path);
        let (report, manifest) = match resolve_project_effective_limits(
            project_root,
            &ctx.project.vision_path,
            ctx.limits,
        ) {
            Err(err) => {
                record_error(ctx.last_error, err.to_string());
                (
                    fail_closed_vision_gate_report(&ctx.project.vision_path, head_sha),
                    None,
                )
            }
            Ok(resolved) if !(resolved.vision_exists && resolved.vision_non_empty) => {
                record_error(
                    ctx.last_error,
                    VisionPolicyError::VisionRequired.to_string(),
                );
                (
                    fail_closed_vision_gate_report(&ctx.project.vision_path, head_sha),
                    None,
                )
            }
            Ok(_) => {
                let base_branch = ctx
                    .project
                    .default_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("main");
                match self
                    .await_cancellable(
                        ctx.entry,
                        self.ports.af.diff(ctx.project_ref, base_branch, &head_sha),
                    )
                    .await?
                {
                    Ok(diff_text) => {
                        if let Some(report) = self.mid_pass_stop(ctx).await? {
                            return Ok(Some(report));
                        }
                        let (comment_policy_violations, comment_policy_summary) =
                            if ctx.project.no_comment_policy {
                                let res = evaluate_diff_comment_policy(diff_text.clone()).await?;
                                #[cfg(test)]
                                if let Some(hook) = &self.on_test_hook {
                                    hook("comment_policy");
                                }
                                if let Some(report) = self.mid_pass_stop(ctx).await? {
                                    return Ok(Some(report));
                                }
                                res
                            } else {
                                (0, Vec::new())
                            };
                        match evaluate_project_diff_gates_with_manifest(&ProjectDiffGateInput {
                            project_root,
                            configured_vision_path: &ctx.project.vision_path,
                            base_limits: ctx.limits,
                            base_sha: base_branch,
                            head_sha: &head_sha,
                            diff_text: &diff_text,
                            expected_paths: None,
                            diff_truncated: false,
                            comment_policy_violations,
                            comment_policy_summary: &comment_policy_summary,
                        }) {
                            Ok((report, manifest)) => (report, Some(manifest)),
                            Err(err) => {
                                record_error(ctx.last_error, err.to_string());
                                (
                                    fail_closed_vision_gate_report(
                                        &ctx.project.vision_path,
                                        head_sha,
                                    ),
                                    None,
                                )
                            }
                        }
                    }
                    Err(PortError::NotFound(msg)) => {
                        if let Some(report) = self.mid_pass_stop(ctx).await? {
                            return Ok(Some(report));
                        }
                        record_error(ctx.last_error, msg);
                        (fail_closed_missing_diff_gate_report(head_sha), None)
                    }
                    Err(err) => {
                        record_error(ctx.last_error, err.to_string());
                        return Ok(None);
                    }
                }
            }
        };

        self.persist_gate_report(ctx, &row.id, &run_id, &report, manifest.as_ref())
            .await?;

        if self
            .apply_row_event(
                ctx,
                row,
                ItemEvent::GatesEvaluated {
                    report,
                    at: ctx.now,
                },
            )
            .await?
        {
            ctx.progress.gates_evaluated = ctx.progress.gates_evaluated.saturating_add(1);
        }
        Ok(None)
    }

    async fn persist_gate_report(
        &self,
        ctx: &PassWorkCtx<'_>,
        item_id: &str,
        run_id: &str,
        report: &GateReport,
        manifest: Option<&ReviewManifest>,
    ) -> Result<(), String> {
        let report_json = json!({
            "gateReport": report,
            "manifest": manifest,
        });
        let manifest_sha256 = if let Some(manifest) = manifest {
            manifest.canonical_sha256()
        } else {
            let encoded = serde_json::to_vec(&report_json).map_err(|err| err.to_string())?;
            let digest = Sha256::digest(&encoded);
            format!("{digest:x}")
        };
        let project_id = ctx.project_id.to_string();
        let item_id = item_id.to_string();
        let run_id = run_id.to_string();
        let head_sha = report.head_sha.clone();
        let created_at = ctx.now_rfc3339.to_string();
        run_db(&self.db, move |db| {
            db.upsert_factory_review_gate_report(&FactoryReviewGateReportInput {
                project_id: &project_id,
                item_id: &item_id,
                run_id: &run_id,
                head_sha: &head_sha,
                manifest_sha256: &manifest_sha256,
                report_json: &report_json,
                mode: "enforce",
                created_at: &created_at,
            })
        })
        .await
        .map(|_| ())
        .map_err(|err| err.to_string())
    }

    async fn check_readiness(
        root: PathBuf,
        repo: PathBuf,
        target: af_review_gate::readiness::Target,
        signed: Option<super::signed_readiness::Observation>,
    ) -> Result<(), &'static str> {
        tokio::task::spawn_blocking(move || {
            use std::io::Read;
            if let Some(obs) = signed {
                return obs.check(&root, &repo, &target);
            }
            let dir = af_review_gate::readiness::private_directory(&root, &repo)?;
            let path = target.path(&dir);
            let meta = path.symlink_metadata().map_err(|_| "missing_receipt")?;
            if !meta.is_file() || meta.len() > 8192 {
                return Err("invalid_receipt");
            }
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .and_then(|file| file.take(8193).read_to_end(&mut bytes))
                .map_err(|_| "unreadable_receipt")?;
            if !target.accepts(&bytes) || !path.is_file() {
                return Err("invalid_receipt");
            }
            Ok(())
        })
        .await
        .map_err(|_| "readiness_worker_error")?
    }

    async fn sum_item_runs_spend_usd(
        &self,
        args: &mut RunSpendArgs<'_>,
        all_runs: &[String],
        cost_snap: Option<&crate::factory::ports::CostSnapshot>,
    ) -> Result<CumulativeSpendOutcome, String> {
        let mut cumulative_spent = 0.0_f64;
        let mut saw_any_cost = false;
        for run_id in all_runs {
            let today_spent = cost_snap.and_then(|snap| snap.run_known_spend_usd(run_id));
            let mut run_spent = today_spent;
            if let Some(report) = self
                .check_mid_pass_or_stop(MidPassStopArgs {
                    project_id: args.project_id,
                    entry: args.entry,
                    worker: args.worker,
                    limits: args.limits,
                    now_rfc3339: args.now_rfc3339,
                    progress: args.progress,
                    loop_state: args.loop_state,
                    resume: args.resume,
                })
                .await?
            {
                return Ok(CumulativeSpendOutcome::Stopped(report));
            }
            match self
                .await_cancellable(
                    args.entry,
                    self.ports
                        .af
                        .cost_run(args.project_ref, &RunId::new(run_id.clone())),
                )
                .await?
            {
                Ok(run_snap) => {
                    let lifetime_spent = max_finite_opt(
                        run_snap.run_known_spend_usd(run_id),
                        run_snap
                            .known_total_usd()
                            .or(run_snap.total_known_floor_usd),
                    );
                    run_spent = max_finite_opt(today_spent, lifetime_spent);
                }
                Err(err) => {
                    record_error(args.last_error, err.to_string());
                }
            }
            if let Some(usd) = run_spent.filter(|v| v.is_finite() && *v >= 0.0) {
                cumulative_spent += usd;
                saw_any_cost = true;
            }
        }
        Ok(CumulativeSpendOutcome::Spend(
            saw_any_cost.then_some(cumulative_spent),
        ))
    }

    async fn check_cumulative_item_budget(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
    ) -> Result<(bool, Option<PassReport>), String> {
        if ctx.limits.item_budget_usd.is_none() {
            return Ok((false, None));
        }
        let all_runs = row.state.all_run_ids();
        if all_runs.is_empty() {
            return Ok((false, None));
        }
        let day_start = self.ports.clock.local_day_start();
        let cost_snap = self
            .await_cancellable(
                ctx.entry,
                self.ports.af.cost_since(ctx.project_ref, day_start),
            )
            .await?
            .ok();
        let mut spend_args = RunSpendArgs {
            project_id: ctx.project_id,
            project_ref: ctx.project_ref,
            entry: ctx.entry,
            worker: ctx.worker,
            limits: ctx.limits,
            now_rfc3339: ctx.now_rfc3339,
            progress: *ctx.progress,
            loop_state: ctx.loop_state,
            resume: ctx.resume,
            last_error: ctx.last_error,
        };
        let cumulative_spent = match self
            .sum_item_runs_spend_usd(&mut spend_args, &all_runs, cost_snap.as_ref())
            .await?
        {
            CumulativeSpendOutcome::Stopped(report) => return Ok((true, Some(report))),
            CumulativeSpendOutcome::Spend(Some(usd)) => usd,
            CumulativeSpendOutcome::Spend(None) => return Ok((false, None)),
        };
        if !ctx.limits.is_item_budget_exceeded(cumulative_spent) {
            return Ok((false, None));
        }
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok((true, Some(report)));
        }
        let _ = self
            .apply_row_event(
                ctx,
                row,
                ItemEvent::ItemBudgetExceeded {
                    spent_usd: cumulative_spent,
                },
            )
            .await?;
        Ok((true, None))
    }

    async fn check_readiness_rejection(
        root: PathBuf,
        repo: PathBuf,
        project: String,
        head: String,
        signed: super::signed_readiness::Observation,
    ) -> Result<Option<super::signed_readiness::ReviewRejectionSummary>, &'static str> {
        tokio::task::spawn_blocking(move || signed.check_rejection(&root, &repo, &project, &head))
            .await
            .map_err(|_| "readiness_worker_error")?
    }

    async fn record_review_lessons_once(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &FactoryItemStateRow,
        pr_number: u64,
        summary: Option<&super::signed_readiness::ReviewRejectionSummary>,
    ) {
        if row.state.trust != Some(af_factory_core::TrustKind::Trusted) {
            return;
        }
        let Some(s) = summary else {
            return;
        };
        if s.lesson_findings.is_empty() {
            return;
        }
        let pid = ctx.project_id.to_string();
        let item_id = row.id.clone();
        let verdict_key = format!("v:{}:{}:{}:{}", row.id, pr_number, s.head_sha, s.round);
        let inputs: Vec<af_desk_db::factory::FactoryLessonInput> = s
            .lesson_findings
            .iter()
            .map(|f| af_desk_db::factory::FactoryLessonInput {
                severity: f.severity.clone(),
                message: f.message.clone(),
            })
            .collect();
        if let Err(err) = run_db(&self.db, move |db| {
            db.record_factory_review_lessons_for_verdict(
                &pid,
                &item_id,
                Some(pr_number),
                Some(&verdict_key),
                &inputs,
            )
        })
        .await
        {
            record_error(
                ctx.last_error,
                format!("factory_lessons: PR {pr_number} {err}"),
            );
        }
    }

    async fn handle_readiness_review_rejection(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        reason: &str,
        pr_number: u64,
        summary: Option<&super::signed_readiness::ReviewRejectionSummary>,
    ) -> Result<(bool, Option<PassReport>), String> {
        match reason {
            "human_review_required" => {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok((true, Some(report)));
                }
                record_error(
                    ctx.last_error,
                    format!("factory_readiness: PR {pr_number} {reason}"),
                );
                if self
                    .apply_row_event(
                        ctx,
                        row,
                        ItemEvent::ReviewEscalated {
                            reason: HeldReason::NeedsHuman,
                        },
                    )
                    .await?
                {
                    self.record_review_lessons_once(ctx, row, pr_number, summary)
                        .await;
                }
                Ok((true, None))
            }
            "changes_requested" => {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok((true, Some(report)));
                }
                let effective_max = ctx.limits.effective_max_fix_attempts();
                if row.state.fix_attempts >= effective_max {
                    record_error(
                        ctx.last_error,
                        format!("factory_readiness: PR {pr_number} {reason}"),
                    );
                    if self
                        .apply_row_event(
                            ctx,
                            row,
                            ItemEvent::ReviewEscalated {
                                reason: HeldReason::NeedsHuman,
                            },
                        )
                        .await?
                    {
                        self.record_review_lessons_once(ctx, row, pr_number, summary)
                            .await;
                    }
                    return Ok((true, None));
                }
                if ctx.loop_state.effective_pause_reason(ctx.limits).is_some() {
                    record_error(
                        ctx.last_error,
                        format!("factory_readiness: PR {pr_number} {reason} (paused)"),
                    );
                    if matches!(row.state.data, StageData::Ready { .. }) {
                        let _ = self
                            .apply_row_event(
                                ctx,
                                row,
                                ItemEvent::Rereview {
                                    board_check: af_factory_core::BoardRunCheck::Unchecked,
                                },
                            )
                            .await?;
                    }
                    self.record_review_lessons_once(ctx, row, pr_number, summary)
                        .await;
                    return Ok((true, None));
                }
                let (budget_hit, stop_report) = self.check_cumulative_item_budget(ctx, row).await?;
                if budget_hit {
                    return Ok((true, stop_report));
                }
                let feedback = summary.map(|s| ReviseFeedback {
                    round: s.round,
                    pr_number,
                    head_sha: s.head_sha.clone(),
                    findings: s.findings.clone(),
                });
                let event = ItemEvent::ReviseRequested {
                    new_request_id: new_uuid(),
                    max_fix_attempts: effective_max,
                    reason: Some(reason.to_string()),
                    feedback,
                };
                record_error(
                    ctx.last_error,
                    format!("factory_readiness: PR {pr_number} {reason}"),
                );
                if self.apply_row_event(ctx, row, event).await? {
                    self.record_review_lessons_once(ctx, row, pr_number, summary)
                        .await;
                }
                Ok((true, None))
            }
            _ => Ok((false, None)),
        }
    }

    async fn process_verifying_ci(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
    ) -> Result<Option<PassReport>, String> {
        let StageData::Verifying {
            substage: VerifySubstage::Ci,
            pr: Some(pr),
            run,
            ci_wait_since,
            ..
        } = &row.state.data
        else {
            return Ok(None);
        };
        let run_id = run.clone();
        let pr_number = pr.number;
        let head_sha = pr.head_sha.clone();
        let wait_since = ci_wait_since.unwrap_or(ctx.now);
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }

        let Some(pr_snap) = ctx.observed_prs.get(&pr_number) else {
            return Ok(None);
        };
        if let Some(next_sha) = detect_open_pr_head_drift(ctx.observed_prs, pr_number, &head_sha) {
            if self
                .apply_row_event(ctx, row, ItemEvent::HeadMoved { sha: next_sha })
                .await?
            {
                ctx.progress.head_moves = ctx.progress.head_moves.saturating_add(1);
            }
            return Ok(None);
        }
        if pr_snap.state != PrState::Open {
            return Ok(None);
        }

        let status = evaluate_ci(&pr_snap.checks, wait_since, ctx.now, ctx.limits);
        let scoped = self
            .data_dir
            .join("verified-projects")
            .join(af_review_gate::sha256_hex(ctx.project_id.as_bytes()));
        let enabled = !matches!(
            scoped.symlink_metadata(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        );
        let mut stale_rejection_error = false;
        if enabled && pr_snap.head_sha == head_sha {
            let obs = super::signed_readiness::Observation {
                repo: match ctx.gh_repo {
                    GhRepoState::Ready(repo) => repo.to_string(),
                    _ => String::new(),
                },
                pr: pr_number,
                base: pr_snap.base.clone(),
                now: ctx.now,
                history_dir: super::signed_readiness::resolve_project_history_dir(
                    ctx.project_id,
                    self.history_root.as_deref(),
                ),
            };
            match Self::check_readiness_rejection(
                scoped.clone(),
                ctx.project_ref.repo_path.clone(),
                ctx.project_id.to_string(),
                head_sha.clone(),
                obs,
            )
            .await
            {
                Ok(Some(summary)) => {
                    let (handled, stop_report) = self
                        .handle_readiness_review_rejection(
                            ctx,
                            row,
                            summary.outcome,
                            pr_number,
                            Some(&summary),
                        )
                        .await?;
                    if handled {
                        return Ok(stop_report);
                    }
                }
                Ok(None) | Err("missing_history" | "missing_policy") => {}
                Err("stale_review_rejection") => {
                    record_error(
                        ctx.last_error,
                        format!("factory_readiness: PR {pr_number} stale_review_rejection"),
                    );
                    stale_rejection_error = true;
                }
                Err(reason) => {
                    record_error(
                        ctx.last_error,
                        format!("factory_readiness: PR {pr_number} {reason}"),
                    );
                    return Ok(None);
                }
            }
        }
        if status == CiStatus::Pending {
            return Ok(None);
        }
        if matches!(status, CiStatus::Green | CiStatus::NoneAfterGrace) && stale_rejection_error {
            return Ok(None);
        }
        if matches!(status, CiStatus::Green | CiStatus::NoneAfterGrace)
            && let Some(root) = if enabled {
                Some(&scoped)
            } else {
                self.evidence_root.as_ref()
            }
        {
            let check =
                match af_review_gate::readiness::Target::new(ctx.project_id, &run_id, &head_sha) {
                    Ok(target) if pr_snap.head_sha == head_sha => {
                        Self::check_readiness(
                            root.clone(),
                            ctx.project_ref.repo_path.clone(),
                            target,
                            enabled.then(|| super::signed_readiness::Observation {
                                repo: match ctx.gh_repo {
                                    GhRepoState::Ready(repo) => repo.to_string(),
                                    _ => String::new(),
                                },
                                pr: pr_number,
                                base: pr_snap.base.clone(),
                                now: ctx.now,
                                history_dir: super::signed_readiness::resolve_project_history_dir(
                                    ctx.project_id,
                                    self.history_root.as_deref(),
                                ),
                            }),
                        )
                        .await
                    }
                    _ => Err("invalid_target"),
                };
            if let Err(reason) = check {
                record_error(
                    ctx.last_error,
                    format!("factory_readiness: PR {pr_number} {reason}"),
                );
                return Ok(None);
            }
            if let Some(report) = self.mid_pass_stop(ctx).await? {
                return Ok(Some(report));
            }
        }
        if self
            .apply_row_event(ctx, row, ItemEvent::CiObserved { status })
            .await?
        {
            if matches!(row.state.data, StageData::Ready { .. }) {
                ctx.progress.ready_items = ctx.progress.ready_items.saturating_add(1);
                self.record_success_with_resume_sync(
                    ctx.project_id,
                    ctx.entry,
                    ctx.loop_state,
                    ctx.limits,
                    ctx.resume,
                )
                .await?;
            } else if counts_as_consecutive_failure(&row.state) {
                self.record_failure_with_resume_sync(
                    ctx.project_id,
                    ctx.entry,
                    ctx.loop_state,
                    ctx.limits,
                    true,
                    ctx.resume,
                )
                .await?;
            }
        }
        Ok(None)
    }

    async fn process_ready_item(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
    ) -> Result<Option<PassReport>, String> {
        let StageData::Ready {
            run, pr, head_sha, ..
        } = &row.state.data
        else {
            return Ok(None);
        };
        let pr_number = pr.number;
        let current_head = head_sha.clone();
        let run_id = run.clone();
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }

        if let Some(next_sha) =
            detect_open_pr_head_drift(ctx.observed_prs, pr_number, &current_head)
            && self
                .apply_row_event(ctx, row, ItemEvent::HeadMoved { sha: next_sha })
                .await?
        {
            ctx.progress.head_moves = ctx.progress.head_moves.saturating_add(1);
            return Ok(None);
        }

        let Some(pr_snap) = ctx.observed_prs.get(&pr_number) else {
            return Ok(None);
        };
        if pr_snap.state != PrState::Open {
            return Ok(None);
        }
        let scoped = self
            .data_dir
            .join("verified-projects")
            .join(af_review_gate::sha256_hex(ctx.project_id.as_bytes()));
        let enabled = !matches!(
            scoped.symlink_metadata(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        );
        if enabled {
            if pr_snap.head_sha == current_head {
                let obs = super::signed_readiness::Observation {
                    repo: match ctx.gh_repo {
                        GhRepoState::Ready(repo) => repo.to_string(),
                        _ => String::new(),
                    },
                    pr: pr_number,
                    base: pr_snap.base.clone(),
                    now: ctx.now,
                    history_dir: super::signed_readiness::resolve_project_history_dir(
                        ctx.project_id,
                        self.history_root.as_deref(),
                    ),
                };
                match Self::check_readiness_rejection(
                    scoped.clone(),
                    ctx.project_ref.repo_path.clone(),
                    ctx.project_id.to_string(),
                    current_head.clone(),
                    obs,
                )
                .await
                {
                    Ok(Some(summary)) => {
                        let (handled, stop_report) = self
                            .handle_readiness_review_rejection(
                                ctx,
                                row,
                                summary.outcome,
                                pr_number,
                                Some(&summary),
                            )
                            .await?;
                        if handled {
                            return Ok(stop_report);
                        }
                    }
                    Ok(None) | Err("missing_history" | "missing_policy") => {}
                    Err(reason) => {
                        if let Some(report) = self.mid_pass_stop(ctx).await? {
                            return Ok(Some(report));
                        }
                        record_error(
                            ctx.last_error,
                            format!("factory_readiness: PR {pr_number} {reason}"),
                        );
                        self.apply_row_event(
                            ctx,
                            row,
                            ItemEvent::Rereview {
                                board_check: af_factory_core::BoardRunCheck::Unchecked,
                            },
                        )
                        .await?;
                        return Ok(None);
                    }
                }
            }
            let check = match af_review_gate::readiness::Target::new(
                ctx.project_id,
                &run_id,
                &current_head,
            ) {
                Ok(target) if pr_snap.head_sha == current_head => {
                    Self::check_readiness(
                        scoped,
                        ctx.project_ref.repo_path.clone(),
                        target,
                        Some(super::signed_readiness::Observation {
                            repo: match ctx.gh_repo {
                                GhRepoState::Ready(repo) => repo.to_string(),
                                _ => String::new(),
                            },
                            pr: pr_number,
                            base: pr_snap.base.clone(),
                            now: ctx.now,
                            history_dir: super::signed_readiness::resolve_project_history_dir(
                                ctx.project_id,
                                self.history_root.as_deref(),
                            ),
                        }),
                    )
                    .await
                }
                _ => Err("invalid_target"),
            };
            #[cfg(test)]
            if let Some(hook) = &self.on_test_hook {
                hook("readiness");
            }
            if let Err(reason) = check {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(Some(report));
                }
                record_error(
                    ctx.last_error,
                    format!("factory_readiness: PR {pr_number} {reason}"),
                );
                self.apply_row_event(
                    ctx,
                    row,
                    ItemEvent::Rereview {
                        board_check: af_factory_core::BoardRunCheck::Unchecked,
                    },
                )
                .await?;
            }
        }
        Ok(None)
    }

    async fn process_held_recoverable_gate_item(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
    ) -> Result<Option<PassReport>, String> {
        let StageData::Held {
            reason: HeldReason::TooLarge | HeldReason::DiffIncomplete | HeldReason::CommentPolicy,
            previous,
        } = &row.state.data
        else {
            return Ok(None);
        };
        let HeldPreviousStage::Verifying { pr: Some(pr), .. } = previous.as_ref() else {
            return Ok(None);
        };
        let pr_number = pr.number;
        let current_head = pr.head_sha.clone();
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }

        if let Some(next_sha) =
            detect_open_pr_head_drift(ctx.observed_prs, pr_number, &current_head)
            && self
                .apply_row_event(ctx, row, ItemEvent::HeadMoved { sha: next_sha })
                .await?
        {
            ctx.progress.head_moves = ctx.progress.head_moves.saturating_add(1);
        }
        Ok(None)
    }

    async fn reconcile_inboxes(
        &self,
        project_id: &str,
        items: &[FactoryItemStateRow],
        loop_state: &LoopState,
        limits: &FactoryLimits,
        now: Timestamp,
    ) -> (usize, usize, Option<String>) {
        let mut raised = 0usize;
        let mut resolved = 0usize;
        let mut first_error = None;
        for row in items {
            let open_kind = match self.ports.inbox.open_kind(project_id, &row.id).await {
                Ok(kind) => kind,
                Err(err) => {
                    record_error(&mut first_error, err.to_string());
                    continue;
                }
            };
            let obs = Observations {
                now,
                board_run: None,
                pr_obs: None,
                item_spend_usd: None,
                open_inbox: open_kind,
                own_open_previous_pr: false,
            };
            let effects = plan_factory_effects(&row.state, loop_state, limits, &obs);
            let refresh_spec_inbox = if loop_state.gate_stop_reason().is_none()
                && matches!(obs.open_inbox, Some(InboxKind::SpecApproval))
                && let Some(spec) = row.state.spec_approval.as_ref()
                && spec.rounds > 0
                && row.state.is_spec_pending()
            {
                let pid = project_id.to_string();
                let iid = row.id.clone();
                let current_body = run_db(&self.db, move |db| {
                    db.get_open_factory_inbox_body(&pid, &iid)
                })
                .await
                .ok()
                .flatten();
                spec_inbox_needs_refresh(current_body.as_deref(), spec)
            } else {
                false
            };
            for effect in effects {
                match effect {
                    Effect::ResolveInbox { item_id } => {
                        match self.ports.inbox.resolve(project_id, &item_id).await {
                            Ok(()) => {
                                resolved = resolved.saturating_add(1);
                            }
                            Err(err) => {
                                record_error(&mut first_error, err.to_string());
                            }
                        }
                    }
                    Effect::RaiseInbox {
                        item_id,
                        kind,
                        priority,
                    } => {
                        let mut notice =
                            build_inbox_notice(project_id, &row.state, &item_id, kind, priority);
                        let already_open = self
                            .ports
                            .inbox
                            .open_kind(project_id, &item_id)
                            .await
                            .ok()
                            .flatten()
                            .is_some();
                        if !already_open
                            && !row.state.has_failed_after_merge()
                            && !matches!(notice.kind, InboxKind::LoopPaused { .. })
                            && let Some(detail_text) = notice.detail.as_deref()
                            && detail_text.chars().count() > 200
                        {
                            let settings = af_desk_db::read_settings_json(&self.data_dir);
                            let util_exec = self.utility_executor();
                            notice.detail = Some(
                                summarize_factory_notice_detail(
                                    &settings,
                                    &format!("factory:{project_id}:{item_id}"),
                                    detail_text,
                                    util_exec.as_ref(),
                                )
                                .await,
                            );
                        }
                        match self.ports.inbox.raise(notice).await {
                            Ok(()) => {
                                raised = raised.saturating_add(1);
                            }
                            Err(err) => {
                                record_error(&mut first_error, err.to_string());
                            }
                        }
                    }
                    Effect::AfStart { .. }
                    | Effect::AfPublish { .. }
                    | Effect::AfAbort { .. }
                    | Effect::RequestSpec { .. } => {}
                }
            }
            if refresh_spec_inbox {
                let notice = build_inbox_notice(
                    project_id,
                    &row.state,
                    &row.id,
                    InboxKind::SpecApproval,
                    InboxPriority::Normal,
                );
                if let Err(err) = self.ports.inbox.raise(notice).await {
                    record_error(&mut first_error, err.to_string());
                }
            }
        }
        (raised, resolved, first_error)
    }

    async fn record_observed_providers(
        &self,
        project: &ProjectRecord,
        settings: &Value,
        board: &BoardSnapshot,
        items: &mut [FactoryItemStateRow],
        at: &str,
    ) -> Result<(), String> {
        let configured = configured_provider(None, project.default_provider.as_deref(), settings);
        for row in items
            .iter_mut()
            .filter(|row| row.state.provider.is_none() && !row.state.is_terminal())
        {
            let Some(RunProvider::Recorded(provider)) = board_run_of(board, &row.state)
                .and_then(|run| observed_run_provider(run.provider.as_deref(), configured))
            else {
                continue;
            };
            let event = ItemEvent::ProviderSelected {
                provider: provider.id().to_string(),
            };
            if let Some(updated) = self
                .apply_event_or_skip(&project.id, &row.id, row.rev, event, at)
                .await?
            {
                *row = updated;
            }
        }
        Ok(())
    }

    fn unrecorded_run_notice_for(
        &self,
        project: &ProjectRecord,
        settings: &Value,
        item: &ItemState,
        run: &BoardRunEntry,
        unobserved: &mut HashSet<String>,
    ) -> Option<WorkerNotice> {
        let configured = configured_provider(None, project.default_provider.as_deref(), settings);
        let RunProvider::Unrecorded(provider) =
            observed_run_provider(run.provider.as_deref(), configured)?
        else {
            return None;
        };
        if run.is_live_free() {
            return None;
        }
        let Some(blocked) = self.attach_supervisor().map_or(Some(None), |attach| {
            attach.settled_run_block(run.run.as_str())
        }) else {
            unobserved.insert(unrecorded_notice_key(&item.id));
            return None;
        };
        let text = unrecorded_run_notice(provider, blocked.as_deref());
        Some(WorkerNotice {
            key: unrecorded_notice_key(&item.id),
            state: text.clone(),
            title: format!("{} #{}: {text}", project.name, item.issue.number),
            detail: item.issue.title.clone(),
        })
    }

    async fn reconcile_worker_notices(
        &self,
        project_id: &str,
        desired: Vec<WorkerNotice>,
        unobserved: &HashSet<String>,
        progress: &mut PassProgress,
        last_error: &mut Option<String>,
    ) -> Result<Value, String> {
        let pid = project_id.to_string();
        let row = run_db(&self.db, move |db| db.get_factory_loop_row(&pid))
            .await
            .map_err(|err| err.to_string())?;
        let mut open: BTreeMap<String, String> = row
            .and_then(|r| r.loop_data.get("workerNotices").cloned())
            .and_then(|raw| serde_json::from_value(raw).ok())
            .unwrap_or_default();
        let stale: Vec<String> = open
            .keys()
            .filter(|key| !unobserved.contains(*key) && !desired.iter().any(|n| n.key == **key))
            .cloned()
            .collect();
        for key in stale {
            match self.ports.inbox.resolve(project_id, &key).await {
                Ok(()) => {
                    open.remove(&key);
                    progress.inbox_resolved = progress.inbox_resolved.saturating_add(1);
                }
                Err(err) => record_error(last_error, err.to_string()),
            }
        }
        for notice in desired {
            if open.get(&notice.key) == Some(&notice.state) {
                continue;
            }
            let raised = InboxNotice {
                project_id: project_id.to_string(),
                item_id: notice.key.clone(),
                kind: InboxKind::WorkerNotice,
                priority: InboxPriority::Normal,
                title: notice.title,
                detail: Some(notice.detail),
                pr: None,
            };
            match self.ports.inbox.raise(raised).await {
                Ok(()) => {
                    open.insert(notice.key, notice.state);
                    progress.inbox_raised = progress.inbox_raised.saturating_add(1);
                }
                Err(err) => record_error(last_error, err.to_string()),
            }
        }
        Ok(json!(open))
    }

    pub async fn hold_worker_notices(&self, project_id: &str) -> OwnedMutexGuard<()> {
        self.notice_lock(project_id).lock_owned().await
    }

    pub async fn retire_manual_project(
        &self,
        project_id: &str,
        _held: OwnedMutexGuard<()>,
    ) -> Result<(), String> {
        self.stop_project_task(project_id);
        self.close_worker_notices(project_id).await
    }

    async fn close_worker_notices(&self, project_id: &str) -> Result<(), String> {
        let pid = project_id.to_string();
        let Some(row) = run_db(&self.db, move |db| db.get_factory_loop_row(&pid))
            .await
            .map_err(|err| err.to_string())?
            .filter(|row| {
                row.loop_data
                    .get("workerNotices")
                    .and_then(Value::as_object)
                    .is_some_and(|open| !open.is_empty())
            })
        else {
            return Ok(());
        };
        let fields = self
            .retire_worker_state(
                project_id,
                StopReason::ManualOrAssisted,
                &mut PassProgress::default(),
            )
            .await?;
        let pid = project_id.to_string();
        let patch = Value::Object(fields);
        run_db(&self.db, move |db| {
            db.merge_factory_loop_state_checking_resume(
                &pid, 0, &row.state, &patch, &row.state, &patch,
            )
        })
        .await
        .map_err(|err| err.to_string())?;
        sync_db_events_and_notify(&self.db, &self.realtime).await;
        Ok(())
    }

    async fn retire_worker_state(
        &self,
        project_id: &str,
        stop_reason: StopReason,
        progress: &mut PassProgress,
    ) -> Result<Map<String, Value>, String> {
        let mut fields = Map::new();
        if matches!(
            stop_reason,
            StopReason::Disabled | StopReason::ManualOrAssisted
        ) {
            let notices = self
                .reconcile_worker_notices(
                    project_id,
                    Vec::new(),
                    &HashSet::new(),
                    progress,
                    &mut None,
                )
                .await?;
            fields.insert("workerRefusal".to_string(), Value::Null);
            fields.insert("workerNotices".to_string(), notices);
        }
        Ok(fields)
    }

    async fn process_verifying_publish(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        board: &BoardSnapshot,
    ) -> Result<Option<PassReport>, String> {
        let StageData::Verifying {
            substage: VerifySubstage::Publish,
            run,
            ..
        } = &row.state.data
        else {
            return Ok(None);
        };
        let run_id = RunId::new(run.clone());
        if let Some(pr) = board.pr_for_run(&run_id) {
            if let Some(report) = self.mid_pass_stop(ctx).await? {
                return Ok(Some(report));
            }
            let event = ItemEvent::Published {
                pr: PrRef {
                    number: pr.number,
                    url: pr.url.clone(),
                    head_sha: pr.sha.clone(),
                },
            };
            if self.apply_row_event(ctx, row, event).await? {
                ctx.entry.clear_publish_failures(&row.id);
                ctx.progress.runs_adopted = ctx.progress.runs_adopted.saturating_add(1);
            }
            return Ok(None);
        }

        let BoardRunObservation::Known(board_run) = board.observe_run(Some(&run_id), None, None)
        else {
            return Ok(None);
        };
        if board_run.desired != RunDesired::Done || board_run.pr_url.is_some() {
            return Ok(None);
        }
        let obs = Observations {
            now: ctx.now,
            board_run: Some(board_run),
            ..Observations::default()
        };
        let Some(target_run) = plan_factory_effects(&row.state, ctx.loop_state, ctx.limits, &obs)
            .into_iter()
            .find_map(|e| match e {
                Effect::AfPublish { run, .. } => Some(run),
                _ => None,
            })
        else {
            return Ok(None);
        };
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }

        match self
            .await_cancellable(
                ctx.entry,
                self.ports
                    .af
                    .publish(ctx.project_ref, &RunId::new(target_run)),
            )
            .await?
        {
            Ok(outcome) => {
                *ctx.board_dirty = true;
                ctx.entry.clear_publish_failures(&row.id);
                let event = ItemEvent::Published {
                    pr: outcome.pr().clone(),
                };
                if self.apply_row_event(ctx, row, event).await? {
                    ctx.progress.published_prs = ctx.progress.published_prs.saturating_add(1);
                }
            }
            Err(err) => {
                record_error(ctx.last_error, err.to_string());
                if ctx.entry.record_publish_failure(&row.id)
                    >= af_factory_core::PUBLISH_MAX_ATTEMPTS
                {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(Some(report));
                    }
                    if self
                        .apply_row_event(ctx, row, ItemEvent::PublishFailed)
                        .await?
                    {
                        ctx.entry.clear_publish_failures(&row.id);
                    }
                }
            }
        }
        Ok(None)
    }

    async fn process_attached_build_run(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        board: &BoardSnapshot,
    ) -> Result<Option<PassReport>, String> {
        let (run_str, is_needs_human) = match &row.state.data {
            StageData::Building { run: Some(run), .. } => (run.clone(), false),
            StageData::Held {
                reason: HeldReason::NeedsHuman,
                previous,
            } => match previous.as_ref() {
                HeldPreviousStage::Building { run: Some(run), .. } => (run.clone(), true),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let run_id = RunId::new(run_str);
        let BoardRunObservation::Known(board_run) = board.observe_run(Some(&run_id), None, None)
        else {
            return Ok(None);
        };
        match board_run.desired {
            RunDesired::Done => {
                let verified_sha = if let Some(sha) = board_run
                    .done_sha
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| is_valid_commit_sha(s))
                {
                    sha.to_string()
                } else {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(Some(report));
                    }
                    match self
                        .await_cancellable(
                            ctx.entry,
                            self.ports.af.run_done_sha(ctx.project_ref, &run_id),
                        )
                        .await?
                    {
                        Ok(DoneSha::Known { sha }) if is_valid_commit_sha(&sha) => sha,
                        Ok(_) => return Ok(None),
                        Err(err) => {
                            record_error(ctx.last_error, err.to_string());
                            return Ok(None);
                        }
                    }
                };
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(Some(report));
                }
                if self
                    .apply_row_event(ctx, row, ItemEvent::RunDone { sha: verified_sha })
                    .await?
                {
                    ctx.progress.runs_completed = ctx.progress.runs_completed.saturating_add(1);
                    return self.process_verifying_publish(ctx, row, board).await;
                }
            }
            RunDesired::Aborted => {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(Some(report));
                }
                let event = ItemEvent::RunEnded {
                    outcome: aborted_outcome_for_run(board, &run_id),
                    code: None,
                };
                if self.apply_row_event(ctx, row, event).await? {
                    ctx.progress.cleanup_events = ctx.progress.cleanup_events.saturating_add(1);
                    self.record_failure_with_resume_sync(
                        ctx.project_id,
                        ctx.entry,
                        ctx.loop_state,
                        ctx.limits,
                        counts_as_consecutive_failure(&row.state),
                        ctx.resume,
                    )
                    .await?;
                }
            }
            RunDesired::Live | RunDesired::Paused | RunDesired::Held => {
                if is_needs_human != (board_run.waiting == WaitingKind::Human) {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(Some(report));
                    }
                    let event = ItemEvent::RunObserved {
                        desired: board_run.desired,
                        waiting: board_run.waiting,
                    };
                    let _ = self.apply_row_event(ctx, row, event).await?;
                }
            }
        }
        Ok(None)
    }

    async fn process_unattached_or_queued(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        board: &BoardSnapshot,
        start_throttled: bool,
    ) -> Result<StartCallResult, String> {
        let (req_id, is_queued, is_spec_revision) = match &row.state.data {
            StageData::Queued {
                request_id,
                resume_required: false,
            } => (request_id.clone(), true, false),
            StageData::Building {
                request_id,
                run: None,
            } if row.state.is_spec_changes_requested() => (request_id.clone(), false, true),
            StageData::Building {
                request_id,
                run: None,
            } if !row.state.is_spec_blocking_build() => (request_id.clone(), false, false),
            _ => return Ok(StartCallResult::Continued),
        };
        if is_spec_revision {
            if find_planned_spec_request(&row.state, ctx) {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                let prev_requested_at = row
                    .state
                    .spec_approval
                    .as_ref()
                    .and_then(|s| s.requested_at.as_deref());
                let requested_at = next_spec_requested_at(
                    ctx.now_rfc3339,
                    prev_requested_at,
                    Some(&row.updated_at),
                );
                if self
                    .apply_row_event(ctx, row, ItemEvent::SpecRequested { requested_at })
                    .await?
                {
                    ctx.progress.spec_requests = ctx.progress.spec_requests.saturating_add(1);
                }
            }
            return Ok(StartCallResult::Continued);
        }

        let origin = row.state.origin();

        match observe_board_for_unattached(
            board,
            &origin,
            Some(&req_id),
            row.state.retry_count == 0 && row.state.fix_attempts == 0,
        ) {
            BoardRunObservation::Unknown { .. } => return Ok(StartCallResult::Continued),
            BoardRunObservation::Known(board_run) => {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                if self
                    .apply_row_event(ctx, row, ItemEvent::StartAccepted { run: board_run.run })
                    .await?
                {
                    ctx.progress.runs_adopted = ctx.progress.runs_adopted.saturating_add(1);
                    if let Some(report) = self.process_attached_build_run(ctx, row, board).await? {
                        return Ok(StartCallResult::Stopped(report));
                    }
                }
                return Ok(StartCallResult::Continued);
            }
            BoardRunObservation::NotFound => {}
        }

        if let Some(req) = board.find_request(&req_id)
            && req.state == "cancelled"
        {
            if let Some(report) = self.mid_pass_stop(ctx).await? {
                return Ok(StartCallResult::Stopped(report));
            }
            if let Some(code) = req
                .refused
                .as_deref()
                .filter(|c| !is_transient_start_code(c))
            {
                if self
                    .apply_row_event(
                        ctx,
                        row,
                        ItemEvent::StartRefused {
                            code: code.to_string(),
                        },
                    )
                    .await?
                {
                    self.record_failure_with_resume_sync(
                        ctx.project_id,
                        ctx.entry,
                        ctx.loop_state,
                        ctx.limits,
                        counts_as_consecutive_failure(&row.state),
                        ctx.resume,
                    )
                    .await?;
                }
            } else if !is_queued
                || self
                    .apply_row_event(ctx, row, ItemEvent::StartInitiated)
                    .await?
            {
                let event = ItemEvent::RunEnded {
                    outcome: RunEndOutcome::Aborted,
                    code: Some("start_cancelled".to_string()),
                };
                if self.apply_row_event(ctx, row, event).await? {
                    self.record_failure_with_resume_sync(
                        ctx.project_id,
                        ctx.entry,
                        ctx.loop_state,
                        ctx.limits,
                        counts_as_consecutive_failure(&row.state),
                        ctx.resume,
                    )
                    .await?;
                }
            }
            return Ok(StartCallResult::Continued);
        }

        if is_queued && find_planned_spec_request(&row.state, ctx) {
            if let Some(report) = self.mid_pass_stop(ctx).await? {
                return Ok(StartCallResult::Stopped(report));
            }
            let prev_requested_at = row
                .state
                .spec_approval
                .as_ref()
                .and_then(|s| s.requested_at.as_deref());
            let requested_at =
                next_spec_requested_at(ctx.now_rfc3339, prev_requested_at, Some(&row.updated_at));
            if self
                .apply_row_event(ctx, row, ItemEvent::SpecRequested { requested_at })
                .await?
            {
                ctx.progress.spec_requests = ctx.progress.spec_requests.saturating_add(1);
            }
            return Ok(StartCallResult::Continued);
        }

        if !ctx.worker.attached {
            return Ok(StartCallResult::StopStartingMore);
        }

        if start_throttled || board.has_other_queued_request(&origin, &req_id) {
            return Ok(StartCallResult::Continued);
        }
        if board.on_hold || board.capacity.is_some_and(BoardCapacity::is_full) {
            if !is_queued {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                let code = if board.on_hold {
                    "on_hold"
                } else {
                    "at_capacity"
                };
                let _ = self
                    .apply_row_event(
                        ctx,
                        row,
                        ItemEvent::StartDeferred {
                            code: code.to_string(),
                        },
                    )
                    .await?;
            }
            return Ok(StartCallResult::StopStartingMore);
        }

        let Some((planned_origin, planned_req_id, planned_title)) =
            find_planned_start(&row.state, ctx)
        else {
            return Ok(StartCallResult::Continued);
        };
        if !row.state.previous_runs.is_empty() {
            let (budget_hit, stop_report) = self.check_cumulative_item_budget(ctx, row).await?;
            if budget_hit {
                return Ok(match stop_report {
                    Some(report) => StartCallResult::Stopped(report),
                    None => StartCallResult::Continued,
                });
            }
        }
        let Ok(provider) = select_item_worker(&row.state, ctx.project, ctx.settings) else {
            if !is_queued {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                let event = ItemEvent::StartDeferred {
                    code: WORKER_REFUSED_CODE.to_string(),
                };
                let _ = self.apply_row_event(ctx, row, event).await?;
            }
            return Ok(StartCallResult::Continued);
        };
        let protected_paths = match resolve_start_protected_paths(
            Path::new(&ctx.project.path),
            &ctx.project.vision_path,
            ctx.limits,
        ) {
            Ok(paths) => paths,
            Err(err) => {
                record_error(ctx.last_error, err.to_string());
                return Ok(StartCallResult::StopStartingMore);
            }
        };
        let issue_body = match self
            .resolve_issue_body_before_start(ctx, &row.state.issue.repo, row.state.issue.number)
            .await?
        {
            IssueBodyResolution::Ready(body) => body,
            IssueBodyResolution::Closed => {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                if self
                    .apply_row_event(ctx, row, ItemEvent::IssueClosedObserved)
                    .await?
                {
                    ctx.entry.clear_publish_failures(&row.id);
                    ctx.progress.cleanup_events = ctx.progress.cleanup_events.saturating_add(1);
                }
                return Ok(StartCallResult::Continued);
            }
            IssueBodyResolution::StopStartingMore => return Ok(StartCallResult::StopStartingMore),
            IssueBodyResolution::Stopped(report) => return Ok(StartCallResult::Stopped(report)),
        };
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(StartCallResult::Stopped(report));
        }
        if row.state.provider.is_none() {
            let event = ItemEvent::ProviderSelected {
                provider: provider.id().to_string(),
            };
            if !self.apply_row_event(ctx, row, event).await? {
                return Ok(StartCallResult::Continued);
            }
        }
        if is_queued
            && !self
                .apply_row_event(ctx, row, ItemEvent::StartInitiated)
                .await?
        {
            return Ok(StartCallResult::Continued);
        }
        let lessons = {
            let pid = ctx.project_id.to_string();
            match run_db(&self.db, move |db| {
                db.list_factory_lessons_for_brief_if_enabled(
                    &pid,
                    af_desk_db::factory::DEFAULT_FACTORY_LESSONS_IN_BRIEF,
                )
            })
            .await
            {
                Ok(list) => list,
                Err(err) => {
                    record_error(ctx.last_error, format!("factory_lessons: {err}"));
                    Vec::new()
                }
            }
        };
        let spec_feedback = {
            let pid = ctx.project_id.to_string();
            let iid = row.id.clone();
            let history = match run_db(&self.db, move |db| {
                db.list_factory_item_spec_feedback(&pid, &iid)
            })
            .await
            {
                Ok(list) => list,
                Err(err) => {
                    record_error(ctx.last_error, format!("factory_spec_feedback: {err}"));
                    Vec::new()
                }
            };
            combine_spec_feedback(&history).or_else(|| {
                row.state
                    .spec_approval
                    .as_ref()
                    .and_then(|s| s.feedback.as_deref())
                    .and_then(|fb| combine_spec_feedback(&[fb.to_string()]))
            })
        };
        let req = StartRequest {
            request_id: planned_req_id,
            origin: planned_origin,
            title: planned_title,
            issue_body,
            provider: provider.id().to_string(),
            composition: None,
            protected_paths,
            revise_feedback: row.state.revise_feedback.clone(),
            spec_feedback,
            lessons,
        };
        self.invoke_af_start_for_initiated_row(ctx, row, req).await
    }

    async fn resolve_issue_body_before_start(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        issue_repo: &str,
        issue_number: u64,
    ) -> Result<IssueBodyResolution, String> {
        if issue_repo == "local" {
            return Ok(IssueBodyResolution::Ready(None));
        }
        let repo_ref = match ctx.gh_repo {
            GhRepoState::Unconfigured => return Ok(IssueBodyResolution::Ready(None)),
            GhRepoState::Unavailable => return Ok(IssueBodyResolution::StopStartingMore),
            GhRepoState::Ready(repo_ref) => repo_ref,
        };
        if !issue_repo.eq_ignore_ascii_case(&repo_ref.slug()) {
            return Ok(IssueBodyResolution::Ready(None));
        }
        if let Some(snap) = ctx.observed_issues.get(&issue_number) {
            if snap.state == IssueState::Closed {
                return Ok(IssueBodyResolution::Closed);
            }
            return Ok(IssueBodyResolution::Ready(Some(snap.body.clone())));
        }
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(IssueBodyResolution::Stopped(report));
        }
        ctx.progress.gh_calls_attempted = true;
        match self
            .await_cancellable(ctx.entry, self.ports.github.issue(repo_ref, issue_number))
            .await?
        {
            Ok(snap) if snap.state == IssueState::Closed => Ok(IssueBodyResolution::Closed),
            Ok(snap) => Ok(IssueBodyResolution::Ready(Some(snap.body))),
            Err(err @ (PortError::GhUnauthenticated(..) | PortError::GhNotFound)) => {
                self.clear_viewer_login_cache();
                record_error(ctx.last_error, err.to_string());
                Ok(IssueBodyResolution::StopStartingMore)
            }
            Err(PortError::NotFound(_)) => Ok(IssueBodyResolution::Ready(None)),
            Err(err) => {
                record_error(ctx.last_error, err.to_string());
                Ok(IssueBodyResolution::StopStartingMore)
            }
        }
    }

    async fn invoke_af_start_for_initiated_row(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        req: StartRequest,
    ) -> Result<StartCallResult, String> {
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(StartCallResult::Stopped(report));
        }
        if !ctx.is_drain_allowed_item(&row.id)
            || (!ctx.is_draining() && ctx.entry.draining.load(Ordering::Acquire))
        {
            if matches!(row.state.data, StageData::Building { run: None, .. }) {
                let _ = self
                    .apply_row_event(
                        ctx,
                        row,
                        ItemEvent::StartDeferred {
                            code: "busy".to_string(),
                        },
                    )
                    .await?;
            }
            return Ok(StartCallResult::StopStartingMore);
        }
        {
            let stop_host_mode = self.host_mode.current_mode();
            let stop_data_dir = self.data_dir.clone();
            let stop_global_kill = self.global_kill_switch.load(Ordering::Acquire);
            let stop_project_kill = ctx.project.kill_switch;
            let stop_project_id = ctx.project_id.to_string();
            let stop_item_id = row.id.clone();
            let stop_provider = req.provider.clone();
            let stop_repo_path = ctx.project_ref.repo_path.clone();
            let stop_autonomy = crate::policy_shadow::AfStartAutonomy {
                requested: af_protocol::policy::AutonomyLevel::WorkspaceAuto,
                attended: false,
            };
            let (allowed_during_drain, stop_check) = run_db(&self.db, move |db| {
                if !db.can_start_item_during_drain(&stop_project_id, &stop_item_id)? {
                    return Ok((false, None));
                }
                Ok((
                    true,
                    Some(
                        crate::policy_shadow::enforce_af_start_policy(
                            crate::policy_shadow::AfStartPolicyParams {
                                db,
                                data_dir: &stop_data_dir,
                                host_mode: stop_host_mode,
                                scope_paused: stop_global_kill,
                                project_paused: stop_project_kill,
                                explicit_provider: Some(&stop_provider),
                                explicit_model: None,
                                write_target: Some(&stop_repo_path),
                                autonomy: stop_autonomy,
                            },
                        )
                        .map(|outcome| outcome.effective_autonomy),
                    ),
                ))
            })
            .await
            .map_err(|e| e.to_string())?;
            if !allowed_during_drain {
                ctx.entry.draining.store(true, Ordering::Release);
                if matches!(row.state.data, StageData::Building { run: None, .. }) {
                    let _ = self
                        .apply_row_event(
                            ctx,
                            row,
                            ItemEvent::StartDeferred {
                                code: "busy".to_string(),
                            },
                        )
                        .await?;
                }
                return Ok(StartCallResult::StopStartingMore);
            }
            let Some(stop_check) = stop_check else {
                ctx.entry.draining.store(true, Ordering::Release);
                if matches!(row.state.data, StageData::Building { run: None, .. }) {
                    let _ = self
                        .apply_row_event(
                            ctx,
                            row,
                            ItemEvent::StartDeferred {
                                code: "busy".to_string(),
                            },
                        )
                        .await?;
                }
                return Ok(StartCallResult::StopStartingMore);
            };
            let effective_autonomy = match stop_check {
                Ok(level) => level,
                Err(af_protocol::policy::PolicyDenyReason::OwnerAutonomyCapReadOnly) => {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(StartCallResult::Stopped(report));
                    }
                    let reason = af_protocol::policy::PolicyDenyReason::OwnerAutonomyCapReadOnly;
                    *ctx.live_worker_refusal = Some(FactoryWorkerRefusal {
                        provider: Some(req.provider.clone()),
                        code: reason.as_str().to_string(),
                        missing: Some("settings.autonomy.ownerCap".to_string()),
                        message: crate::policy_shadow::stop_deny_message(reason).to_string(),
                    });
                    let event = ItemEvent::StartDeferred {
                        code: WORKER_REFUSED_CODE.to_string(),
                    };
                    let _ = self.apply_row_event(ctx, row, event).await?;
                    return Ok(StartCallResult::Continued);
                }
                Err(reason) => {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(StartCallResult::Stopped(report));
                    }
                    return Err(format!(
                        "{}: {}",
                        reason.as_str(),
                        crate::policy_shadow::stop_deny_message(reason)
                    ));
                }
            };
            let shadow_db = Arc::clone(&self.db);
            let shadow_data_dir = self.data_dir.clone();
            let shadow_host_mode = self.host_mode.current_mode();
            let shadow_global_kill = self.global_kill_switch.load(Ordering::Acquire);
            let shadow_project_kill = ctx.project.kill_switch;
            let shadow_project_id = ctx.project_id.to_string();
            let shadow_item_id = row.id.clone();
            let shadow_provider = req.provider.clone();
            let shadow_repo_path = ctx.project_ref.repo_path.clone();
            crate::policy_shadow::spawn_shadow_task("af_start_factory", move || {
                let _ = crate::policy_shadow::evaluate_af_start_site_shadow(
                    crate::policy_shadow::AfStartShadowParams {
                        db: &shadow_db,
                        data_dir: &shadow_data_dir,
                        host_mode: shadow_host_mode,
                        site: "af_start_factory",
                        ctx: crate::policy_shadow::ShadowContext {
                            bot_id: None,
                            project_id: Some(shadow_project_id),
                            reference_id: Some(shadow_item_id),
                        },
                        scope_paused: shadow_global_kill,
                        project_paused: shadow_project_kill,
                        explicit_provider: Some(&shadow_provider),
                        explicit_model: None,
                        write_target: Some(&shadow_repo_path),
                        autonomy: stop_autonomy,
                        actual: crate::policy_shadow::ActualExecution {
                            will_start: true,
                            deny_reason: None,
                            provider: Some(shadow_provider.clone()),
                            model: None,
                            account: None,
                            autonomy: Some(effective_autonomy),
                            ask: None,
                        },
                    },
                );
            });
        }
        match self
            .await_cancellable(ctx.entry, self.ports.af.start(ctx.project_ref, req))
            .await?
        {
            Ok(StartOutcome::Accepted { run }) => {
                *ctx.board_dirty = true;
                if self
                    .apply_row_event(ctx, row, ItemEvent::StartAccepted { run: run.0 })
                    .await?
                {
                    ctx.progress.builds_started = ctx.progress.builds_started.saturating_add(1);
                }
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                self.notify_attach_start(&ctx.project_ref.repo_path);
                Ok(StartCallResult::Continued)
            }
            Ok(StartOutcome::Transient { code }) => {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                let _ = self
                    .apply_row_event(ctx, row, ItemEvent::StartDeferred { code })
                    .await?;
                Ok(StartCallResult::StopStartingMore)
            }
            Ok(StartOutcome::Refused { code }) => {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(StartCallResult::Stopped(report));
                }
                if self
                    .apply_row_event(ctx, row, ItemEvent::StartRefused { code })
                    .await?
                {
                    self.record_failure_with_resume_sync(
                        ctx.project_id,
                        ctx.entry,
                        ctx.loop_state,
                        ctx.limits,
                        counts_as_consecutive_failure(&row.state),
                        ctx.resume,
                    )
                    .await?;
                }
                Ok(StartCallResult::Continued)
            }
            Err(err) => {
                record_error(ctx.last_error, err.to_string());
                Ok(StartCallResult::StopStartingMore)
            }
        }
    }

    async fn process_queued_slots(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        items: &mut [FactoryItemStateRow],
        board_snapshot: &mut Option<BoardSnapshot>,
        mut start_throttled: bool,
    ) -> Result<Option<PassReport>, String> {
        if ctx.loop_state.effective_pause_reason(ctx.limits).is_some() {
            return Ok(None);
        }
        let core_items: Vec<ItemState> = items.iter().map(|r| r.state.clone()).collect();
        let queued_ids: Vec<String> = sort_queued_items(&core_items)
            .into_iter()
            .filter(|item| ctx.is_drain_allowed_item(&item.id))
            .map(|item| item.id.clone())
            .collect();
        for item_id in queued_ids {
            let Some(idx) = items.iter().position(|r| r.id == item_id) else {
                continue;
            };
            let pr_slot_ok = ctx.loop_state.open_prs < ctx.limits.max_open_prs
                || (items[idx].state.is_revise_queued()
                    && has_own_open_previous_pr(&items[idx].state, ctx.observed_prs));
            let has_slot = !start_throttled
                && ctx.loop_state.active_builds < ctx.limits.max_concurrent_builds
                && pr_slot_ok;
            if board_snapshot.is_none() || (*ctx.board_dirty && has_slot) {
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(Some(report));
                }
                match self
                    .await_cancellable(ctx.entry, self.ports.af.board(ctx.project_ref))
                    .await?
                {
                    Ok(snap) => {
                        *board_snapshot = Some(snap);
                        *ctx.board_dirty = false;
                    }
                    Err(err) => {
                        record_error(ctx.last_error, err.to_string());
                        break;
                    }
                }
            }
            let Some(board) = board_snapshot.as_ref() else {
                if ctx.limits.spec_approval && find_planned_spec_request(&items[idx].state, ctx) {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(Some(report));
                    }
                    let prev_requested_at = items[idx]
                        .state
                        .spec_approval
                        .as_ref()
                        .and_then(|s| s.requested_at.as_deref());
                    let requested_at = next_spec_requested_at(
                        ctx.now_rfc3339,
                        prev_requested_at,
                        Some(&items[idx].updated_at),
                    );
                    if self
                        .apply_row_event(
                            ctx,
                            &mut items[idx],
                            ItemEvent::SpecRequested { requested_at },
                        )
                        .await?
                    {
                        ctx.progress.spec_requests = ctx.progress.spec_requests.saturating_add(1);
                        recompute_loop_counts_with_prs(
                            ctx.loop_state,
                            items,
                            ctx.awaiting_merge_commit,
                            Some(ctx.observed_prs),
                            Some(ctx.closed_prs),
                        );
                    }
                    continue;
                }
                break;
            };
            match self
                .process_unattached_or_queued(ctx, &mut items[idx], board, start_throttled)
                .await?
            {
                StartCallResult::Stopped(report) => return Ok(Some(report)),
                StartCallResult::Continued => {}
                StartCallResult::StopStartingMore => start_throttled = true,
            }
            recompute_loop_counts_with_prs(
                ctx.loop_state,
                items,
                ctx.awaiting_merge_commit,
                Some(ctx.observed_prs),
                Some(ctx.closed_prs),
            );
        }
        Ok(None)
    }

    async fn check_mid_pass_or_stop(
        &self,
        mut args: MidPassStopArgs<'_>,
    ) -> Result<Option<PassReport>, String> {
        match self
            .recheck_mid_pass_gate(args.project_id, args.entry)
            .await?
        {
            MidPassGate::Continue => Ok(None),
            MidPassGate::ProjectRemoved => Err("project_not_found".to_string()),
            MidPassGate::Stopped(stop_reason) => {
                self.sync_resume_from_db(args.project_id, args.entry, args.loop_state, args.resume)
                    .await?;
                if matches!(
                    stop_reason,
                    StopReason::GlobalKillSwitch | StopReason::ProjectKillSwitch
                ) {
                    let pid = args.project_id.to_string();
                    let (project, mut items) = run_db(&self.db, move |db| {
                        let project = Registry::project(db, &pid)?;
                        let items = db.list_factory_item_states(&pid)?;
                        Ok((project, items))
                    })
                    .await
                    .map_err(|err| err.to_string())?;
                    if items.iter().any(|r| r.state.is_unpublished_build()) {
                        let now = self.ports.clock.now();
                        let limits = parse_factory_limits(project.factory_limits.as_ref());
                        let mut abort_loop_state = args.loop_state.clone();
                        abort_loop_state.global_kill_switch =
                            stop_reason == StopReason::GlobalKillSwitch;
                        abort_loop_state.project_kill_switch =
                            stop_reason == StopReason::ProjectKillSwitch;
                        recompute_loop_counts(&mut abort_loop_state, &items, &HashSet::new());
                        let project_ref = ProjectRef::new(&project.id, &project.path);
                        let empty_issues = BTreeMap::new();
                        let empty_prs = BTreeMap::new();
                        let empty_closed = HashSet::new();
                        let no_merge_wait = HashSet::new();
                        let mut err_slot = None;
                        let mut dirty = false;
                        let mut abort_resume = *args.resume;
                        let mut abort_refusal = None;
                        let mut abort_ctx = PassWorkCtx {
                            project_id: args.project_id,
                            project: &project,
                            settings: &Value::Null,
                            project_ref: &project_ref,
                            entry: args.entry,
                            worker: args.worker,
                            limits: &limits,
                            now,
                            now_rfc3339: args.now_rfc3339,
                            gh_repo: GhRepoState::Unconfigured,
                            observed_issues: &empty_issues,
                            observed_prs: &empty_prs,
                            closed_prs: &empty_closed,
                            awaiting_merge_commit: &no_merge_wait,
                            loop_state: &mut abort_loop_state,
                            progress: &mut args.progress,
                            last_error: &mut err_slot,
                            board_dirty: &mut dirty,
                            resume: &mut abort_resume,
                            live_worker_refusal: &mut abort_refusal,
                            drain_item_ids: None,
                        };
                        self.abort_unpublished_builds_under_kill_switch(&mut abort_ctx, &mut items)
                            .await?;
                        args.loop_state.active_builds = abort_loop_state.active_builds;
                        args.loop_state.open_prs = abort_loop_state.open_prs;
                    }
                }
                normalize_sticky_pause(args.loop_state, args.limits);
                let mut next_loop = Map::new();
                next_loop.insert(
                    "reason".to_string(),
                    Value::String(stop_reason_wire(stop_reason).to_string()),
                );
                next_loop.insert(
                    "lastPassAt".to_string(),
                    Value::String(args.now_rfc3339.to_string()),
                );
                write_safety_loop_fields(&mut next_loop, args.loop_state);
                let mut resumed_loop_state = args.loop_state.apply_resume();
                normalize_sticky_pause(&mut resumed_loop_state, args.limits);
                let mut resumed_loop = Map::new();
                resumed_loop.insert(
                    "reason".to_string(),
                    Value::String(stop_reason_wire(stop_reason).to_string()),
                );
                resumed_loop.insert(
                    "lastPassAt".to_string(),
                    Value::String(args.now_rfc3339.to_string()),
                );
                write_safety_loop_fields(&mut resumed_loop, &resumed_loop_state);
                if clears_drain_on_stop(stop_reason) {
                    args.entry.draining.store(false, Ordering::Release);
                    *args
                        .entry
                        .drain_deadline
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = None;
                    next_loop.insert("drain".to_string(), Value::Null);
                    resumed_loop.insert("drain".to_string(), Value::Null);
                }
                let worker_fields = self
                    .retire_worker_state(args.project_id, stop_reason, &mut args.progress)
                    .await?;
                next_loop.extend(worker_fields.clone());
                resumed_loop.extend(worker_fields);
                self.persist_loop_summary_checked(
                    args.project_id,
                    args.resume.seq,
                    loop_phase_wire(LoopPhase::Stopped),
                    Value::Object(next_loop),
                    LoopPhase::Stopped,
                    Value::Object(resumed_loop),
                )
                .await?;
                Ok(Some(args.progress.into_report(
                    args.project_id,
                    LoopPhase::Stopped,
                    Some(stop_reason),
                    args.worker.clone(),
                )))
            }
        }
    }

    async fn finish_gh_unauthenticated(
        &self,
        mut ctx: GhUnauthContext<'_>,
        err_msg: String,
    ) -> Result<PassReport, String> {
        self.clear_viewer_login_cache();
        let worker = FactoryWorkerStatus::gh_unauthenticated();
        if let Some(report) = self
            .check_mid_pass_or_stop(MidPassStopArgs {
                project_id: ctx.project_id,
                entry: ctx.entry,
                worker: &worker,
                limits: ctx.limits,
                now_rfc3339: ctx.now_rfc3339,
                progress: ctx.progress,
                loop_state: ctx.loop_state,
                resume: ctx.resume,
            })
            .await?
        {
            return Ok(report);
        }
        self.sync_resume_from_db(ctx.project_id, ctx.entry, ctx.loop_state, ctx.resume)
            .await?;
        let core_items: Vec<ItemState> = ctx.items.iter().map(|r| r.state.clone()).collect();
        let notice_lock = self.notice_lock(ctx.project_id);
        let _notice_guard = notice_lock.lock().await;
        let pid = ctx.project_id.to_string();
        let latest_project = run_db(&self.db, move |db| db.get_project(&pid))
            .await
            .map_err(|err| err.to_string())?;
        if !parse_autonomy_mode(&latest_project.autonomy_mode).is_autonomous_factory() {
            return Ok(ctx.progress.into_report(
                ctx.project_id,
                LoopPhase::Stopped,
                Some(StopReason::ManualOrAssisted),
                worker,
            ));
        }
        let mut worker_fields = Map::new();
        if persisted_worker_refusal(ctx.existing_loop_obj).is_some() {
            let refusal =
                waiting_worker_refusal(&core_items, &latest_project, ctx.settings, ctx.limits);
            let desired = refusal
                .iter()
                .map(|refusal| worker_refusal_notice(&latest_project, refusal))
                .collect();
            let unobserved: HashSet<String> = ctx
                .items
                .iter()
                .filter(|row| row.state.provider.is_none() && row.state.live_build_run().is_some())
                .map(|row| unrecorded_notice_key(&row.id))
                .collect();
            let notices = self
                .reconcile_worker_notices(
                    ctx.project_id,
                    desired,
                    &unobserved,
                    &mut ctx.progress,
                    &mut None,
                )
                .await?;
            worker_fields.insert("workerRefusal".to_string(), json!(refusal));
            worker_fields.insert("workerNotices".to_string(), notices);
        }
        normalize_sticky_pause(ctx.loop_state, ctx.limits);
        let phase = ctx.loop_state.compute_phase(&core_items, ctx.limits);
        let mut next_loop = Map::new();
        write_common_loop_fields(
            &mut next_loop,
            LoopSummaryPatch {
                mode: ctx.mode,
                loop_state: ctx.loop_state,
                worker: &worker,
                reason: Some(FACTORY_WORKER_GH_UNAUTHENTICATED_REASON),
                last_pass_at: ctx.now_rfc3339,
                last_intake_at: ctx.last_intake_at,
                last_issue_sync_at: ctx.last_issue_sync_at,
                factory_enabled_at: ctx.factory_enabled_at,
            },
        );
        next_loop.insert("lastError".to_string(), Value::String(err_msg.clone()));
        next_loop.extend(worker_fields.clone());

        let mut resumed_loop_state = ctx.loop_state.apply_resume();
        normalize_sticky_pause(&mut resumed_loop_state, ctx.limits);
        let resumed_phase = resumed_loop_state.compute_phase(&core_items, ctx.limits);
        let mut resumed_loop = Map::new();
        write_common_loop_fields(
            &mut resumed_loop,
            LoopSummaryPatch {
                mode: ctx.mode,
                loop_state: &resumed_loop_state,
                worker: &worker,
                reason: Some(FACTORY_WORKER_GH_UNAUTHENTICATED_REASON),
                last_pass_at: ctx.now_rfc3339,
                last_intake_at: ctx.last_intake_at,
                last_issue_sync_at: ctx.last_issue_sync_at,
                factory_enabled_at: ctx.factory_enabled_at,
            },
        );
        resumed_loop.insert("lastError".to_string(), Value::String(err_msg));
        resumed_loop.extend(worker_fields);

        let summary_state = if ctx.entry.draining.load(Ordering::Acquire)
            && !matches!(phase, LoopPhase::Stopped | LoopPhase::Paused)
        {
            "draining"
        } else {
            loop_phase_wire(phase)
        };
        let persisted = self
            .persist_loop_summary_checked(
                ctx.project_id,
                ctx.resume.seq,
                summary_state,
                Value::Object(next_loop),
                resumed_phase,
                Value::Object(resumed_loop),
            )
            .await?;
        let persisted_state = persisted.get("state").and_then(Value::as_str);
        let final_draining = persisted_state == Some("draining");
        let final_phase = persisted_state
            .and_then(parse_loop_phase_wire)
            .unwrap_or(phase);
        self.set_worker_status(ctx.entry, &worker);
        Ok(ctx
            .progress
            .into_report(ctx.project_id, final_phase, None, worker)
            .with_draining(final_draining))
    }

    async fn apply_event_or_skip(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        event: ItemEvent,
        at: &str,
    ) -> Result<Option<FactoryItemStateRow>, String> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        let ts = at.to_string();
        let res = run_db(&self.db, move |db| {
            db.apply_item_event(&pid, &iid, expected_rev, &event, &ts)
        })
        .await;
        post_merge_watch::skip_stale(res)
    }

    async fn sync_resume_from_db(
        &self,
        project_id: &str,
        entry: &ProjectWorkerHandle,
        loop_state: &mut LoopState,
        resume: &mut ResumeCursor,
    ) -> Result<(), String> {
        let cur_epoch = entry.resume_epoch.load(Ordering::Acquire);
        let pid = project_id.to_string();
        let row = run_db(&self.db, move |db| db.get_factory_loop_row(&pid))
            .await
            .map_err(|err| err.to_string())?;
        let db_seq = row
            .as_ref()
            .and_then(|r| r.loop_data.as_object())
            .and_then(|m| m.get("resumeSeq"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        resume.epoch = cur_epoch;
        if db_seq > resume.seq {
            *loop_state = loop_state.apply_resume();
            resume.seq = db_seq;
        }
        Ok(())
    }

    async fn sync_resume_if_epoch_changed(
        &self,
        project_id: &str,
        entry: &ProjectWorkerHandle,
        loop_state: &mut LoopState,
        resume: &mut ResumeCursor,
    ) -> Result<(), String> {
        if entry.resume_epoch.load(Ordering::Acquire) != resume.epoch {
            self.sync_resume_from_db(project_id, entry, loop_state, resume)
                .await?;
        }
        Ok(())
    }

    async fn record_failure_with_resume_sync(
        &self,
        project_id: &str,
        entry: &ProjectWorkerHandle,
        loop_state: &mut LoopState,
        limits: &FactoryLimits,
        counts_as_failure: bool,
        resume: &mut ResumeCursor,
    ) -> Result<(), String> {
        if !counts_as_failure {
            return Ok(());
        }
        self.sync_resume_if_epoch_changed(project_id, entry, loop_state, resume)
            .await?;
        *loop_state = loop_state.record_failure_outcome(true, limits);
        Ok(())
    }

    async fn record_success_with_resume_sync(
        &self,
        project_id: &str,
        entry: &ProjectWorkerHandle,
        loop_state: &mut LoopState,
        limits: &FactoryLimits,
        resume: &mut ResumeCursor,
    ) -> Result<(), String> {
        self.sync_resume_if_epoch_changed(project_id, entry, loop_state, resume)
            .await?;
        if can_reset_failure_streak(loop_state, limits) {
            *loop_state = loop_state.record_success_outcome();
        }
        Ok(())
    }

    async fn persist_loop_summary_checked(
        &self,
        project_id: &str,
        expected_resume_seq: u64,
        state_str: &str,
        loop_obj: Value,
        resumed_phase: LoopPhase,
        resumed_loop_obj: Value,
    ) -> Result<Value, String> {
        let pid = project_id.to_string();
        let state_str = state_str.to_string();
        let resumed_state_str = loop_phase_wire(resumed_phase).to_string();
        let persisted = run_db(&self.db, move |db| {
            db.merge_factory_loop_state_checking_resume(
                &pid,
                expected_resume_seq,
                &state_str,
                &loop_obj,
                &resumed_state_str,
                &resumed_loop_obj,
            )
        })
        .await
        .map_err(|err| err.to_string())?;
        sync_db_events_and_notify(&self.db, &self.realtime).await;
        Ok(persisted)
    }
}

fn detect_open_pr_head_drift(
    observed_prs: &BTreeMap<u64, PrSnapshot>,
    pr_number: u64,
    current_head: &str,
) -> Option<String> {
    let pr_snap = observed_prs.get(&pr_number)?;
    if pr_snap.state != PrState::Open {
        return None;
    }
    let trimmed = pr_snap.head_sha.trim();
    if trimmed.is_empty() || trimmed == current_head {
        return None;
    }
    Some(trimmed.to_string())
}

async fn summarize_factory_notice_detail(
    settings: &Value,
    notice_id: &str,
    detail_text: &str,
    executor: Option<&Arc<dyn crate::utility_model::UtilityModelExecutor>>,
) -> String {
    if let Some(summary) = crate::utility_model::resolve_notice_summary_with_executor(
        settings,
        notice_id,
        detail_text,
        Some(crate::utility_model::global_notice_dedup()),
        executor,
    )
    .await
        && !detail_text.starts_with(summary.trim())
    {
        return format!("{summary}\n\n{detail_text}");
    }
    detail_text.to_string()
}

fn build_inbox_notice(
    project_id: &str,
    item: &ItemState,
    item_id: &str,
    kind: InboxKind,
    priority: InboxPriority,
) -> InboxNotice {
    let pr = item
        .attached_pr()
        .map(|pr| (pr.number, pr.url.as_str(), "open"))
        .or(item
            .post_merge
            .as_ref()
            .and_then(post_merge_watch::notice_pr))
        .map(|(number, url, state)| InboxPrRef {
            number,
            url: url.to_string(),
            state: state.to_string(),
            title: Some(format!("#{} {}", item.issue.number, item.issue.title)),
        });
    let pr_detail = item
        .attached_pr()
        .map(|pr| format!("PR #{}: {} ({})", pr.number, pr.url, pr.head_sha));
    let held_gates = match &item.data {
        StageData::Held { previous, .. } => match previous.as_ref() {
            HeldPreviousStage::Verifying { gates, .. } => gates.as_ref(),
            _ => None,
        },
        _ => None,
    };
    let failed_watch = item
        .post_merge
        .as_ref()
        .filter(|_| item.has_failed_after_merge());
    let (title, detail) = match kind {
        InboxKind::ReadyToMerge => match failed_watch {
            Some(record) => {
                let (title, detail) = post_merge_watch::post_merge_notice_text(item, record);
                (title, Some(detail))
            }
            None => (
                format!("병합 대기: #{} {}", item.issue.number, item.issue.title),
                pr_detail,
            ),
        },
        InboxKind::Held { reason } => {
            let reason_label = match reason {
                HeldReason::ProtectedPath => "보호 경로 수정",
                HeldReason::TooLarge => "변경량 초과",
                HeldReason::DiffIncomplete => "diff 검증 불가",
                HeldReason::CommentPolicy => "주석 금지 위반",
                HeldReason::CiRed => "CI 실패",
                HeldReason::ItemBudget => "예산 한도",
                HeldReason::NeedsHuman => "사람 응답 대기",
                HeldReason::PublishFailed => "PR 생성 실패",
                HeldReason::IssueClosed => "이슈 닫힘",
            };
            let title = format!(
                "확인 필요 ({reason_label}): #{} {}",
                item.issue.number, item.issue.title
            );
            let reason_detail = match reason {
                HeldReason::ProtectedPath => held_gates
                    .filter(|g| !g.protected_paths.is_empty())
                    .map(|g| format!("보호 경로: {}", g.protected_paths.join(", "))),
                HeldReason::TooLarge => held_gates.map(|g| {
                    format!(
                        "변경량: {}줄 / {}파일",
                        g.reviewable_lines, g.reviewable_files
                    )
                }),
                HeldReason::DiffIncomplete => Some(
                    "로컬 저장소에서 PR head 커밋 또는 diff를 검증할 수 없습니다 (로컬 커밋 누락 또는 diff 잘림). 로컬 원격(fetch) 및 PR 상태를 확인한 뒤 재시도하세요."
                        .to_string(),
                ),
                HeldReason::CommentPolicy => Some(
                    held_gates
                        .map(|g| {
                            let summary = if g.comment_policy_summary.is_empty() {
                                String::new()
                            } else {
                                let shown = g.comment_policy_summary.join(", ");
                                let extra = g
                                    .comment_policy_violations
                                    .saturating_sub(g.comment_policy_summary.len() as u32);
                                if extra > 0 {
                                    format!(" ({shown} 외 {extra}건)")
                                } else {
                                    format!(" ({shown})")
                                }
                            };
                            format!(
                                "주석 금지 위반 {}건{}: PR diff에서 금지된 주석을 제거하고 커밋을 갱신하세요.",
                                g.comment_policy_violations, summary
                            )
                        })
                        .unwrap_or_else(|| {
                            "주석 금지 위반이 감지되었습니다. PR diff에서 금지된 주석을 제거하고 커밋을 갱신하세요."
                                .to_string()
                        }),
                ),
                HeldReason::CiRed => Some("PR CI 체크가 실패했습니다".to_string()),
                HeldReason::ItemBudget => Some("이슈 단위 예산 상한에 도달했습니다".to_string()),
                HeldReason::NeedsHuman => {
                    let from_review = matches!(
                        &item.data,
                        StageData::Held { previous, .. }
                            if matches!(
                                previous.as_ref(),
                                HeldPreviousStage::Verifying { .. }
                                    | HeldPreviousStage::Ready { .. }
                            )
                    );
                    if from_review && item.fix_attempts > 0 {
                        Some(format!(
                            "자동 수정 {}회 후에도 리뷰가 수렴하지 않아 사람 확인이 필요합니다",
                            item.fix_attempts
                        ))
                    } else if from_review {
                        Some("리뷰에서 사람 확인이 필요합니다".to_string())
                    } else {
                        Some("작업 에이전트가 사람 응답을 기다립니다".to_string())
                    }
                }
                HeldReason::PublishFailed => Some("PR 게시에 실패했습니다".to_string()),
                HeldReason::IssueClosed => Some("원본 이슈가 닫혔습니다".to_string()),
            };
            let detail = match (reason_detail, pr_detail) {
                (Some(r), Some(p)) => Some(format!("{r}\n{p}")),
                (Some(r), None) => Some(r),
                (None, Some(p)) => Some(p),
                (None, None) => None,
            };
            (title, detail)
        }
        InboxKind::LoopPaused { reason } => match item.post_merge.as_ref() {
            Some(record) if reason == PauseReason::Regression => {
                let (title, detail) = post_merge_watch::post_merge_notice_text(item, record);
                (title, Some(detail))
            }
            _ => {
                let label = match reason {
                    PauseReason::DailyBudget => "하루 예산을 다 썼어요",
                    PauseReason::DailyBudgetRequired => "하루 예산이 없어요",
                    PauseReason::Failures => "연속으로 실패했어요",
                    PauseReason::Regression => "병합 뒤 문제가 생겼어요",
                };
                (
                    format!("공장이 멈췄어요: {label}"),
                    Some(format!("이슈 #{}", item.issue.number)),
                )
            }
        },
        InboxKind::WorkerNotice => (
            format!("작업자 확인: #{} {}", item.issue.number, item.issue.title),
            None,
        ),
        InboxKind::SpecApproval => {
            let title = format!(
                "계획 승인 필요: #{} {}",
                item.issue.number, item.issue.title
            );
            let detail = match item.spec_approval.as_ref() {
                Some(spec) if spec.rounds > 0 => format!(
                    "{}\n\n구현을 시작하기 전에 작업 계획을 검토하고 승인하거나 수정 요청을 보내세요.",
                    spec_revision_marker(spec)
                ),
                _ => "구현을 시작하기 전에 작업 계획을 검토하고 승인하거나 수정 요청을 보내세요."
                    .to_string(),
            };
            (title, Some(detail))
        }
    };
    InboxNotice {
        project_id: project_id.to_string(),
        item_id: item_id.to_string(),
        kind,
        priority,
        title,
        detail,
        pr,
    }
}

async fn evaluate_diff_comment_policy(diff_text: String) -> Result<(u32, Vec<String>), String> {
    tokio::task::spawn_blocking(move || {
        let outcome = lint_comments_in_diff_with_files(&diff_text, &BTreeMap::new());
        let count = u32::try_from(outcome.findings.len()).unwrap_or(u32::MAX);
        let summary = outcome
            .findings
            .into_iter()
            .take(MAX_GATE_COMMENT_POLICY_SUMMARY)
            .map(|finding| {
                format!(
                    "{}:{} ({})",
                    finding.path,
                    finding.line,
                    finding.kind.as_str()
                )
            })
            .collect();
        (count, summary)
    })
    .await
    .map_err(|err| format!("comment policy lint failed: {err}"))
}

fn fail_closed_missing_diff_gate_report(head_sha: String) -> GateReport {
    GateReport {
        passed: false,
        head_sha,
        reviewable_lines: 0,
        reviewable_files: 0,
        protected_paths: Vec::new(),
        diff_integrity: DiffIntegrity::Truncated,
        failure_reason: Some(HeldReason::DiffIncomplete),
        comment_policy_violations: 0,
        comment_policy_summary: Vec::new(),
    }
}

fn fail_closed_vision_gate_report(configured_vision_path: &str, head_sha: String) -> GateReport {
    let marker = configured_vision_path.trim();
    let vision_marker = if marker.is_empty() {
        DEFAULT_VISION_REL_PATH.to_string()
    } else {
        marker.to_string()
    };
    GateReport {
        passed: false,
        head_sha,
        reviewable_lines: 0,
        reviewable_files: 0,
        protected_paths: vec![vision_marker],
        diff_integrity: DiffIntegrity::Complete,
        failure_reason: Some(HeldReason::ProtectedPath),
        comment_policy_violations: 0,
        comment_policy_summary: Vec::new(),
    }
}

pub fn classify_by_keywords(title: &str) -> WorkType {
    let lower = title.to_ascii_lowercase();
    if lower.contains("security") || lower.contains("cve") || lower.contains("vulnerability") {
        return WorkType::Security;
    }
    if lower.contains("bug")
        || lower.contains("fix")
        || lower.contains("crash")
        || lower.contains("regression")
    {
        return WorkType::Bug;
    }
    if lower.contains("doc") || lower.contains("readme") {
        return WorkType::Docs;
    }
    if lower.contains("refactor") || lower.contains("cleanup") {
        return WorkType::Refactor;
    }
    if lower.contains("feat") || lower.contains("add ") || lower.contains("support ") {
        return WorkType::Feature;
    }
    WorkType::Chore
}

#[cfg(test)]
use crate::github_remote::parse_github_origin_from_git_config;
pub use crate::github_remote::parse_github_remote_url;
pub use crate::github_remote::resolve_project_repo;

pub(crate) fn parse_autonomy_mode(raw: &str) -> AutonomyMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "manual" => AutonomyMode::Manual,
        "software_factory" | "autopilot" => AutonomyMode::SoftwareFactory,
        "dark_factory" => AutonomyMode::DarkFactory,
        _ => AutonomyMode::Assisted,
    }
}

pub(crate) fn parse_factory_limits(raw: Option<&Value>) -> FactoryLimits {
    let mut parsed = raw
        .and_then(|val| serde_json::from_value::<FactoryLimits>(val.clone()).ok())
        .unwrap_or_default();
    parsed.max_fix_attempts = parsed.max_fix_attempts.min(MAX_FACTORY_FIX_ATTEMPTS);
    parsed
}

fn is_active_tracked_item(state: &ItemState) -> bool {
    !state.is_terminal() && state.stage() != ItemStage::Ignored
}

fn sticky_pause_reason(reason: Option<PauseReason>) -> Option<PauseReason> {
    match reason {
        Some(r @ (PauseReason::DailyBudget | PauseReason::Failures | PauseReason::Regression)) => {
            Some(r)
        }
        Some(PauseReason::DailyBudgetRequired) | None => None,
    }
}

fn parse_pause_reason(raw: Option<&str>) -> Option<PauseReason> {
    match raw?.trim() {
        "daily_budget" => Some(PauseReason::DailyBudget),
        "daily_budget_required" => Some(PauseReason::DailyBudgetRequired),
        "failures" => Some(PauseReason::Failures),
        "regression" => Some(PauseReason::Regression),
        _ => None,
    }
}

fn pause_reason_wire(reason: PauseReason) -> &'static str {
    match reason {
        PauseReason::DailyBudget => "daily_budget",
        PauseReason::DailyBudgetRequired => "daily_budget_required",
        PauseReason::Failures => "failures",
        PauseReason::Regression => "regression",
    }
}

fn stop_reason_wire(reason: StopReason) -> &'static str {
    match reason {
        StopReason::GlobalKillSwitch => "global_kill_switch",
        StopReason::ProjectKillSwitch => "project_kill_switch",
        StopReason::BootHold => "boot_hold",
        StopReason::Estop => "estop",
        StopReason::Disabled => "disabled",
        StopReason::ManualOrAssisted => "manual_or_assisted",
    }
}

fn loop_phase_wire(phase: LoopPhase) -> &'static str {
    match phase {
        LoopPhase::Stopped => "stopped",
        LoopPhase::Paused => "paused",
        LoopPhase::Verifying => "verifying",
        LoopPhase::Building => "building",
        LoopPhase::Idle => "idle",
    }
}

fn parse_loop_phase_wire(raw: &str) -> Option<LoopPhase> {
    match raw.trim() {
        "stopped" => Some(LoopPhase::Stopped),
        "paused" => Some(LoopPhase::Paused),
        "verifying" => Some(LoopPhase::Verifying),
        "building" => Some(LoopPhase::Building),
        "idle" => Some(LoopPhase::Idle),
        _ => None,
    }
}

fn autonomy_mode_wire(mode: AutonomyMode) -> &'static str {
    match mode {
        AutonomyMode::Manual => "manual",
        AutonomyMode::Assisted => "assisted",
        AutonomyMode::SoftwareFactory => "software_factory",
        AutonomyMode::DarkFactory => "dark_factory",
    }
}

fn existing_worker_status(loop_obj: &Map<String, Value>) -> Option<FactoryWorkerStatus> {
    let worker = loop_obj.get("worker")?;
    serde_json::from_value::<FactoryWorkerStatus>(worker.clone()).ok()
}

fn parse_optional_timestamp(val: Option<&Value>) -> Option<Timestamp> {
    let v = val?;
    if let Some(ts) = v.as_i64() {
        return Some(ts);
    }
    if let Some(s) = v.as_str() {
        return DateTime::parse_from_rfc3339(s.trim())
            .ok()
            .map(|dt| dt.timestamp());
    }
    None
}

fn format_timestamp_rfc3339(ts: Timestamp) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn spec_revision_marker(spec: &af_factory_core::SpecApprovalRecord) -> String {
    match spec
        .feedback
        .as_deref()
        .map(af_redact::redact_sensitive_text_untruncated)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(fb) => format!("수정 요청 {}차 반영 대기: {fb}", spec.rounds),
        None => format!("수정 요청 {}차 반영 대기.", spec.rounds),
    }
}

fn spec_inbox_needs_refresh(
    current_body: Option<&str>,
    spec: &af_factory_core::SpecApprovalRecord,
) -> bool {
    let marker = spec_revision_marker(spec);
    current_body.is_none_or(|body| !body.contains(&marker))
}

fn combine_spec_feedback(entries: &[String]) -> Option<String> {
    let mut cleaned: Vec<String> = Vec::new();
    for entry in entries {
        let redacted = af_redact::redact_sensitive_text_untruncated(entry.trim());
        let trimmed = redacted.trim();
        if !trimmed.is_empty() {
            cleaned.push(trimmed.to_string());
        }
    }
    match cleaned.as_slice() {
        [] => None,
        [single] => Some(single.clone()),
        many => Some(
            many.iter()
                .enumerate()
                .map(|(idx, text)| format!("{}. {text}", idx + 1))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

fn next_spec_requested_at(
    now_rfc3339: &str,
    prev_requested_at: Option<&str>,
    prev_updated_at: Option<&str>,
) -> String {
    let floor_dt = [prev_requested_at, prev_updated_at]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|s| DateTime::parse_from_rfc3339(s).ok())
        .max();
    let Some(prev_dt) = floor_dt else {
        return now_rfc3339.to_string();
    };
    let Some(now_dt) = DateTime::parse_from_rfc3339(now_rfc3339.trim()).ok() else {
        return (prev_dt + chrono::Duration::seconds(1))
            .to_utc()
            .to_rfc3339_opts(SecondsFormat::Secs, true);
    };
    if prev_dt.timestamp_millis() >= now_dt.timestamp_millis() {
        return (prev_dt + chrono::Duration::seconds(1))
            .to_utc()
            .to_rfc3339_opts(SecondsFormat::Secs, true);
    }
    now_rfc3339.to_string()
}

fn has_own_open_previous_pr(state: &ItemState, observed_prs: &BTreeMap<u64, PrSnapshot>) -> bool {
    state.previous_prs.iter().any(|prev| {
        matches!(
            observed_prs.get(&prev.number).map(|snap| snap.state),
            Some(PrState::Open)
        )
    })
}

fn find_planned_spec_request(state: &ItemState, ctx: &PassWorkCtx<'_>) -> bool {
    let obs = Observations {
        now: ctx.now,
        board_run: None,
        own_open_previous_pr: has_own_open_previous_pr(state, ctx.observed_prs),
        ..Observations::default()
    };
    plan_factory_effects(state, ctx.loop_state, ctx.limits, &obs)
        .into_iter()
        .any(|eff| matches!(eff, Effect::RequestSpec { .. }))
}

fn find_planned_start(
    state: &ItemState,
    ctx: &PassWorkCtx<'_>,
) -> Option<(String, String, String)> {
    let obs = Observations {
        now: ctx.now,
        board_run: None,
        own_open_previous_pr: has_own_open_previous_pr(state, ctx.observed_prs),
        ..Observations::default()
    };
    plan_factory_effects(state, ctx.loop_state, ctx.limits, &obs)
        .into_iter()
        .find_map(|eff| match eff {
            Effect::AfStart {
                origin,
                request_id,
                title,
                ..
            } => Some((origin, request_id, title)),
            _ => None,
        })
}

fn aborted_outcome_for_run(board: &BoardSnapshot, run_id: &RunId) -> RunEndOutcome {
    board
        .find_run(Some(run_id), None, None)
        .filter(|entry| entry.card_state.eq_ignore_ascii_case("failed"))
        .map_or(RunEndOutcome::Aborted, |_| RunEndOutcome::Failed)
}

fn observe_board_for_unattached(
    board: &BoardSnapshot,
    origin: &str,
    request_id: Option<&str>,
    allow_done_origin: bool,
) -> BoardRunObservation {
    if let Some(req_id) = request_id {
        let by_req = board.observe_run(None, None, Some(req_id));
        if !matches!(by_req, BoardRunObservation::NotFound) {
            return by_req;
        }
    }
    let by_unfinished = board.observe_unfinished_by_origin(origin);
    if !matches!(by_unfinished, BoardRunObservation::NotFound) {
        return by_unfinished;
    }
    if allow_done_origin {
        return board.observe_done_by_origin(origin);
    }
    BoardRunObservation::NotFound
}

fn select_item_worker(
    item: &ItemState,
    project: &ProjectRecord,
    settings: &Value,
) -> Result<SupportedProvider, FactoryWorkerRefusal> {
    if crate::policy_shadow::read_owner_cap_level(settings)
        == af_protocol::policy::AutonomyLevel::ReadOnly
    {
        let reason = af_protocol::policy::PolicyDenyReason::OwnerAutonomyCapReadOnly;
        return Err(FactoryWorkerRefusal {
            provider: item
                .provider
                .clone()
                .or_else(|| project.default_provider.clone()),
            code: reason.as_str().to_string(),
            missing: Some("settings.autonomy.ownerCap".to_string()),
            message: crate::policy_shadow::stop_deny_message(reason).to_string(),
        });
    }
    select_coding_worker(
        item.provider.as_deref(),
        project.default_provider.as_deref(),
        settings,
    )
}

fn waiting_worker_refusal(
    items: &[ItemState],
    project: &ProjectRecord,
    settings: &Value,
    limits: &FactoryLimits,
) -> Option<FactoryWorkerRefusal> {
    items
        .iter()
        .filter(|item| match item.data {
            StageData::Queued {
                resume_required: false,
                ..
            } => !limits.spec_approval || item.is_spec_approved(),
            StageData::Building { run: None, .. } => !item.is_spec_blocking_build(),
            _ => false,
        })
        .find_map(|item| select_item_worker(item, project, settings).err())
}

fn worker_refusal_notice(project: &ProjectRecord, refusal: &FactoryWorkerRefusal) -> WorkerNotice {
    let provider = refusal.provider.as_deref().unwrap_or_default();
    WorkerNotice {
        key: format!("worker:{provider}:{}", refusal.code),
        state: refusal.code.clone(),
        title: format!("{}: {}", project.name, refusal.message),
        detail: "공장이 새 작업을 시작하지 않아요. 기다리는 작업은 대기열에 그대로 있어요."
            .to_string(),
    }
}

fn persisted_worker_refusal(loop_obj: &Map<String, Value>) -> Option<FactoryWorkerRefusal> {
    serde_json::from_value(loop_obj.get("workerRefusal")?.clone()).ok()
}

fn unrecorded_notice_key(item_id: &str) -> String {
    format!("unrecorded:{item_id}")
}

fn board_run_of<'a>(board: &'a BoardSnapshot, item: &ItemState) -> Option<&'a BoardRunEntry> {
    let live = item.live_build_run().map(RunId::new);
    board.find_run(live.as_ref(), None, item.last_request_id.as_deref())
}

fn recompute_loop_counts(
    loop_state: &mut LoopState,
    items: &[FactoryItemStateRow],
    awaiting_merge_commit: &HashSet<String>,
) {
    recompute_loop_counts_with_prs(loop_state, items, awaiting_merge_commit, None, None);
}

fn recompute_loop_counts_with_prs(
    loop_state: &mut LoopState,
    items: &[FactoryItemStateRow],
    awaiting_merge_commit: &HashSet<String>,
    observed_prs: Option<&BTreeMap<u64, PrSnapshot>>,
    closed_prs: Option<&HashSet<u64>>,
) {
    let mut core_items: Vec<ItemState> = items.iter().map(|r| r.state.clone()).collect();
    loop_state.active_builds = count_active_builds(&core_items);
    core_items.retain(|item| !awaiting_merge_commit.contains(&item.id));
    loop_state.open_prs = count_open_prs(&core_items, observed_prs, closed_prs);
}

fn count_active_builds(items: &[ItemState]) -> u32 {
    let count = items
        .iter()
        .filter(|item| matches!(item.stage(), ItemStage::Building))
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn count_open_prs(
    items: &[ItemState],
    observed_prs: Option<&BTreeMap<u64, PrSnapshot>>,
    closed_prs: Option<&HashSet<u64>>,
) -> u32 {
    let mut seen_prs = HashSet::new();
    let mut unnumbered = 0usize;
    for item in items {
        if !item.is_terminal() && matches!(item.stage(), ItemStage::Verifying | ItemStage::Ready) {
            if let Some(pr) = item.attached_pr() {
                seen_prs.insert(pr.number);
            } else {
                unnumbered = unnumbered.saturating_add(1);
            }
        }
        for prev in &item.previous_prs {
            let known_closed = closed_prs.is_some_and(|set| set.contains(&prev.number));
            let closed_or_merged = known_closed
                || observed_prs
                    .and_then(|map| map.get(&prev.number))
                    .is_some_and(|snap| matches!(snap.state, PrState::Closed | PrState::Merged));
            if !closed_or_merged {
                seen_prs.insert(prev.number);
            }
        }
    }
    u32::try_from(seen_prs.len().saturating_add(unnumbered)).unwrap_or(u32::MAX)
}

struct LoopStateBuildInput {
    mode: AutonomyMode,
    enabled: bool,
    global_kill_switch: bool,
    project_kill_switch: bool,
    boot_hold: bool,
    estop: bool,
    current_day: LocalDay,
}

fn build_loop_state(
    input: LoopStateBuildInput,
    existing_loop_obj: &Map<String, Value>,
    items: &[FactoryItemStateRow],
) -> LoopState {
    let core_items: Vec<ItemState> = items.iter().map(|r| r.state.clone()).collect();
    let paused_reason = sticky_pause_reason(parse_pause_reason(
        existing_loop_obj
            .get("pausedReason")
            .and_then(Value::as_str),
    ));
    let spend_today_usd = existing_loop_obj
        .get("spendToday")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);
    let consecutive_failures = existing_loop_obj
        .get("consecutiveFailures")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    LoopState {
        mode: input.mode,
        enabled: input.enabled,
        global_kill_switch: input.global_kill_switch,
        project_kill_switch: input.project_kill_switch,
        boot_hold: input.boot_hold,
        estop: input.estop,
        paused_reason,
        current_day: input.current_day,
        spend_today_usd,
        consecutive_failures,
        active_builds: count_active_builds(&core_items),
        open_prs: count_open_prs(&core_items, None, None),
    }
}

struct LoopSummaryPatch<'a> {
    mode: AutonomyMode,
    loop_state: &'a LoopState,
    worker: &'a FactoryWorkerStatus,
    reason: Option<&'a str>,
    last_pass_at: &'a str,
    last_intake_at: Option<Timestamp>,
    last_issue_sync_at: Option<Timestamp>,
    factory_enabled_at: Option<Timestamp>,
}

fn max_finite_opt(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    let a = a.filter(|v| v.is_finite());
    let b = b.filter(|v| v.is_finite());
    match (a, b) {
        (Some(x), Some(y)) => Some(x.max(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

fn reconcile_daily_budget_pause(
    loop_state: &mut LoopState,
    limits: &FactoryLimits,
    cost_verified: bool,
) {
    if !limits.has_valid_daily_budget() {
        return;
    }
    if limits.is_daily_budget_exceeded(loop_state.spend_today_usd) {
        if loop_state.paused_reason.is_none() {
            loop_state.paused_reason = Some(PauseReason::DailyBudget);
        }
    } else if cost_verified && matches!(loop_state.paused_reason, Some(PauseReason::DailyBudget)) {
        loop_state.paused_reason = None;
    }
}

fn normalize_sticky_pause(loop_state: &mut LoopState, limits: &FactoryLimits) {
    if loop_state.paused_reason.is_none()
        && let Some(derived_pause) = sticky_pause_reason(loop_state.effective_pause_reason(limits))
    {
        loop_state.paused_reason = Some(derived_pause);
    }
}

fn can_reset_failure_streak(loop_state: &LoopState, limits: &FactoryLimits) -> bool {
    loop_state.paused_reason != Some(PauseReason::Failures)
        && !(limits.consecutive_failure_limit > 0
            && loop_state.consecutive_failures >= limits.consecutive_failure_limit)
}

fn write_safety_loop_fields(dst: &mut Map<String, Value>, loop_state: &LoopState) {
    match sticky_pause_reason(loop_state.paused_reason) {
        Some(reason) => {
            dst.insert(
                "pausedReason".to_string(),
                Value::String(pause_reason_wire(reason).to_string()),
            );
        }
        None => {
            dst.insert("pausedReason".to_string(), Value::Null);
        }
    }
    dst.insert("spendToday".to_string(), json!(loop_state.spend_today_usd));
    dst.insert("startThrottle".to_string(), Value::Null);
    dst.insert(
        "consecutiveFailures".to_string(),
        Value::from(loop_state.consecutive_failures),
    );
    dst.insert(
        "currentDay".to_string(),
        Value::String(loop_state.current_day.as_str().to_string()),
    );
}

fn write_common_loop_fields(dst: &mut Map<String, Value>, patch: LoopSummaryPatch<'_>) {
    dst.insert(
        "mode".to_string(),
        Value::String(autonomy_mode_wire(patch.mode).to_string()),
    );
    dst.insert("worker".to_string(), patch.worker.to_json());
    dst.insert("executed".to_string(), Value::Bool(false));
    dst.insert(
        "reason".to_string(),
        patch
            .reason
            .filter(|r| !r.is_empty())
            .map_or(Value::Null, |r| Value::String(r.to_string())),
    );
    write_safety_loop_fields(dst, patch.loop_state);
    dst.insert(
        "lastPassAt".to_string(),
        Value::String(patch.last_pass_at.to_string()),
    );
    match patch.last_intake_at {
        Some(ts) => {
            dst.insert(
                "lastIntakeAt".to_string(),
                Value::String(format_timestamp_rfc3339(ts)),
            );
        }
        None => {
            dst.entry("lastIntakeAt".to_string()).or_insert(Value::Null);
        }
    }
    if let Some(ts) = patch.last_issue_sync_at {
        dst.insert(
            "lastIssueSyncAt".to_string(),
            Value::String(format_timestamp_rfc3339(ts)),
        );
    }
    if let Some(enabled_at) = patch.factory_enabled_at {
        dst.insert("factoryEnabledAt".to_string(), Value::from(enabled_at));
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_factory_core::{
        CiSnapshot, HeldReason, IssueRef, PrRef, RejectedReason, TrustKind, WorkflowRun,
    };

    use super::*;
    use crate::factory::deployment_port::DeploymentPort;
    use crate::factory::ports::{
        AfCallRecord, BoardRunDesired, BoardRunEntry, BoardSnapshot, DoneSha, FakeAf, FakeClock,
        FakeGithub, FakeInbox, GithubCall, PrMergeable,
    };
    use crate::factory::revert_port::RevertPort;
    use crate::routes_wave0::HostRuntimeState;

    const MERGE_SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";

    struct UnitHarness {
        root: PathBuf,
        data_dir: PathBuf,
        db: Arc<DeskDb>,
        host_state: HostRuntimeState,
        realtime: Arc<Batch4State>,
        gh: Arc<FakeGithub>,
        af: Arc<FakeAf>,
        clock: Arc<FakeClock>,
        inbox: Arc<FakeInbox>,
        supervisor: Arc<FactorySupervisor>,
        _shutdown_tx: watch::Sender<bool>,
        project_id: String,
        repo_ref: RepoRef,
    }

    impl Drop for UnitHarness {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn setup_harness(
        label: &str,
        host_mode: HostMode,
        gh: FakeGithub,
        now: Timestamp,
    ) -> UnitHarness {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-factory-unit-{label}-{nanos}"));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(repo_dir.join(".git")).expect("git dir");

        let db_path = data_dir.join("agentflow.db");
        let db = Arc::new(
            DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        db.patch_settings_json(&data_dir, &json!({ "factory": { "enabled": true } }))
            .expect("enable factory");
        let (proj, _) = db
            .create_project(&json!({
                "name": "Factory Unit",
                "path": repo_dir,
                "kind": "github",
                "github": { "owner": "acme", "repo": "demo" }
            }))
            .expect("create project");
        db.set_project_factory_mode_at(
            &proj.id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0, "trustedAuthors": ["teammate"] })),
            now,
        )
        .expect("set software_factory");

        let host_state = HostRuntimeState::new(host_mode);
        let realtime = Arc::new(Batch4State::default());
        let gh = Arc::new(gh);
        let af = Arc::new(FakeAf::new());
        let clock = Arc::new(FakeClock::new(now));
        let inbox = Arc::new(FakeInbox::new());
        let (shutdown_tx, rx) = watch::channel(false);
        let supervisor = FactorySupervisor::new(
            Arc::clone(&db),
            data_dir.clone(),
            host_state.mode_handle(),
            Arc::clone(&realtime),
            FactoryPorts {
                github: gh.clone(),
                af: af.clone(),
                clock: clock.clone(),
                inbox: inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );

        UnitHarness {
            root,
            data_dir,
            db,
            host_state,
            realtime,
            gh,
            af,
            clock,
            inbox,
            supervisor,
            _shutdown_tx: shutdown_tx,
            project_id: proj.id,
            repo_ref: RepoRef::parse("acme/demo").expect("repo ref"),
        }
    }

    fn sample_issue(
        number: u64,
        author: &str,
        title: &str,
        created_at: Timestamp,
    ) -> IssueSnapshot {
        IssueSnapshot {
            number,
            title: title.to_string(),
            body: format!("body for #{number}"),
            author: author.to_string(),
            labels: Vec::new(),
            state: IssueState::Open,
            created_at,
            updated_at: created_at,
            url: format!("https://github.com/acme/demo/issues/{number}"),
        }
    }

    #[tokio::test]
    async fn run_pass_gatekeeper_stops_with_zero_port_calls_for_all_step1_conditions() {
        let h = setup_harness(
            "gatekeeper",
            HostMode::BootHold,
            FakeGithub::new("maintainer"),
            1_764_892_800,
        );
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(1, "maintainer", "Fix crash", 1_764_892_810),
        );

        let r_bh = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("boot hold pass");
        assert_eq!(r_bh.phase, LoopPhase::Stopped);
        assert_eq!(r_bh.stop_reason, Some(StopReason::BootHold));
        assert!(h.gh.calls().is_empty());
        assert!(h.af.calls().is_empty());

        let h2 = setup_harness(
            "gatekeeper-normal",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            1_764_892_800,
        );
        h2.gh.upsert_issue(
            &h2.repo_ref,
            sample_issue(1, "maintainer", "Fix crash", 1_764_892_810),
        );

        h2.db.set_estop(true).expect("enable estop");
        let r_estop = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Tick)
            .await
            .expect("estop pass");
        assert_eq!(r_estop.phase, LoopPhase::Stopped);
        assert_eq!(r_estop.stop_reason, Some(StopReason::Estop));
        h2.db.set_estop(false).expect("clear estop");

        h2.db
            .patch_settings_json(&h2.data_dir, &json!({ "factory": { "enabled": false } }))
            .expect("disable global");
        let r_dis = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Tick)
            .await
            .expect("disabled pass");
        assert_eq!(r_dis.stop_reason, Some(StopReason::Disabled));
        h2.db
            .patch_settings_json(&h2.data_dir, &json!({ "factory": { "enabled": true } }))
            .expect("re-enable global");
        let stopped_global = h2
            .db
            .apply_global_factory_command(
                &h2.data_dir,
                af_desk_db::write::GlobalFactoryCommand::Stop,
            )
            .expect("global kill switch");
        let gks_rev = stopped_global.revision;
        let r_gks = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Tick)
            .await
            .expect("global ks pass");
        assert_eq!(r_gks.stop_reason, Some(StopReason::GlobalKillSwitch));

        h2.db
            .apply_global_factory_command(
                &h2.data_dir,
                af_desk_db::write::GlobalFactoryCommand::Resume {
                    expected_revision: gks_rev,
                },
            )
            .expect("clear global ks");
        h2.db
            .set_project_kill_switch(&h2.project_id, true)
            .expect("project ks");
        let r_pks = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Tick)
            .await
            .expect("project ks pass");
        assert_eq!(r_pks.stop_reason, Some(StopReason::ProjectKillSwitch));

        h2.db
            .set_project_kill_switch(&h2.project_id, false)
            .expect("clear project ks");
        h2.db
            .set_project_factory_mode(&h2.project_id, "assisted", None)
            .expect("assisted mode");
        let r_mode = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Tick)
            .await
            .expect("assisted pass");
        assert_eq!(r_mode.stop_reason, Some(StopReason::ManualOrAssisted));

        assert!(h2.gh.calls().is_empty());
        assert!(h2.af.calls().is_empty());
        let _ = (
            h2.host_state.current_mode(),
            h2.realtime.subscribe(),
            h2.inbox.calls(),
        );
    }

    #[tokio::test]
    async fn run_pass_h5_unauthenticated_records_worker_reason_and_skips_intake() {
        let h = setup_harness(
            "h5-unauth",
            HostMode::Normal,
            FakeGithub::unauthenticated("not logged into any GitHub hosts"),
            1_764_892_800,
        );
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(7, "maintainer", "Add cache", 1_764_892_810),
        );

        let report = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("unauth pass");
        assert_eq!(report.worker, FactoryWorkerStatus::gh_unauthenticated());
        assert_eq!(report.intaken_queued, 0);
        assert_eq!(report.intaken_ignored, 0);
        assert_eq!(h.gh.calls(), vec![GithubCall::ViewerLogin]);
        assert!(h.af.calls().is_empty());

        let state =
            h.db.get_factory_project_state(&h.project_id)
                .expect("project state");
        assert_eq!(state["worker"]["attached"], false);
        assert_eq!(state["worker"]["reason"], "gh_unauthenticated");
        assert!(state["items"].as_array().expect("items").is_empty());
    }

    #[tokio::test]
    async fn run_pass_step3_rolls_new_day_writes_digest_and_clears_daily_budget_pause() {
        let h = setup_harness(
            "step3-day",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            1_764_892_800,
        );
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "currentDay": "2025-12-04",
                "spendToday": 25.0,
                "pausedReason": "daily_budget",
                "factoryEnabledAt": 1_764_800_000
            }),
        )
        .expect("seed previous day");

        let report = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("new day pass");
        assert!(report.rolled_new_day);
        assert_eq!(report.phase, LoopPhase::Idle);

        let state =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state");
        assert_eq!(state["loop"]["state"], "idle");
        assert_eq!(state["loop"]["loop"]["spendToday"], 0.0);
        assert_eq!(state["loop"]["loop"]["pausedReason"], Value::Null);
        assert_eq!(state["loop"]["loop"]["currentDay"], "2025-12-05");
        let digests = state["digests"].as_array().expect("digests");
        assert_eq!(digests.len(), 1);
        assert_eq!(digests[0]["day"], "2025-12-04");

        let report2 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("same day pass");
        assert!(!report2.rolled_new_day);
        let state2 =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state2");
        assert_eq!(state2["digests"].as_array().expect("digests").len(), 1);
    }

    #[tokio::test]
    async fn run_pass_step4_cleans_up_closed_issue_closed_pr_and_aborted_run() {
        let h = setup_harness(
            "step4-cleanup",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            1_764_892_800,
        );

        let q_state = admit_issue(
            "item-closed-issue",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 11,
                title: "Closed issue".to_string(),
                author: "maintainer".to_string(),
                labels: vec!["bug".to_string()],
                created_at: 1_764_892_800,
            },
            true,
            WorkType::Bug,
            Some("req-11".to_string()),
        )
        .expect("admit 11");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &q_state,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-11".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 11");

        let ready_state = ItemState {
            id: "item-closed-pr".to_string(),
            issue: IssueRef {
                repo: "acme/demo".to_string(),
                number: 12,
                title: "Closed PR".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: 1_764_892_800,
            },
            work_type: Some(WorkType::Feature),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-12".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Ready {
                run: "run-12".to_string(),
                done_sha: "abc123def456".to_string(),
                pr: PrRef {
                    number: 99,
                    url: "https://github.com/acme/demo/pull/99".to_string(),
                    head_sha: "abc123def456".to_string(),
                },
                head_sha: "abc123def456".to_string(),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &ready_state,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Feature,
                request_id: Some("req-12".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 12");

        let building_state = ItemState {
            id: "item-aborted-run".to_string(),
            issue: IssueRef {
                repo: "acme/demo".to_string(),
                number: 13,
                title: "Aborted run".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: 1_764_892_800,
            },
            work_type: Some(WorkType::Chore),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-13".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Building {
                request_id: "req-13".to_string(),
                run: Some("run-13".to_string()),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &building_state,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Chore,
                request_id: Some("req-13".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 13");

        let mut closed_11 = sample_issue(11, "maintainer", "Closed issue", 1_764_892_800);
        closed_11.state = IssueState::Closed;
        h.gh.upsert_issue(&h.repo_ref, closed_11);
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(12, "maintainer", "Closed PR", 1_764_892_800),
        );
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(13, "maintainer", "Aborted run", 1_764_892_800),
        );
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: None,
                number: 99,
                url: "https://github.com/acme/demo/pull/99".to_string(),
                state: PrState::Closed,
                head_sha: "abc123def456".to_string(),
                merge_sha: None,
                mergeable: PrMergeable::Unknown,
                checks: CiSnapshot::default(),
            },
        );
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    provider: None,
                    run: RunId::new("run-13"),
                    origin: Some("issue:13".to_string()),
                    request_id: Some("req-13".to_string()),
                    desired: BoardRunDesired::Aborted,
                    waiting: af_factory_core::WaitingKind::None,
                    card_state: "ABORTED".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                }],
                requests: vec![],
                prs: vec![],
                on_hold: false,
                capacity: None,
            }),
        );

        let report = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("cleanup pass");
        assert_eq!(report.cleanup_events, 3);
        assert!(matches!(
            h.af.calls().as_slice(),
            [
                AfCallRecord::Board { project_id },
                AfCallRecord::CostSince {
                    project_id: cost_pid,
                    ..
                }
            ] if project_id == &h.project_id && cost_pid == &h.project_id
        ));

        let i11 =
            h.db.get_factory_item_state(&h.project_id, "item-closed-issue")
                .expect("get 11")
                .expect("row 11");
        assert_eq!(
            i11.state.data,
            StageData::Rejected {
                reason: RejectedReason::IssueClosed
            }
        );

        let i12 =
            h.db.get_factory_item_state(&h.project_id, "item-closed-pr")
                .expect("get 12")
                .expect("row 12");
        assert_eq!(
            i12.state.data,
            StageData::Rejected {
                reason: RejectedReason::PrClosed
            }
        );

        let i13 =
            h.db.get_factory_item_state(&h.project_id, "item-aborted-run")
                .expect("get 13")
                .expect("row 13");
        assert!(matches!(i13.state.data, StageData::Failed { .. }));

        let events_13 =
            h.db.list_factory_item_events(&h.project_id, "item-aborted-run")
                .expect("events 13");
        assert_eq!(events_13.len(), 2);
        assert_eq!(events_13[1].1["type"], "run_ended");

        let stale = h.db.apply_item_event(
            &h.project_id,
            "item-aborted-run",
            1,
            &ItemEvent::Dismiss,
            "2025-12-05T00:01:00Z",
        );
        assert!(matches!(
            stale,
            Err(DbError::Conflict {
                code: "factory_item_rev_mismatch",
                ..
            })
        ));
        let _ = HeldReason::IssueClosed;
    }

    #[tokio::test]
    async fn run_pass_step8_enforces_batch_limit_eligibility_and_starts_one_build() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "step8-batch",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );

        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(1, "maintainer", "Old unlabeled", base_ts - 1_000),
        );
        let mut old_labeled = sample_issue(2, "maintainer", "Old labeled", base_ts - 500);
        old_labeled.labels = vec!["af-factory".to_string(), "docs".to_string()];
        h.gh.upsert_issue(&h.repo_ref, old_labeled);
        for num in 3..=6 {
            let author = if num == 5 { "stranger" } else { "teammate" };
            h.gh.upsert_issue(
                &h.repo_ref,
                sample_issue(
                    num,
                    author,
                    &format!("Fix issue {num}"),
                    base_ts + i64::try_from(num).expect("num"),
                ),
            );
        }

        let r1 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 1");
        assert_eq!(r1.worker, FactoryWorkerStatus::attached());
        assert_eq!(r1.intaken_queued + r1.intaken_ignored, 3);
        assert_eq!(r1.builds_started, 1);

        h.clock.advance(360);
        let r2 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("pass 2");
        assert_eq!(r2.duplicates_skipped, 3);
        assert_eq!(r2.intaken_queued + r2.intaken_ignored, 2);
        assert_eq!(r2.builds_started, 0);

        let items = h.db.list_factory_item_states(&h.project_id).expect("items");
        assert_eq!(items.len(), 5);
        assert!(items.iter().all(|row| row.state.issue.number != 1));
        let item2 = items
            .iter()
            .find(|row| row.state.issue.number == 2)
            .expect("item 2");
        assert_eq!(item2.state.work_type, Some(WorkType::Docs));
        assert_eq!(item2.state.stage(), ItemStage::Building);
        let item5 = items
            .iter()
            .find(|row| row.state.issue.number == 5)
            .expect("item 5");
        assert_eq!(item5.state.stage(), ItemStage::Ignored);
        assert_eq!(item5.state.trust, None);
        let start_calls: Vec<_> =
            h.af.calls()
                .into_iter()
                .filter(|c| matches!(c, AfCallRecord::Start { .. }))
                .collect();
        assert_eq!(start_calls.len(), 1);
    }

    #[tokio::test]
    async fn run_pass_owner_cap_read_only_defers_with_worker_refusal_instead_of_aborting() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "owner-cap-ro",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.patch_settings_json(
            &h.data_dir,
            &json!({ "autonomy": { "ownerCap": "read_only", "unattendedCap": "full" } }),
        )
        .expect("patch settings");
        let mut issue = sample_issue(1, "maintainer", "Blocked by owner cap", base_ts);
        issue.labels = vec!["af-factory".to_string()];
        h.gh.upsert_issue(&h.repo_ref, issue);

        let report = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("ownerCap=read_only must not abort the factory pass");
        assert_eq!(report.builds_started, 0);
        assert!(
            h.af.calls()
                .into_iter()
                .all(|c| !matches!(c, AfCallRecord::Start { .. }))
        );
        let items = h.db.list_factory_item_states(&h.project_id).expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].state.stage(), ItemStage::Queued);
        let loop_row =
            h.db.get_factory_loop_row(&h.project_id)
                .expect("read loop")
                .expect("loop row");
        assert_eq!(
            loop_row.loop_data["workerRefusal"]["code"],
            "owner_autonomy_cap_read_only"
        );
        assert_eq!(
            loop_row.loop_data["workerRefusal"]["missing"],
            "settings.autonomy.ownerCap"
        );
        assert!(
            loop_row.loop_data["workerRefusal"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("settings.autonomy.ownerCap")),
            "{}",
            loop_row.loop_data
        );
    }

    #[test]
    fn resolve_project_repo_reads_github_metadata_and_git_config_origin() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("af-factory-repo-parse-{nanos}"));
        fs::create_dir_all(dir.join(".git")).expect("mkdir .git");
        fs::write(
            dir.join(".git/config"),
            "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = git@github.com:acme/widget.git\n",
        )
        .expect("write git config");

        let parsed = parse_github_origin_from_git_config(&dir).expect("parsed origin");
        assert_eq!(parsed, RepoRef::parse("acme/widget").expect("ref"));
        assert_eq!(
            parse_github_remote_url("https://github.com/org/repo.git"),
            Some(RepoRef::parse("org/repo").expect("ref"))
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn attached_worker_reports_empty_reason_and_untracked_project_is_detached() {
        let h = setup_harness(
            "worker-default",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            1_764_892_800,
        );
        let attached = FactoryWorkerStatus::attached();
        assert!(attached.attached);
        assert!(attached.reason.is_empty());
        assert_eq!(
            h.supervisor.worker_status_for_project("not-in-supervisor"),
            FactoryWorkerStatus::detached()
        );
        assert_eq!(
            h.supervisor.live_worker_status_for_project(&h.project_id),
            None
        );
    }

    #[tokio::test]
    async fn non_intake_batches_issues_caches_viewer_checks_held_pr_and_records_errors() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "call-cadence",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );

        for num in 1..=40u64 {
            let state = admit_issue(
                format!("q-{num}"),
                IssueRef {
                    repo: "acme/demo".to_string(),
                    number: num,
                    title: format!("Queued #{num}"),
                    author: "maintainer".to_string(),
                    labels: vec![],
                    created_at: base_ts,
                },
                true,
                WorkType::Bug,
                Some(format!("req-{num}")),
            )
            .expect("admit");
            h.db.insert_factory_item_from_issue(
                &h.project_id,
                &state,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some(format!("req-{num}")),
                },
                "2025-12-05T00:00:00Z",
            )
            .expect("insert queued");
            h.gh.upsert_issue(
                &h.repo_ref,
                sample_issue(num, "maintainer", &format!("Queued #{num}"), base_ts),
            );
        }

        let ignored_state = admit_issue(
            "ign-41",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 41,
                title: "Ignored issue".to_string(),
                author: "stranger".to_string(),
                labels: vec![],
                created_at: base_ts,
            },
            false,
            WorkType::Chore,
            None,
        )
        .expect("admit ignored");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &ignored_state,
            &ItemEvent::IssueSeen {
                trusted: false,
                work_type: WorkType::Chore,
                request_id: None,
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert ignored");
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(41, "stranger", "Ignored issue", base_ts),
        );

        let ignored_old_state = admit_issue(
            "ign-43",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 43,
                title: "Old ignored issue".to_string(),
                author: "stranger".to_string(),
                labels: vec![],
                created_at: base_ts - 600,
            },
            false,
            WorkType::Chore,
            None,
        )
        .expect("admit old ignored");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &ignored_old_state,
            &ItemEvent::IssueSeen {
                trusted: false,
                work_type: WorkType::Chore,
                request_id: None,
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert old ignored");
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(43, "stranger", "Old ignored issue", base_ts - 600),
        );

        let held_with_pr = ItemState {
            id: "held-pr-42".to_string(),
            issue: IssueRef {
                repo: "acme/demo".to_string(),
                number: 42,
                title: "Held item with PR".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: base_ts,
            },
            work_type: Some(WorkType::Feature),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-42".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Held {
                reason: HeldReason::IssueClosed,
                previous: Box::new(af_factory_core::HeldPreviousStage::Ready {
                    run: "run-42".to_string(),
                    done_sha: "abc123def".to_string(),
                    pr: PrRef {
                        number: 77,
                        url: "https://github.com/acme/demo/pull/77".to_string(),
                        head_sha: "abc123def".to_string(),
                    },
                    head_sha: "abc123def".to_string(),
                }),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &held_with_pr,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Feature,
                request_id: Some("req-42".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert held");
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(42, "maintainer", "Held item with PR", base_ts),
        );
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: None,
                number: 77,
                url: "https://github.com/acme/demo/pull/77".to_string(),
                state: PrState::Open,
                head_sha: "abc123def".to_string(),
                merge_sha: None,
                mergeable: PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );

        h.supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 1");
        h.gh.clear_calls();

        h.clock.advance(30);
        let mut closed_10 = sample_issue(10, "maintainer", "Queued #10", base_ts);
        closed_10.state = IssueState::Closed;
        closed_10.updated_at = base_ts + 25;
        h.gh.upsert_issue(&h.repo_ref, closed_10);
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: None,
                number: 77,
                url: "https://github.com/acme/demo/pull/77".to_string(),
                state: PrState::Closed,
                head_sha: "abc123def".to_string(),
                merge_sha: None,
                mergeable: PrMergeable::Unknown,
                checks: CiSnapshot::default(),
            },
        );

        let r2 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("pass 2 non-intake");
        assert_eq!(r2.cleanup_events, 2);

        let calls_p2 = h.gh.calls();
        let viewer_calls = calls_p2
            .iter()
            .filter(|c| matches!(c, GithubCall::ViewerLogin))
            .count();
        let issue_view_calls = calls_p2
            .iter()
            .filter(|c| matches!(c, GithubCall::Issue { .. }))
            .count();
        let list_calls = calls_p2
            .iter()
            .filter(|c| matches!(c, GithubCall::ListIssues { .. }))
            .count();
        let pr_calls = calls_p2
            .iter()
            .filter(|c| matches!(c, GithubCall::PrStatus { number: 77, .. }))
            .count();
        assert_eq!(viewer_calls, 0);
        assert_eq!(issue_view_calls, 0);
        assert_eq!(list_calls, 1);
        assert_eq!(pr_calls, 1);

        let row10 =
            h.db.get_factory_item_state(&h.project_id, "q-10")
                .expect("get 10")
                .expect("row 10");
        assert_eq!(
            row10.state.data,
            StageData::Rejected {
                reason: RejectedReason::IssueClosed
            }
        );
        let row42 =
            h.db.get_factory_item_state(&h.project_id, "held-pr-42")
                .expect("get 42")
                .expect("row 42");
        assert_eq!(
            row42.state.data,
            StageData::Rejected {
                reason: RejectedReason::PrClosed
            }
        );

        h.gh.clear_calls();
        h.clock.advance(30);
        h.gh.set_list_issues_error(Some(PortError::CommandFailed {
            code: Some(1),
            message: "API rate limit exceeded".to_string(),
        }));
        h.supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("pass 3 rate limit");
        let state_err =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state err");
        let last_err = state_err["loop"]["loop"]["lastError"]
            .as_str()
            .unwrap_or_default();
        assert!(last_err.contains("API rate limit exceeded"));

        h.gh.set_list_issues_error(None);
        h.gh.clear_calls();
        let mut closed_ignored = sample_issue(41, "stranger", "Ignored issue", base_ts);
        closed_ignored.state = IssueState::Closed;
        closed_ignored.updated_at = base_ts + 250;
        h.gh.upsert_issue(&h.repo_ref, closed_ignored);
        h.clock.advance(300);

        let r4 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("pass 4 intake after ttl");
        assert_eq!(r4.cleanup_events, 1);
        let calls_p4 = h.gh.calls();
        let p4_viewer_calls = calls_p4
            .iter()
            .filter(|c| matches!(c, GithubCall::ViewerLogin))
            .count();
        let p4_list_calls = calls_p4
            .iter()
            .filter(|c| matches!(c, GithubCall::ListIssues { .. }))
            .count();
        let p4_issue_view_calls = calls_p4
            .iter()
            .filter(|c| matches!(c, GithubCall::Issue { .. }))
            .count();
        assert_eq!(p4_viewer_calls, 1);
        assert_eq!(p4_list_calls, 1);
        assert_eq!(p4_issue_view_calls, 0);
        let row41 =
            h.db.get_factory_item_state(&h.project_id, "ign-41")
                .expect("get 41")
                .expect("row 41");
        assert_eq!(
            row41.state.data,
            StageData::Rejected {
                reason: RejectedReason::IssueClosed
            }
        );
        let row43 =
            h.db.get_factory_item_state(&h.project_id, "ign-43")
                .expect("get 43")
                .expect("row 43");
        assert_eq!(row43.state.data, StageData::Ignored);
    }

    #[tokio::test]
    async fn factory_enabled_at_set_at_mode_change_and_reset_on_downgrade_reenable() {
        let t0 = 1_764_892_800;
        let h = setup_harness(
            "enabled-at",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            t0,
        );
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(1, "maintainer", "Opened right after enable", t0 + 5),
        );
        h.clock.advance(15);

        let r1 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("delayed first pass");
        assert_eq!(r1.intaken_queued, 1);

        h.db.set_project_factory_mode_at(&h.project_id, "manual", None, t0 + 100)
            .expect("downgrade manual");
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(2, "maintainer", "Opened while manual", t0 + 200),
        );
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0 })),
            t0 + 400,
        )
        .expect("re-enable software_factory");
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(3, "maintainer", "Opened after re-enable", t0 + 405),
        );
        h.clock.set_now(t0 + 420);

        let r2 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("re-enabled pass");
        assert_eq!(r2.intaken_queued, 1);
        let items = h.db.list_factory_item_states(&h.project_id).expect("items");
        assert!(items.iter().any(|r| r.state.issue.number == 1));
        assert!(items.iter().all(|r| r.state.issue.number != 2));
        assert!(items.iter().any(|r| r.state.issue.number == 3));
    }

    struct HookedGithub {
        inner: Arc<FakeGithub>,
        on_viewer_login: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        on_list_issues: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl GithubPort for HookedGithub {
        fn viewer_login(&self) -> PortFuture<'_, Result<String, PortError>> {
            let hook = self
                .on_viewer_login
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            if let Some(cb) = hook {
                cb();
            }
            self.inner.viewer_login()
        }

        fn list_issues<'a>(
            &'a self,
            repo: &'a RepoRef,
            since: Timestamp,
        ) -> PortFuture<'a, Result<Vec<IssueSnapshot>, PortError>> {
            let hook = self
                .on_list_issues
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            if let Some(cb) = hook {
                cb();
            }
            self.inner.list_issues(repo, since)
        }

        fn issue<'a>(
            &'a self,
            repo: &'a RepoRef,
            number: u64,
        ) -> PortFuture<'a, Result<IssueSnapshot, PortError>> {
            self.inner.issue(repo, number)
        }

        fn pr_status<'a>(
            &'a self,
            repo: &'a RepoRef,
            number: u64,
        ) -> PortFuture<'a, Result<PrSnapshot, PortError>> {
            self.inner.pr_status(repo, number)
        }

        fn commit_runs<'a>(
            &'a self,
            repo: &'a RepoRef,
            sha: &'a str,
            limit: usize,
        ) -> PortFuture<'a, Result<Vec<WorkflowRun>, PortError>> {
            self.inner.commit_runs(repo, sha, limit)
        }

        fn deployments(&self) -> &dyn DeploymentPort {
            self.inner.deployments()
        }

        fn reverts(&self) -> &dyn RevertPort {
            self.inner.reverts()
        }
    }

    #[tokio::test]
    async fn mid_pass_kill_switch_stops_intake_and_preserves_stopped_state() {
        let base_ts = 1_764_892_800;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-factory-midpass-ks-{nanos}"));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(repo_dir.join(".git")).expect("git dir");

        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        db.patch_settings_json(&data_dir, &json!({ "factory": { "enabled": true } }))
            .expect("enable");
        let (proj, _) = db
            .create_project(&json!({
                "name": "MidPass KS",
                "path": repo_dir,
                "kind": "github",
                "github": { "owner": "acme", "repo": "demo" }
            }))
            .expect("project");
        db.set_project_factory_mode_at(
            &proj.id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0 })),
            base_ts,
        )
        .expect("mode");

        let repo_ref = RepoRef::parse("acme/demo").expect("repo");
        let inner_gh = Arc::new(FakeGithub::new("maintainer"));
        inner_gh.upsert_issue(
            &repo_ref,
            sample_issue(91, "maintainer", "Must not be intaken", base_ts + 5),
        );

        let host_state = HostRuntimeState::new(HostMode::Normal);
        let realtime = Arc::new(Batch4State::default());
        let af = Arc::new(FakeAf::new());
        let clock = Arc::new(FakeClock::new(base_ts + 10));
        let inbox = Arc::new(FakeInbox::new());
        let (_shutdown_tx, rx) = watch::channel(false);

        let hooked = Arc::new(HookedGithub {
            inner: Arc::clone(&inner_gh),
            on_viewer_login: Mutex::new(None),
            on_list_issues: Mutex::new(None),
        });
        let supervisor = FactorySupervisor::new(
            Arc::clone(&db),
            data_dir.clone(),
            host_state.mode_handle(),
            Arc::clone(&realtime),
            FactoryPorts {
                github: hooked.clone(),
                af: af.clone(),
                clock: clock.clone(),
                inbox: inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );

        let db_cb = Arc::clone(&db);
        let sup_cb = Arc::clone(&supervisor);
        let pid_cb = proj.id.clone();
        *hooked
            .on_list_issues
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_cb.set_project_kill_switch(&pid_cb, true);
            sup_cb.set_project_kill_switch(&pid_cb, true);
        }));

        let report = supervisor
            .run_pass(&proj.id, PassTrigger::Tick)
            .await
            .expect("mid-pass ks report");
        assert_eq!(report.phase, LoopPhase::Stopped);
        assert_eq!(report.stop_reason, Some(StopReason::ProjectKillSwitch));
        assert_eq!(report.intaken_queued, 0);
        assert!(
            db.list_factory_item_states(&proj.id)
                .expect("items")
                .is_empty()
        );
        let state = db.get_factory_project_state(&proj.id).expect("state");
        assert_eq!(state["loop"]["state"], "stopped");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn paused_loop_and_missing_daily_budget_gate_step8_intake() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "pause-gate",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(1, "maintainer", "Blocked while paused", base_ts + 5),
        );
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({})),
            base_ts,
        )
        .expect("remove daily budget");

        for _ in 0..4 {
            let r_no_budget = h
                .supervisor
                .run_pass(&h.project_id, PassTrigger::Scheduled)
                .await
                .expect("no budget pass");
            assert_eq!(r_no_budget.phase, LoopPhase::Paused);
            assert_eq!(r_no_budget.intaken_queued, 0);
            h.clock.advance(30);
        }
        let no_budget_list_calls =
            h.gh.calls()
                .iter()
                .filter(|c| matches!(c, GithubCall::ListIssues { .. }))
                .count();
        let no_budget_issue_calls =
            h.gh.calls()
                .iter()
                .filter(|c| matches!(c, GithubCall::Issue { .. }))
                .count();
        assert_eq!(no_budget_list_calls, 0);
        assert_eq!(no_budget_issue_calls, 0);
        let st_no_budget =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state");
        assert_eq!(st_no_budget["loop"]["state"], "paused");
        assert_eq!(st_no_budget["loop"]["loop"]["pausedReason"], Value::Null);

        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0 })),
            base_ts,
        )
        .expect("restore budget");
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 3,
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("seed failure pause");

        h.gh.clear_calls();
        for _ in 0..4 {
            let r_failures = h
                .supervisor
                .run_pass(&h.project_id, PassTrigger::Scheduled)
                .await
                .expect("failures pause pass");
            assert_eq!(r_failures.phase, LoopPhase::Paused);
            assert_eq!(r_failures.intaken_queued, 0);
            h.clock.advance(30);
        }
        assert_eq!(
            h.gh.calls()
                .iter()
                .filter(|c| matches!(c, GithubCall::ListIssues { .. }))
                .count(),
            0
        );
        let st_failures =
            h.db.get_factory_project_state(&h.project_id)
                .expect("failures state");
        assert_eq!(st_failures["loop"]["loop"]["pausedReason"], "failures");
        assert!(
            h.db.list_factory_item_states(&h.project_id)
                .expect("items")
                .is_empty()
        );

        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "daily_budget_required",
                "consecutiveFailures": 0,
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("seed legacy derived pause");
        let r_resumed = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("resumed pass");
        assert_eq!(r_resumed.phase, LoopPhase::Building);
        assert_eq!(r_resumed.intaken_queued, 1);
        assert_eq!(r_resumed.builds_started, 1);
        let st_resumed =
            h.db.get_factory_project_state(&h.project_id)
                .expect("resumed state");
        assert_eq!(st_resumed["loop"]["loop"]["pausedReason"], Value::Null);

        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&Value::Null),
            base_ts,
        )
        .expect("clear limits with null");
        h.gh.clear_calls();
        let r_after_null = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass after clearing limits");
        assert_eq!(r_after_null.phase, LoopPhase::Paused);
        assert_eq!(r_after_null.intaken_queued, 0);
    }

    #[tokio::test]
    async fn intake_batch_limit_zero_intakes_zero_items() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "batch-zero",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0, "intakeBatchLimit": 0 })),
            base_ts,
        )
        .expect("set batch limit 0");
        for num in 1..=3 {
            h.gh.upsert_issue(
                &h.repo_ref,
                sample_issue(num, "maintainer", &format!("Issue #{num}"), base_ts + 5),
            );
        }

        for _ in 0..4 {
            let report = h
                .supervisor
                .run_pass(&h.project_id, PassTrigger::Scheduled)
                .await
                .expect("batch 0 pass");
            assert_eq!(report.intaken_queued, 0);
            assert_eq!(report.intaken_ignored, 0);
            h.clock.advance(30);
        }
        assert_eq!(
            h.gh.calls()
                .iter()
                .filter(|c| matches!(c, GithubCall::ListIssues { .. }))
                .count(),
            0
        );
        assert_eq!(
            h.gh.calls()
                .iter()
                .filter(|c| matches!(c, GithubCall::Issue { .. }))
                .count(),
            0
        );
        assert!(
            h.db.list_factory_item_states(&h.project_id)
                .expect("items")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn list_issues_gh_unauthenticated_switches_worker_and_clears_cache() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "list-unauth",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let r1 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 1");
        assert_eq!(r1.worker, FactoryWorkerStatus::attached());

        h.gh.clear_calls();
        h.gh.set_list_issues_error(Some(PortError::GhUnauthenticated(
            None,
            "token revoked".to_string(),
        )));
        h.clock.advance(30);
        let r2 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 2 unauth");
        assert_eq!(r2.worker, FactoryWorkerStatus::gh_unauthenticated());
        let st2 =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state 2");
        assert_eq!(st2["worker"]["reason"], "gh_unauthenticated");
        assert_eq!(st2["worker"]["attached"], false);

        h.gh.clear_calls();
        h.gh.set_list_issues_error(None);
        let r3 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 3 recovered");
        assert_eq!(r3.worker, FactoryWorkerStatus::attached());
        assert!(
            h.gh.calls()
                .iter()
                .any(|c| matches!(c, GithubCall::ViewerLogin))
        );
    }

    #[tokio::test]
    async fn notify_and_tick_coalesce_initial_run_without_double_pass() {
        let base_ts = 1_764_892_800;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-factory-coalesce-{nanos}"));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(repo_dir.join(".git")).expect("git dir");

        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        db.patch_settings_json(&data_dir, &json!({ "factory": { "enabled": true } }))
            .expect("enable");
        let (proj, _) = db
            .create_project(&json!({
                "name": "Coalesce Proj",
                "path": repo_dir,
                "kind": "github",
                "github": { "owner": "acme", "repo": "demo" }
            }))
            .expect("project");
        db.set_project_factory_mode_at(
            &proj.id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0 })),
            base_ts,
        )
        .expect("mode");

        let gh = Arc::new(FakeGithub::new("maintainer"));
        let af = Arc::new(FakeAf::new());
        let clock = Arc::new(FakeClock::new(base_ts + 5));
        let inbox = Arc::new(FakeInbox::new());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let realtime = Arc::new(Batch4State::default());
        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&db),
            data_dir.clone(),
            host_state.mode_handle(),
            realtime,
            FactoryPorts {
                github: gh.clone(),
                af,
                clock,
                inbox,
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: 0,
                spawn_background_tasks: true,
            },
            rx,
        );

        sup.notify_project(&proj.id);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let list_count = gh
            .calls()
            .iter()
            .filter(|c| matches!(c, GithubCall::ListIssues { .. }))
            .count();
        let viewer_count = gh
            .calls()
            .iter()
            .filter(|c| matches!(c, GithubCall::ViewerLogin))
            .count();
        assert_eq!(viewer_count, 1);
        assert_eq!(list_count, 1);

        sup.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    struct HangingGithub {
        entered: Arc<Notify>,
    }

    impl GithubPort for HangingGithub {
        fn viewer_login(&self) -> PortFuture<'_, Result<String, PortError>> {
            let entered = Arc::clone(&self.entered);
            Box::pin(async move {
                entered.notify_one();
                std::future::pending::<Result<String, PortError>>().await
            })
        }

        fn list_issues<'a>(
            &'a self,
            _repo: &'a RepoRef,
            _since: Timestamp,
        ) -> PortFuture<'a, Result<Vec<IssueSnapshot>, PortError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn issue<'a>(
            &'a self,
            _repo: &'a RepoRef,
            _number: u64,
        ) -> PortFuture<'a, Result<IssueSnapshot, PortError>> {
            Box::pin(async { Err(PortError::NotFound("unused".to_string())) })
        }

        fn pr_status<'a>(
            &'a self,
            _repo: &'a RepoRef,
            _number: u64,
        ) -> PortFuture<'a, Result<PrSnapshot, PortError>> {
            Box::pin(async { Err(PortError::NotFound("unused".to_string())) })
        }

        fn commit_runs<'a>(
            &'a self,
            _repo: &'a RepoRef,
            _sha: &'a str,
            _limit: usize,
        ) -> PortFuture<'a, Result<Vec<WorkflowRun>, PortError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn deployments(&self) -> &dyn DeploymentPort {
            unreachable!("this test watches no merge")
        }

        fn reverts(&self) -> &dyn RevertPort {
            unreachable!("this test watches no merge")
        }
    }

    #[tokio::test]
    async fn shutdown_cancels_inflight_gh_call_promptly() {
        let base_ts = 1_764_892_800;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-factory-shutdown-{nanos}"));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(repo_dir.join(".git")).expect("git dir");

        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        db.patch_settings_json(&data_dir, &json!({ "factory": { "enabled": true } }))
            .expect("enable");
        let (proj, _) = db
            .create_project(&json!({
                "name": "Shutdown Proj",
                "path": repo_dir,
                "kind": "github",
                "github": { "owner": "acme", "repo": "demo" }
            }))
            .expect("project");
        db.set_project_factory_mode_at(
            &proj.id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0 })),
            base_ts,
        )
        .expect("mode");

        let entered = Arc::new(Notify::new());
        let gh = Arc::new(HangingGithub {
            entered: Arc::clone(&entered),
        });
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let realtime = Arc::new(Batch4State::default());
        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&db),
            data_dir.clone(),
            host_state.mode_handle(),
            realtime,
            FactoryPorts {
                github: gh,
                af: Arc::new(FakeAf::new()),
                clock: Arc::new(FakeClock::new(base_ts + 5)),
                inbox: Arc::new(FakeInbox::new()),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: true,
            },
            rx,
        );

        sup.notify_project(&proj.id);
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .expect("entered hanging viewer_login");

        let shutdown_res = tokio::time::timeout(Duration::from_secs(2), sup.shutdown()).await;
        assert!(shutdown_res.is_ok());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn finish_gh_unauthenticated_respects_mid_pass_stop_and_preserves_stopped() {
        let base_ts = 1_764_892_800;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-factory-unauth-stop-{nanos}"));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(repo_dir.join(".git")).expect("git dir");

        let db = Arc::new(
            DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        db.patch_settings_json(&data_dir, &json!({ "factory": { "enabled": true } }))
            .expect("enable");
        let (proj, _) = db
            .create_project(&json!({
                "name": "Unauth MidPass Stop",
                "path": repo_dir,
                "kind": "github",
                "github": { "owner": "acme", "repo": "demo" }
            }))
            .expect("project");
        db.set_project_factory_mode_at(
            &proj.id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0 })),
            base_ts,
        )
        .expect("mode");

        let inner_gh = Arc::new(FakeGithub::unauthenticated("token revoked"));
        let hooked = Arc::new(HookedGithub {
            inner: Arc::clone(&inner_gh),
            on_viewer_login: Mutex::new(None),
            on_list_issues: Mutex::new(None),
        });
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let realtime = Arc::new(Batch4State::default());
        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&db),
            data_dir.clone(),
            host_state.mode_handle(),
            realtime,
            FactoryPorts {
                github: hooked.clone(),
                af: Arc::new(FakeAf::new()),
                clock: Arc::new(FakeClock::new(base_ts + 10)),
                inbox: Arc::new(FakeInbox::new()),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );

        let db_ks = Arc::clone(&db);
        let sup_ks = Arc::clone(&sup);
        let pid_ks = proj.id.clone();
        *hooked
            .on_viewer_login
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_ks.set_project_kill_switch(&pid_ks, true);
            sup_ks.set_project_kill_switch(&pid_ks, true);
        }));

        let r_ks = sup
            .run_pass(&proj.id, PassTrigger::Tick)
            .await
            .expect("ks during unauth");
        assert_eq!(r_ks.phase, LoopPhase::Stopped);
        assert_eq!(r_ks.stop_reason, Some(StopReason::ProjectKillSwitch));
        let st_ks = db.get_factory_project_state(&proj.id).expect("state ks");
        assert_eq!(st_ks["loop"]["state"], "stopped");

        db.set_project_kill_switch(&proj.id, false)
            .expect("clear ks");
        sup.set_project_kill_switch(&proj.id, false);
        let db_estop = Arc::clone(&db);
        *hooked
            .on_viewer_login
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_estop.set_estop(true);
        }));
        let r_estop = sup
            .run_pass(&proj.id, PassTrigger::Tick)
            .await
            .expect("estop during unauth");
        assert_eq!(r_estop.phase, LoopPhase::Stopped);
        assert_eq!(r_estop.stop_reason, Some(StopReason::Estop));
        let st_estop = db.get_factory_project_state(&proj.id).expect("state estop");
        assert_eq!(st_estop["loop"]["state"], "stopped");

        db.set_estop(false).expect("clear estop");
        let db_mode = Arc::clone(&db);
        let pid_mode = proj.id.clone();
        *hooked
            .on_viewer_login
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_mode.set_project_factory_mode_at(&pid_mode, "manual", None, base_ts + 20);
        }));
        let r_mode = sup
            .run_pass(&proj.id, PassTrigger::Tick)
            .await
            .expect("mode downgrade during unauth");
        assert_eq!(r_mode.phase, LoopPhase::Stopped);
        assert_eq!(r_mode.stop_reason, Some(StopReason::ManualOrAssisted));
        let st_mode = db.get_factory_project_state(&proj.id).expect("state mode");
        assert_eq!(st_mode["loop"]["state"], "stopped");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn request_tick_does_not_spawn_task_for_manual_project() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "manual-tick",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.set_project_factory_mode_at(&h.project_id, "manual", None, base_ts + 5)
            .expect("set manual");
        h.supervisor.stop_project_task(&h.project_id);
        assert!(!h.supervisor.has_project_task(&h.project_id));

        h.supervisor.request_tick(&h.project_id).await;
        assert!(!h.supervisor.has_project_task(&h.project_id));
        assert_eq!(h.supervisor.active_project_task_count(), 0);
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum HeldCall {
        ItemLookup,
        WorkerNoticeRaised,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum PassDriver {
        DirectTick,
        ProjectTask,
    }

    async fn switch_factory_off(
        supervisor: Arc<FactorySupervisor>,
        db: Arc<DeskDb>,
        project_id: String,
        at: Timestamp,
    ) -> Result<(), String> {
        let held = supervisor.hold_worker_notices(&project_id).await;
        db.set_project_factory_mode_at(&project_id, "manual", None, at)
            .map_err(|err| err.to_string())?;
        supervisor.retire_manual_project(&project_id, held).await
    }

    struct GatedInbox {
        inner: Arc<FakeInbox>,
        hold: HeldCall,
        armed: AtomicBool,
        entered: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    impl GatedInbox {
        async fn pause_at(&self, call: HeldCall) {
            if self.hold == call && self.armed.swap(false, Ordering::SeqCst) {
                self.entered.notify_one();
                self.release.notified().await;
            }
        }
    }

    impl InboxPort for GatedInbox {
        fn raise<'a>(&'a self, notice: InboxNotice) -> PortFuture<'a, Result<(), PortError>> {
            Box::pin(async move {
                let worker_notice = notice.kind == InboxKind::WorkerNotice;
                let raised = self.inner.raise(notice).await;
                if worker_notice {
                    self.pause_at(HeldCall::WorkerNoticeRaised).await;
                }
                raised
            })
        }

        fn resolve<'a>(
            &'a self,
            project_id: &'a str,
            item_id: &'a str,
        ) -> PortFuture<'a, Result<(), PortError>> {
            self.inner.resolve(project_id, item_id)
        }

        fn open_kind<'a>(
            &'a self,
            project_id: &'a str,
            item_id: &'a str,
        ) -> PortFuture<'a, Result<Option<InboxKind>, PortError>> {
            Box::pin(async move {
                self.pause_at(HeldCall::ItemLookup).await;
                self.inner.open_kind(project_id, item_id).await
            })
        }
    }

    async fn switch_to_manual_while_the_pass_is_held(
        label: &str,
        hold: HeldCall,
        driver: PassDriver,
    ) {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            label,
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.patch_settings_json(&h.data_dir, &json!({ "providers": { "default": "auto" } }))
            .expect("leave the coding worker unselected");
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(761, "maintainer", "Held pass", base_ts + 1),
        );
        let gated = Arc::new(GatedInbox {
            inner: Arc::new(FakeInbox::new()),
            hold,
            armed: AtomicBool::new(true),
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let supervisor = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: gated.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: driver == PassDriver::ProjectTask,
            },
            shutdown_rx,
        );

        let pass = match driver {
            PassDriver::DirectTick => {
                let ticking = Arc::clone(&supervisor);
                let ticked_project = h.project_id.clone();
                Some(tokio::spawn(async move {
                    ticking.run_pass(&ticked_project, PassTrigger::Tick).await
                }))
            }
            PassDriver::ProjectTask => {
                supervisor.request_tick(&h.project_id).await;
                None
            }
        };
        tokio::time::timeout(Duration::from_secs(30), gated.entered.notified())
            .await
            .expect("the pass reaches the held inbox call");

        let mut close = tokio::spawn(switch_factory_off(
            Arc::clone(&supervisor),
            Arc::clone(&h.db),
            h.project_id.clone(),
            base_ts + 20,
        ));
        let closed_early = tokio::time::timeout(Duration::from_millis(500), &mut close).await;
        gated.release.notify_one();
        match closed_early {
            Ok(joined) => joined.expect("close task").expect("close notices"),
            Err(_) => close.await.expect("close task").expect("close notices"),
        }
        if let Some(pass) = pass {
            pass.await.expect("pass task").expect("pass");
        }

        let open = gated.inner.open_notices();
        assert!(
            open.iter()
                .all(|notice| notice.kind != InboxKind::WorkerNotice),
            "{open:?}"
        );
        let row =
            h.db.get_factory_loop_row(&h.project_id)
                .expect("read loop")
                .expect("persisted loop");
        assert_eq!(
            row.loop_data["workerRefusal"],
            Value::Null,
            "{}",
            row.loop_data
        );
        assert_eq!(row.loop_data["mode"], "manual", "{}", row.loop_data);
        assert_eq!(
            row.loop_data["factoryEnabledAt"],
            Value::Null,
            "{}",
            row.loop_data
        );
        assert_eq!(row.loop_data["worker"], Value::Null, "{}", row.loop_data);
    }

    #[tokio::test]
    async fn manual_switch_during_a_notice_raise_leaves_no_worker_notice_open() {
        switch_to_manual_while_the_pass_is_held(
            "manual-mid-raise",
            HeldCall::WorkerNoticeRaised,
            PassDriver::DirectTick,
        )
        .await;
    }

    #[tokio::test]
    async fn manual_switch_before_the_notice_step_raises_no_worker_notice() {
        switch_to_manual_while_the_pass_is_held(
            "manual-before-raise",
            HeldCall::ItemLookup,
            PassDriver::DirectTick,
        )
        .await;
    }

    #[tokio::test]
    async fn manual_switch_does_not_cut_the_project_task_between_raise_and_record() {
        switch_to_manual_while_the_pass_is_held(
            "manual-task-cut",
            HeldCall::WorkerNoticeRaised,
            PassDriver::ProjectTask,
        )
        .await;
    }

    #[test]
    fn is_active_tracked_item_excludes_ignored_and_terminal_stages() {
        let item_for = |data: StageData| ItemState {
            id: "item-stage-check".to_string(),
            issue: IssueRef {
                repo: "acme/demo".to_string(),
                number: 1,
                title: "Stage check".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: 1_764_892_800,
            },
            work_type: Some(WorkType::Chore),
            trust: None,
            last_request_id: None,
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data,
        };
        let pr = PrRef {
            number: 10,
            url: "https://github.com/acme/demo/pull/10".to_string(),
            head_sha: "deadbeef".to_string(),
        };

        let inactive_stages = [
            StageData::Ignored,
            StageData::Merged {
                merge_sha: "deadbeef".to_string(),
            },
            StageData::Reverted { revert_pr: 11 },
            StageData::Rejected {
                reason: RejectedReason::Dismissed,
            },
        ];
        for data in inactive_stages {
            let state = item_for(data);
            assert!(
                !is_active_tracked_item(&state),
                "expected {:?} to be inactive",
                state.stage()
            );
        }

        let active_stages = [
            StageData::Candidate,
            StageData::Queued {
                request_id: "req-1".to_string(),
                resume_required: false,
            },
            StageData::Building {
                request_id: "req-1".to_string(),
                run: None,
            },
            StageData::Verifying {
                substage: af_factory_core::VerifySubstage::Ci,
                run: "run-1".to_string(),
                done_sha: "deadbeef".to_string(),
                pr: Some(pr.clone()),
                gates: None,
                ci_wait_since: None,
            },
            StageData::Ready {
                run: "run-1".to_string(),
                done_sha: "deadbeef".to_string(),
                pr: pr.clone(),
                head_sha: "deadbeef".to_string(),
            },
            StageData::Held {
                reason: HeldReason::NeedsHuman,
                previous: Box::new(af_factory_core::HeldPreviousStage::Ready {
                    run: "run-1".to_string(),
                    done_sha: "deadbeef".to_string(),
                    pr,
                    head_sha: "deadbeef".to_string(),
                }),
            },
            StageData::Watching {
                merge_sha: "deadbeef".to_string(),
                since: 1_764_892_800,
            },
            StageData::Failed {
                code: "aborted".to_string(),
                aborted_by_human: false,
            },
        ];
        for data in active_stages {
            let state = item_for(data);
            assert!(
                is_active_tracked_item(&state),
                "expected {:?} to be active",
                state.stage()
            );
        }
    }

    #[tokio::test]
    async fn non_intake_pass_skips_list_issues_when_only_ignored_items_exist() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "ignored-only-sync",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(51, "stranger", "Untrusted issue", base_ts + 5),
        );

        let r1 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("initial intake pass");
        assert_eq!(r1.intaken_ignored, 1);
        assert_eq!(r1.intaken_queued, 0);
        let items = h.db.list_factory_item_states(&h.project_id).expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].state.stage(), ItemStage::Ignored);

        h.gh.clear_calls();
        h.clock.advance(30);
        let r2 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("non-intake pass with ignored-only item");
        assert!(!r2.gh_calls_attempted);
        assert!(h.gh.calls().is_empty());

        let queued_state = admit_issue(
            "q-52",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 52,
                title: "Active queued issue".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: base_ts + 10,
            },
            true,
            WorkType::Bug,
            Some("req-52".to_string()),
        )
        .expect("admit queued");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &queued_state,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-52".to_string()),
            },
            "2025-12-05T00:01:00Z",
        )
        .expect("insert queued");

        h.gh.clear_calls();
        h.clock.advance(30);
        let r3 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("non-intake pass with active queued item");
        assert!(r3.gh_calls_attempted);
        let list_calls =
            h.gh.calls()
                .iter()
                .filter(|c| matches!(c, GithubCall::ListIssues { .. }))
                .count();
        assert_eq!(list_calls, 1);
    }

    #[tokio::test]
    async fn r2_queued_item_outside_observed_issues_fetches_issue_body_and_skips_closed() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "r2-issue-body-fallback",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let _ = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("prime lastIntakeAt");

        let mut open_snap = sample_issue(401, "maintainer", "Queued outside window", base_ts - 500);
        open_snap.updated_at = base_ts - 500;
        open_snap.body = "Detailed body from github.issue fallback".to_string();
        h.gh.upsert_issue(&h.repo_ref, open_snap.clone());

        let q401 = admit_issue(
            "q-401",
            open_snap.to_issue_ref(&h.repo_ref),
            true,
            WorkType::Bug,
            Some("req-401".to_string()),
        )
        .expect("admit 401");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &q401,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-401".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 401");

        h.gh.clear_calls();
        h.af.clear_calls();
        h.clock.advance(120);
        let r1 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Scheduled)
            .await
            .expect("pass with open fallback");
        assert_eq!(r1.builds_started, 1);
        assert!(
            h.gh.calls()
                .iter()
                .any(|c| matches!(c, GithubCall::Issue { number: 401, .. }))
        );
        let starts: Vec<_> =
            h.af.calls()
                .into_iter()
                .filter_map(|c| match c {
                    AfCallRecord::Start { request, .. } => Some(*request),
                    _ => None,
                })
                .collect();
        assert_eq!(starts.len(), 1);
        assert_eq!(
            starts[0].issue_body.as_deref(),
            Some("Detailed body from github.issue fallback")
        );

        let h2 = setup_harness(
            "r2-issue-closed-fallback",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let _ = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Tick)
            .await
            .expect("prime h2");
        let mut closed_snap =
            sample_issue(402, "maintainer", "Closed outside window", base_ts - 500);
        closed_snap.updated_at = base_ts - 500;
        closed_snap.state = IssueState::Closed;
        h2.gh.upsert_issue(&h2.repo_ref, closed_snap.clone());
        let q402 = admit_issue(
            "q-402",
            closed_snap.to_issue_ref(&h2.repo_ref),
            true,
            WorkType::Bug,
            Some("req-402".to_string()),
        )
        .expect("admit 402");
        h2.db
            .insert_factory_item_from_issue(
                &h2.project_id,
                &q402,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-402".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .expect("insert 402");
        h2.gh.clear_calls();
        h2.af.clear_calls();
        h2.clock.advance(120);
        let r2 = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Scheduled)
            .await
            .expect("pass with closed fallback");
        assert_eq!(r2.builds_started, 0);
        assert_eq!(r2.cleanup_events, 1);
        assert!(
            h2.gh
                .calls()
                .iter()
                .any(|c| matches!(c, GithubCall::Issue { number: 402, .. }))
        );
        assert!(
            !h2.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
        let row402 = h2
            .db
            .get_factory_item_state(&h2.project_id, "q-402")
            .expect("get 402")
            .expect("402 exists");
        assert_eq!(row402.state.stage(), ItemStage::Rejected);

        let mut open403 = sample_issue(403, "maintainer", "Open for unauth test", base_ts - 500);
        open403.updated_at = base_ts - 500;
        h2.gh.upsert_issue(&h2.repo_ref, open403.clone());
        let q403 = admit_issue(
            "q-403",
            open403.to_issue_ref(&h2.repo_ref),
            true,
            WorkType::Bug,
            Some("req-403".to_string()),
        )
        .expect("admit 403");
        h2.db
            .insert_factory_item_from_issue(
                &h2.project_id,
                &q403,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-403".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .expect("insert 403");
        h2.gh.set_issue_error(Some(PortError::GhUnauthenticated(
            None,
            "token expired".to_string(),
        )));
        h2.gh.clear_calls();
        h2.af.clear_calls();
        h2.clock.advance(10);
        let r3 = h2
            .supervisor
            .run_pass(&h2.project_id, PassTrigger::Scheduled)
            .await
            .expect("pass with unauth issue error");
        assert_eq!(r3.builds_started, 0);
        assert!(
            !h2.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
        assert!(h2.supervisor.cached_viewer_login(h2.clock.now()).is_none());
    }

    #[tokio::test]
    async fn r3_transient_viewer_login_error_blocks_start_instead_of_none_issue_body() {
        let base_ts = 1_764_892_800;
        let gh = FakeGithub::new("maintainer");
        gh.set_viewer_login(Err(PortError::CommandFailed {
            code: Some(1),
            message: "transient network error".to_string(),
        }));
        let h = setup_harness("r3-viewer-transient", HostMode::Normal, gh, base_ts);
        let snap = sample_issue(404, "maintainer", "Queued during transient gh", base_ts);
        let q404 = admit_issue(
            "q-404",
            snap.to_issue_ref(&h.repo_ref),
            true,
            WorkType::Bug,
            Some("req-404".to_string()),
        )
        .expect("admit 404");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &q404,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-404".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 404");

        let r = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass with transient viewer_login failure");
        assert_eq!(r.builds_started, 0);
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
        let row404 =
            h.db.get_factory_item_state(&h.project_id, "q-404")
                .expect("get 404")
                .expect("404 exists");
        assert_eq!(row404.state.stage(), ItemStage::Queued);
    }

    #[tokio::test]
    async fn r2_detached_worker_never_initiates_or_starts_queued_item() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "r2-detached-worker-gate",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let (_shutdown_tx, shutdown_rx) = watch::channel(true);
        let detached_attach = AfAttachSupervisor::new(
            h.root.join("home"),
            HostRuntimeState::new(HostMode::Normal).mode_handle(),
            None,
            shutdown_rx,
            crate::features::af_cli::attach::AfAttachConfig::default(),
        );
        h.supervisor.set_attach_supervisor(Some(detached_attach));
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(501, "maintainer", "Blocked while detached", base_ts + 10),
        );

        let r = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass while detached");
        assert!(!r.worker.attached);
        assert_eq!(r.intaken_queued, 1);
        assert_eq!(r.builds_started, 0);
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
        let items = h.db.list_factory_item_states(&h.project_id).expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].state.stage(), ItemStage::Queued);
    }

    #[tokio::test]
    async fn s7_ci_grace_period_red_hold_and_merged_resolve_with_db_inbox() {
        exercise_ready_transition(false, false).await;
    }

    #[tokio::test]
    async fn evidence_for_current_run_required_on_green_and_after_grace() {
        exercise_ready_transition(true, false).await;
        exercise_ready_transition(true, true).await;
    }

    #[tokio::test]
    async fn signed_readiness_blocks_incomplete_exhausted_stale_and_allows_current() {
        exercise_signed_ready_transition(false).await;
        exercise_signed_ready_transition(true).await;
    }

    async fn exercise_signed_ready_transition(green: bool) {
        use super::super::signed_readiness::test_support::{
            ProofSpec, TestSigner, failed_attempt, make_private_dir, make_v2_round, ok_attempt,
            write_policy_and_proof, write_v2_history_and_checkpoint,
        };
        use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, TrustKind};

        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "signed-readiness-gate",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut sup_db = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            shutdown_rx,
        );
        let manual_dir = h.root.join("manual-evidence");
        make_private_dir(&manual_dir);
        let history_root = h.root.join("history-root");
        make_private_dir(&history_root);
        let project_hash = af_review_gate::sha256_hex(h.project_id.as_bytes());
        let signed_dir = h.data_dir.join("verified-projects").join(&project_hash);
        let history_dir = history_root.join(&project_hash);
        make_private_dir(&signed_dir);
        make_private_dir(&history_dir);
        Arc::get_mut(&mut sup_db).unwrap().evidence_root = Some(manual_dir.clone());
        Arc::get_mut(&mut sup_db).unwrap().history_root = Some(history_root);

        let sha_head = "a".repeat(40);
        let sha_base = "f".repeat(40);
        let manifest_sha = "b".repeat(64);
        let issue_snap = sample_issue(701, "maintainer", "Signed #701", base_ts);
        let pr = PrRef {
            number: 701,
            url: "https://github.com/acme/demo/pull/701".to_string(),
            head_sha: sha_head.clone(),
        };
        let report = GateReport {
            passed: true,
            head_sha: sha_head.clone(),
            reviewable_lines: 2,
            reviewable_files: 1,
            protected_paths: vec![],
            diff_integrity: DiffIntegrity::Complete,
            failure_reason: None,
            comment_policy_violations: 0,
            comment_policy_summary: Vec::new(),
        };
        let item = ItemState {
            id: "signed-701".to_string(),
            issue: issue_snap.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-701".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Ci,
                run: "run-701".to_string(),
                done_sha: sha_head.clone(),
                pr: Some(pr),
                gates: Some(report),
                ci_wait_since: Some(base_ts),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-701".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .unwrap();
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), sha_base.clone())),
                number: 701,
                url: "https://github.com/acme/demo/pull/701".to_string(),
                state: PrState::Open,
                head_sha: sha_head.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: if green {
                    CiSnapshot {
                        checks: vec![CiCheckRun {
                            name: "unit".into(),
                            conclusion: CiCheckConclusion::Success,
                        }],
                    }
                } else {
                    CiSnapshot::default()
                },
            },
        );
        let grace_secs =
            i64::try_from(FactoryLimits::default().ci_grace_seconds).expect("ci_grace_seconds");
        h.clock.advance(grace_secs + 5);

        let target =
            af_review_gate::readiness::Target::new(&h.project_id, "run-701", &sha_head).unwrap();
        let manual_manifest = af_review_gate::manifest::build_manifest(
            &af_review_gate::manifest::ManifestBuildInput {
                base_sha: &sha_base,
                range_base_sha: &sha_base,
                head_sha: &sha_head,
                round: 1,
                diff_text: "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-old\n+new\n",
                expected_paths: None,
                diff_truncated: false,
                policy: &Default::default(),
                policy_sha256: None,
            },
        );
        let review = |id: &str| {
            serde_json::json!({"reviewer":{"provider":id,"model":id,"session":id},"head_sha":sha_head,"manifest_sha256":manual_manifest.canonical_sha256(),"round":1,"verdict":"approve","coverage":[{"path":"x.rs","state":{"status":"reviewed"}}]}).to_string()
        };
        let manual_receipt = af_review_gate::readiness::review_pair(
            &manual_manifest,
            [&review("alpha"), &review("beta")],
        )
        .unwrap()
        .receipt(
            af_review_gate::readiness::Target::new(&h.project_id, "run-701", &sha_head).unwrap(),
            1,
            b"execution",
        )
        .unwrap();
        fs::write(target.path(&manual_dir), manual_receipt).unwrap();

        let signer = TestSigner::generate();
        let now = h.clock.now();
        let repo_slug = format!("{}/{}", h.repo_ref.owner, h.repo_ref.name);
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &signed_dir,
            &history_dir,
            ProofSpec {
                repo: &repo_slug,
                branch: "main",
                pr: 701,
                base: &sha_base,
                project: &h.project_id,
                run: "run-701",
                head: &sha_head,
                issued: now - 10,
                round: 1,
                manifest: &manifest_sha,
            },
        );

        let incomplete = make_v2_round(
            1,
            &sha_head,
            &sha_base,
            &manifest_sha,
            "incomplete",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "approve",
                )],
                vec![failed_attempt(
                    1,
                    "s2",
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "timeout",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&signed_dir, &history_dir),
            &h.project_id,
            &repo_slug,
            701,
            2,
            vec![incomplete],
        );
        let mut exhausted = make_v2_round(
            1,
            &sha_head,
            &sha_base,
            &manifest_sha,
            "infra_human_review_required",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "approve",
                )],
                vec![
                    failed_attempt(1, "s2", &sha_head, &sha_base, &manifest_sha, "timeout"),
                    failed_attempt(2, "s3", &sha_head, &sha_base, &manifest_sha, "nonzero_exit"),
                ],
            ],
        );
        exhausted["infraHold"] =
            serde_json::json!({"slot": 1, "attempt": 2, "reason": "nonzero_exit"});
        let stale = make_v2_round(
            1,
            &sha_head,
            &sha_base,
            &"9".repeat(64),
            "passed",
            (
                Some(&sha_base),
                Some(serde_json::json!({ af_review_gate::sha256_hex(b"run-701"): &rid })),
            ),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &sha_head,
                    &sha_base,
                    &"9".repeat(64),
                    "approve",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &sha_head,
                    &sha_base,
                    &"9".repeat(64),
                    "approve",
                )],
            ],
        );

        let repo_dir = PathBuf::from(h.db.get_project(&h.project_id).unwrap().path);
        for (rev, round, expected_err) in [
            (
                3,
                make_v2_round(
                    1,
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "incomplete",
                    (None, None),
                    [
                        vec![ok_attempt(
                            1,
                            "s1",
                            &sha_head,
                            &sha_base,
                            &manifest_sha,
                            "approve",
                        )],
                        vec![failed_attempt(
                            1,
                            "s2",
                            &sha_head,
                            &sha_base,
                            &manifest_sha,
                            "timeout",
                        )],
                    ],
                ),
                "incomplete_round",
            ),
            (4, exhausted, "infra_human_review_required"),
            (5, stale, "stale_history_authorization"),
        ] {
            write_v2_history_and_checkpoint(
                &signer,
                (&signed_dir, &history_dir),
                &h.project_id,
                &repo_slug,
                701,
                rev,
                vec![round],
            );
            let obs = super::super::signed_readiness::Observation {
                repo: repo_slug.clone(),
                pr: 701,
                base: Some(("main".to_string(), sha_base.clone())),
                now: h.clock.now(),
                history_dir: Some(history_dir.clone()),
            };
            assert_eq!(
                obs.check(&signed_dir, &repo_dir, &target),
                Err(expected_err)
            );
            let blocked = sup_db
                .run_pass(&h.project_id, PassTrigger::Tick)
                .await
                .unwrap();
            assert_eq!(blocked.ready_items, 0);
            assert_eq!(
                h.db.get_factory_item_state(&h.project_id, "signed-701")
                    .unwrap()
                    .unwrap()
                    .state
                    .stage(),
                ItemStage::Verifying
            );
            assert_eq!(
                h.db.get_open_factory_inbox_kind(&h.project_id, "signed-701")
                    .unwrap(),
                None
            );
        }

        let current = make_v2_round(
            1,
            &sha_head,
            &sha_base,
            &manifest_sha,
            "passed",
            (
                Some(&sha_base),
                Some(serde_json::json!({ af_review_gate::sha256_hex(b"run-701"): rid })),
            ),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "approve",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&signed_dir, &history_dir),
            &h.project_id,
            &repo_slug,
            701,
            6,
            vec![current],
        );
        let ready = sup_db
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(ready.ready_items, 1);
        assert_eq!(
            h.db.get_factory_item_state(&h.project_id, "signed-701")
                .unwrap()
                .unwrap()
                .state
                .stage(),
            ItemStage::Ready
        );
        assert_eq!(
            h.db.get_open_factory_inbox_kind(&h.project_id, "signed-701")
                .unwrap(),
            Some(InboxKind::ReadyToMerge)
        );
        let revoked = make_v2_round(
            1,
            &sha_head,
            &sha_base,
            &manifest_sha,
            "verification_failed",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "approve",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &sha_head,
                    &sha_base,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&signed_dir, &history_dir),
            &h.project_id,
            &repo_slug,
            701,
            7,
            vec![revoked],
        );
        let reverted = sup_db
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(reverted.ready_items, 0);
        assert_eq!(
            h.db.get_factory_item_state(&h.project_id, "signed-701")
                .unwrap()
                .unwrap()
                .state
                .stage(),
            ItemStage::Verifying
        );
        assert_eq!(
            h.db.get_open_factory_inbox_kind(&h.project_id, "signed-701")
                .unwrap(),
            None
        );
    }

    async fn exercise_ready_transition(enforce: bool, green: bool) {
        use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, TrustKind};

        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "s7-ci-and-db-inbox",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut sup_db = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            shutdown_rx,
        );

        let dir = h.root.join("evidence");
        fs::create_dir(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        Arc::get_mut(&mut sup_db).unwrap().evidence_root = enforce.then(|| dir.clone());
        let seed_ci = |num: u64, sha: &str, ci: CiSnapshot| {
            let issue_snap = sample_issue(num, "maintainer", &format!("Item #{num}"), base_ts);
            let pr = PrRef {
                number: num,
                url: format!("https://github.com/acme/demo/pull/{num}"),
                head_sha: sha.to_string(),
            };
            let report = GateReport {
                passed: true,
                head_sha: sha.to_string(),
                reviewable_lines: 2,
                reviewable_files: 1,
                protected_paths: vec![],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: None,
                comment_policy_violations: 0,
                comment_policy_summary: Vec::new(),
            };
            let item = ItemState {
                id: format!("s7-{num}"),
                issue: issue_snap.to_issue_ref(&h.repo_ref),
                work_type: Some(WorkType::Bug),
                trust: Some(TrustKind::Trusted),
                last_request_id: Some(format!("req-{num}")),
                protected_touched: false,
                retry_count: 0,
                fix_attempts: 0,
                revise_feedback: None,
                previous_prs: Vec::new(),
                previous_runs: Vec::new(),
                spec_approval: None,
                provider: None,
                post_merge: None,
                data: StageData::Verifying {
                    substage: VerifySubstage::Ci,
                    run: format!("run-{num}"),
                    done_sha: sha.to_string(),
                    pr: Some(pr),
                    gates: Some(report),
                    ci_wait_since: Some(base_ts),
                },
            };
            h.db.insert_factory_item_from_issue(
                &h.project_id,
                &item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some(format!("req-{num}")),
                },
                "2025-12-05T00:00:00Z",
            )
            .expect("seed ci item");
            h.gh.upsert_pr(
                &h.repo_ref,
                PrSnapshot {
                    base: None,
                    number: num,
                    url: format!("https://github.com/acme/demo/pull/{num}"),
                    state: PrState::Open,
                    head_sha: sha.to_string(),
                    merge_sha: None,
                    mergeable: crate::factory::ports::PrMergeable::Mergeable,
                    checks: ci,
                },
            );
        };

        let sha_grace = "a".repeat(40);
        let sha_red = "b".repeat(40);
        seed_ci(
            601,
            &sha_grace,
            if green {
                CiSnapshot {
                    checks: vec![CiCheckRun {
                        name: "unit".into(),
                        conclusion: CiCheckConclusion::Success,
                    }],
                }
            } else {
                CiSnapshot::default()
            },
        );
        seed_ci(
            602,
            &sha_red,
            CiSnapshot {
                checks: vec![CiCheckRun {
                    name: "unit".to_string(),
                    conclusion: CiCheckConclusion::Failure,
                }],
            },
        );

        let r1 = sup_db
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 1");
        assert_eq!(r1.ready_items, 0);
        assert_eq!(r1.inbox_raised, 1);
        let row_grace_1 =
            h.db.get_factory_item_state(&h.project_id, "s7-601")
                .expect("get 601")
                .expect("601 exists");
        assert_eq!(row_grace_1.state.stage(), ItemStage::Verifying);
        let row_red =
            h.db.get_factory_item_state(&h.project_id, "s7-602")
                .expect("get 602")
                .expect("602 exists");
        assert!(matches!(
            row_red.state.data,
            StageData::Held {
                reason: HeldReason::CiRed,
                ..
            }
        ));
        assert_eq!(
            h.db.get_open_factory_inbox_kind(&h.project_id, "s7-602")
                .expect("open 602"),
            Some(InboxKind::Held {
                reason: HeldReason::CiRed
            })
        );

        let grace_secs =
            i64::try_from(FactoryLimits::default().ci_grace_seconds).expect("ci_grace_seconds");
        h.clock.advance(grace_secs + 5);
        if enforce {
            use af_review_gate::manifest::{ManifestBuildInput, build_manifest};
            use af_review_gate::readiness::{Target, review_pair};
            let manifest = build_manifest(&ManifestBuildInput {
                base_sha: &"b".repeat(40),
                range_base_sha: &"b".repeat(40),
                head_sha: &sha_grace,
                round: 1,
                diff_text: "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-old\n+new\n",
                expected_paths: None,
                diff_truncated: false,
                policy: &Default::default(),
                policy_sha256: None,
            });
            let review = |id: &str| {
                serde_json::json!({"reviewer":{"provider":id,"model":id,"session":id},"head_sha":sha_grace,"manifest_sha256":manifest.canonical_sha256(),"round":1,"verdict":"approve","coverage":[{"path":"x.rs","state":{"status":"reviewed"}}]}).to_string()
            };
            let target = |run: &str| Target::new(&h.project_id, run, &sha_grace).unwrap();
            let receipt = |run: &str| {
                review_pair(&manifest, [&review("alpha"), &review("beta")])
                    .unwrap()
                    .receipt(target(run), 1, b"execution")
                    .unwrap()
            };
            let path = target("run-601").path(&dir);
            for raw in [None, Some(b"{}".to_vec()), Some(receipt("run-602"))] {
                if let Some(bytes) = raw {
                    fs::write(&path, bytes).unwrap();
                }
                let blocked = sup_db
                    .run_pass(&h.project_id, PassTrigger::Tick)
                    .await
                    .unwrap();
                assert_eq!(blocked.ready_items, 0);
                assert_eq!(
                    h.db.get_factory_item_state(&h.project_id, "s7-601")
                        .unwrap()
                        .unwrap()
                        .state
                        .stage(),
                    ItemStage::Verifying
                );
                assert_eq!(
                    h.db.get_open_factory_inbox_kind(&h.project_id, "s7-601")
                        .unwrap(),
                    None
                );
            }
            fs::write(&path, receipt("run-601")).unwrap();
        }
        let r2 = sup_db
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 2");
        assert_eq!(r2.ready_items, 1);
        assert_eq!(r2.inbox_raised, 1);
        let row_ready =
            h.db.get_factory_item_state(&h.project_id, "s7-601")
                .expect("get 601")
                .expect("601 exists");
        assert_eq!(row_ready.state.stage(), ItemStage::Ready);
        assert_eq!(
            h.db.get_open_factory_inbox_kind(&h.project_id, "s7-601")
                .expect("open 601"),
            Some(InboxKind::ReadyToMerge)
        );
        let open_rows =
            h.db.list_inbox(Some("open"), Some(&h.project_id), 20)
                .expect("list inbox");
        assert!(
            open_rows
                .iter()
                .any(|row| row.item_id.as_deref() == Some("s7-601")
                    && row.title.contains("병합 대기"))
        );

        let mut closed_601 = sample_issue(601, "maintainer", "Item #601", base_ts);
        closed_601.state = IssueState::Closed;
        h.gh.upsert_issue(&h.repo_ref, closed_601);
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: None,
                number: 601,
                url: "https://github.com/acme/demo/pull/601".to_string(),
                state: PrState::Merged,
                head_sha: sha_grace.clone(),
                merge_sha: Some(MERGE_SHA.to_string()),
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        let r3 = sup_db
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass 3");
        assert_eq!(r3.cleanup_events, 1);
        assert_eq!(r3.inbox_resolved, 1);
        let row_merged =
            h.db.get_factory_item_state(&h.project_id, "s7-601")
                .expect("get 601")
                .expect("601 exists");
        assert_eq!(row_merged.state.stage(), ItemStage::Merged);
        assert_eq!(
            h.db.get_open_factory_inbox_kind(&h.project_id, "s7-601")
                .expect("closed 601"),
            None
        );
        let events_601 =
            h.db.list_factory_item_events(&h.project_id, "s7-601")
                .expect("events 601");
        assert!(
            !events_601
                .iter()
                .any(|(_, ev, _)| ev.get("type").and_then(Value::as_str)
                    == Some("issue_closed_observed"))
        );
    }

    struct StopOnMissingDiffAf {
        inner: FakeAf,
        db: Arc<DeskDb>,
        project_id: String,
        diff_called: Arc<AtomicBool>,
    }

    impl AfPort for StopOnMissingDiffAf {
        fn board<'a>(
            &'a self,
            project: &'a ProjectRef,
        ) -> PortFuture<'a, Result<BoardSnapshot, PortError>> {
            self.inner.board(project)
        }

        fn cost_since<'a>(
            &'a self,
            project: &'a ProjectRef,
            since: Timestamp,
        ) -> PortFuture<'a, Result<crate::factory::ports::CostSnapshot, PortError>> {
            self.inner.cost_since(project, since)
        }

        fn cost_run<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<crate::factory::ports::CostSnapshot, PortError>> {
            self.inner.cost_run(project, run)
        }

        fn start<'a>(
            &'a self,
            project: &'a ProjectRef,
            req: StartRequest,
        ) -> PortFuture<'a, Result<StartOutcome, PortError>> {
            self.inner.start(project, req)
        }

        fn run_done_sha<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<DoneSha, PortError>> {
            self.inner.run_done_sha(project, run)
        }

        fn publish<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<crate::factory::ports::PublishOutcome, PortError>> {
            self.inner.publish(project, run)
        }

        fn abort<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
            cause: af_factory_core::AbortCause,
        ) -> PortFuture<'a, Result<AbortOutcome, PortError>> {
            self.inner.abort(project, run, cause)
        }

        fn diff<'a>(
            &'a self,
            _project: &'a ProjectRef,
            _base: &'a str,
            head_sha: &'a str,
        ) -> PortFuture<'a, Result<String, PortError>> {
            let db = Arc::clone(&self.db);
            let project_id = self.project_id.clone();
            let diff_called = Arc::clone(&self.diff_called);
            let head = head_sha.to_string();
            Box::pin(async move {
                diff_called.store(true, Ordering::SeqCst);
                let _ = db.set_project_kill_switch(&project_id, true);
                Err(PortError::NotFound(format!(
                    "local commit missing for diff head {head}"
                )))
            })
        }
    }

    #[tokio::test]
    async fn s7b_mid_pass_stop_aborts_before_persisting_missing_diff_hold() {
        use af_factory_core::TrustKind;

        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "s7b-mid-pass-not-found",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let vision_dir = h.root.join("repo").join(".agent-flow");
        fs::create_dir_all(&vision_dir).expect("mkdir .agent-flow");
        fs::write(vision_dir.join("VISION.md"), "# Goals\n- Safe gates\n")
            .expect("write VISION.md");
        let sha = "a".repeat(40);
        let issue_snap = sample_issue(701, "maintainer", "Missing diff stop test", base_ts);
        let item = ItemState {
            id: "s7b-701".to_string(),
            issue: issue_snap.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-701".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Gates,
                run: "run-701".to_string(),
                done_sha: sha.clone(),
                pr: Some(PrRef {
                    number: 701,
                    url: "https://github.com/acme/demo/pull/701".to_string(),
                    head_sha: sha.clone(),
                }),
                gates: None,
                ci_wait_since: None,
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-701".to_string()),
            },
            "2026-12-06T00:00:00Z",
        )
        .expect("insert 701");
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: None,
                number: 701,
                url: "https://github.com/acme/demo/pull/701".to_string(),
                state: PrState::Open,
                head_sha: sha,
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );

        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let diff_called = Arc::new(AtomicBool::new(false));
        let af_wrapper: Arc<dyn AfPort> = Arc::new(StopOnMissingDiffAf {
            inner: FakeAf::new(),
            db: Arc::clone(&h.db),
            project_id: h.project_id.clone(),
            diff_called: Arc::clone(&diff_called),
        });
        let sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: af_wrapper,
                clock: h.clock.clone(),
                inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            shutdown_rx,
        );

        let r = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass");
        assert!(diff_called.load(Ordering::SeqCst), "af.diff must be called");
        assert_eq!(r.stop_reason, Some(StopReason::ProjectKillSwitch));
        assert_eq!(r.gates_evaluated, 0);
        let row =
            h.db.get_factory_item_state(&h.project_id, "s7b-701")
                .expect("get 701")
                .expect("exists");
        assert!(matches!(
            row.state.data,
            StageData::Verifying {
                substage: VerifySubstage::Gates,
                ..
            }
        ));
        let reports =
            h.db.list_factory_review_gate_reports(&h.project_id, "s7b-701")
                .expect("reports");
        assert!(
            reports.is_empty(),
            "mid-pass stop on NotFound must abort before persisting fail-closed GateReport"
        );
    }

    #[tokio::test]
    async fn ready_revoked_proof_mid_pass_stop_keeps_ready_until_resumed() {
        use super::super::signed_readiness::test_support::make_private_dir;

        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "ready-revoked-proof-stop",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            shutdown_rx,
        );

        let history_root = h.root.join("history-root");
        make_private_dir(&history_root);
        let project_hash = af_review_gate::sha256_hex(h.project_id.as_bytes());
        let signed_dir = h.data_dir.join("verified-projects").join(&project_hash);
        let history_dir = history_root.join(&project_hash);
        make_private_dir(&signed_dir);
        make_private_dir(&history_dir);

        let hook_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stop_once = Arc::new(AtomicBool::new(true));
        let db_for_hook = Arc::clone(&h.db);
        let project_id_for_hook = h.project_id.clone();
        let hook_calls_ref = Arc::clone(&hook_calls);
        let stop_once_ref = Arc::clone(&stop_once);
        {
            let sup_mut = Arc::get_mut(&mut sup).expect("unique supervisor");
            sup_mut.history_root = Some(history_root);
            sup_mut.on_test_hook = Some(Arc::new(move |stage| {
                if stage != "readiness" {
                    return;
                }
                hook_calls_ref.fetch_add(1, Ordering::SeqCst);
                if stop_once_ref.swap(false, Ordering::SeqCst) {
                    let _ = db_for_hook.set_project_kill_switch(&project_id_for_hook, true);
                }
            }));
        }

        let sha_head = "a".repeat(40);
        let sha_base = "f".repeat(40);
        let issue_snap = sample_issue(702, "maintainer", "Ready revoked proof stop", base_ts);
        let pr = PrRef {
            number: 702,
            url: "https://github.com/acme/demo/pull/702".to_string(),
            head_sha: sha_head.clone(),
        };
        let item = ItemState {
            id: "ready-stop-702".to_string(),
            issue: issue_snap.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-702".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Ready {
                run: "run-702".to_string(),
                done_sha: sha_head.clone(),
                pr,
                head_sha: sha_head.clone(),
            },
        };
        let inserted =
            h.db.insert_factory_item_from_issue(
                &h.project_id,
                &item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-702".to_string()),
                },
                "2026-12-06T00:00:00Z",
            )
            .expect("insert 702");
        let initial_rev = inserted.rev;
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), sha_base)),
                number: 702,
                url: "https://github.com/acme/demo/pull/702".to_string(),
                state: PrState::Open,
                head_sha: sha_head,
                merge_sha: None,
                mergeable: PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );

        let r1 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("first pass");
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
        assert_eq!(r1.phase, LoopPhase::Stopped);
        assert_eq!(r1.stop_reason, Some(StopReason::ProjectKillSwitch));
        let row1 =
            h.db.get_factory_item_state(&h.project_id, "ready-stop-702")
                .expect("get 702 after stop")
                .expect("item 702 exists");
        assert_eq!(row1.rev, initial_rev);
        assert!(matches!(row1.state.data, StageData::Ready { .. }));
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
        let loop1 =
            h.db.get_factory_loop_row(&h.project_id)
                .expect("get loop row")
                .expect("loop row exists");
        assert!(loop1.loop_data.get("lastError").is_none_or(Value::is_null));

        h.db.set_project_kill_switch(&h.project_id, false)
            .expect("clear kill switch");
        let r2 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("second pass");
        assert_eq!(hook_calls.load(Ordering::SeqCst), 2);
        assert_eq!(r2.stop_reason, None);
        let row2 =
            h.db.get_factory_item_state(&h.project_id, "ready-stop-702")
                .expect("get 702 after resume")
                .expect("item 702 exists");
        assert_eq!(row2.rev, initial_rev + 1);
        assert!(matches!(
            row2.state.data,
            StageData::Verifying {
                substage: VerifySubstage::Gates,
                ..
            }
        ));
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
    }

    #[tokio::test]
    async fn gates_comment_policy_mid_pass_stop_keeps_gates_until_resumed() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "gates-comment-policy-stop",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let vision_dir = h.root.join("repo").join(".agent-flow");
        fs::create_dir_all(&vision_dir).expect("mkdir .agent-flow");
        fs::write(vision_dir.join("VISION.md"), "# Goals\n- Safe gates\n")
            .expect("write VISION.md");
        let proj =
            h.db.update_project(&h.project_id, &json!({ "noCommentPolicy": true }))
                .expect("enable noCommentPolicy");
        let base_branch = proj
            .default_branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("main");

        let sha_head = "a".repeat(40);
        let sha_base = "f".repeat(40);
        let diff_text = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn f() -> u8 { 1 }\n+pub fn f() -> u8 { 2 }\n";
        h.af.set_diff(
            &h.project_id,
            base_branch,
            &sha_head,
            Ok(diff_text.to_string()),
        );

        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            shutdown_rx,
        );

        let hook_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stop_once = Arc::new(AtomicBool::new(true));
        let db_for_hook = Arc::clone(&h.db);
        let project_id_for_hook = h.project_id.clone();
        let hook_calls_ref = Arc::clone(&hook_calls);
        let stop_once_ref = Arc::clone(&stop_once);
        Arc::get_mut(&mut sup)
            .expect("unique supervisor")
            .on_test_hook = Some(Arc::new(move |stage| {
            if stage != "comment_policy" {
                return;
            }
            hook_calls_ref.fetch_add(1, Ordering::SeqCst);
            if stop_once_ref.swap(false, Ordering::SeqCst) {
                let _ = db_for_hook.set_project_kill_switch(&project_id_for_hook, true);
            }
        }));

        let issue_snap = sample_issue(703, "maintainer", "Gates comment policy stop", base_ts);
        let item = ItemState {
            id: "gates-stop-703".to_string(),
            issue: issue_snap.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-703".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Gates,
                run: "run-703".to_string(),
                done_sha: sha_head.clone(),
                pr: Some(PrRef {
                    number: 703,
                    url: "https://github.com/acme/demo/pull/703".to_string(),
                    head_sha: sha_head.clone(),
                }),
                gates: None,
                ci_wait_since: None,
            },
        };
        let inserted =
            h.db.insert_factory_item_from_issue(
                &h.project_id,
                &item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-703".to_string()),
                },
                "2026-12-06T00:00:00Z",
            )
            .expect("insert 703");
        let initial_rev = inserted.rev;
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: Some((base_branch.to_string(), sha_base)),
                number: 703,
                url: "https://github.com/acme/demo/pull/703".to_string(),
                state: PrState::Open,
                head_sha: sha_head,
                merge_sha: None,
                mergeable: PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );

        let r1 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("first pass");
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
        assert_eq!(r1.phase, LoopPhase::Stopped);
        assert_eq!(r1.stop_reason, Some(StopReason::ProjectKillSwitch));
        assert_eq!(r1.gates_evaluated, 0);
        let row1 =
            h.db.get_factory_item_state(&h.project_id, "gates-stop-703")
                .expect("get 703 after stop")
                .expect("item 703 exists");
        assert_eq!(row1.rev, initial_rev);
        assert!(matches!(
            row1.state.data,
            StageData::Verifying {
                substage: VerifySubstage::Gates,
                ..
            }
        ));
        let reports1 =
            h.db.list_factory_review_gate_reports(&h.project_id, "gates-stop-703")
                .expect("reports after stop");
        assert!(reports1.is_empty());
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );

        h.db.set_project_kill_switch(&h.project_id, false)
            .expect("clear kill switch");
        let r2 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("second pass");
        assert_eq!(hook_calls.load(Ordering::SeqCst), 2);
        assert_eq!(r2.stop_reason, None);
        assert_eq!(r2.gates_evaluated, 1);
        let reports2 =
            h.db.list_factory_review_gate_reports(&h.project_id, "gates-stop-703")
                .expect("reports after resume");
        assert_eq!(reports2.len(), 1);
        let row2 =
            h.db.get_factory_item_state(&h.project_id, "gates-stop-703")
                .expect("get 703 after resume")
                .expect("item 703 exists");
        assert_eq!(row2.rev, initial_rev + 1);
        assert!(matches!(
            row2.state.data,
            StageData::Verifying {
                substage: VerifySubstage::Ci,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn safety_mid_pass_kill_switch_aborts_unpublished_build_in_same_pass() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-mid-pass-ks",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let item_state = ItemState {
            id: "ks-mid-item".to_string(),
            issue: IssueRef {
                repo: "acme/demo".to_string(),
                number: 901,
                title: "Mid pass KS".to_string(),
                author: "maintainer".to_string(),
                labels: Vec::new(),
                created_at: base_ts,
            },
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-901".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Building {
                request_id: "req-901".to_string(),
                run: Some("run-901".to_string()),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &item_state,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-901".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert");
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    provider: None,
                    run: RunId::new("run-901"),
                    origin: Some("issue:901".to_string()),
                    request_id: Some("req-901".to_string()),
                    desired: BoardRunDesired::Live,
                    waiting: WaitingKind::None,
                    card_state: "WORKING".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                }],
                requests: vec![],
                prs: vec![],
                on_hold: false,
                capacity: None,
            }),
        );

        let hooked_gh = Arc::new(HookedGithub {
            inner: Arc::clone(&h.gh),
            on_viewer_login: Mutex::new(None),
            on_list_issues: Mutex::new(None),
        });
        let db_cb = Arc::clone(&h.db);
        let pid_cb = h.project_id.clone();
        *hooked_gh
            .on_viewer_login
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_cb.set_project_kill_switch(&pid_cb, true);
        }));

        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: hooked_gh,
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: h.inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );

        let report = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("mid pass ks");
        assert_eq!(report.phase, LoopPhase::Stopped);
        assert_eq!(report.stop_reason, Some(StopReason::ProjectKillSwitch));
        assert_eq!(report.aborted_runs, 1);
        assert!(h.af.calls().iter().any(|c| matches!(
            c,
            AfCallRecord::Abort {
                run,
                cause: af_factory_core::AbortCause::User,
                ..
            } if run.0 == "run-901"
        )));
        let updated =
            h.db.get_factory_item_state(&h.project_id, "ks-mid-item")
                .expect("get")
                .expect("exists");
        assert!(matches!(
            updated.state.data,
            StageData::Queued {
                resume_required: true,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn safety_cost_unavailable_fails_closed_without_guessing_spend_today() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-cost-unknown",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "idle",
            &json!({
                "currentDay": "2025-12-05",
                "spendToday": 7.25,
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("seed spendToday");
        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(902, "maintainer", "Blocked when cost unknown", base_ts + 5),
        );
        h.af.set_cost(
            &h.project_id,
            Ok(crate::factory::ports::CostSnapshot::unknown(
                base_ts,
                "usd_missing",
            )),
        );

        let r1 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("unknown cost pass");
        assert_eq!(r1.builds_started, 0);
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
        let st1 = h.db.get_factory_project_state(&h.project_id).expect("st1");
        assert_eq!(st1["loop"]["loop"]["spendToday"], 7.25);

        h.af.set_cost(
            &h.project_id,
            Err(PortError::CommandFailed {
                code: Some(2),
                message: "ledger changed".to_string(),
            }),
        );
        let r2 = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("error cost pass");
        assert_eq!(r2.builds_started, 0);
        let st2 = h.db.get_factory_project_state(&h.project_id).expect("st2");
        assert_eq!(st2["loop"]["loop"]["spendToday"], 7.25);
    }

    #[tokio::test]
    async fn safety_crash_recovery_unattached_build_checks_cost_and_fails_closed() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-recovery-cost",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 10.0, "maxConcurrentBuilds": 2 })),
            base_ts,
        )
        .expect("limits");
        let issue = sample_issue(910, "maintainer", "Crash recovery cost guard", base_ts);
        let recovery_item = ItemState {
            id: "recovery-910".to_string(),
            issue: issue.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-910".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Building {
                request_id: "req-910".to_string(),
                run: None,
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &recovery_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-910".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert recovery item");

        h.af.set_cost(
            &h.project_id,
            Ok(crate::factory::ports::CostSnapshot::unknown(
                base_ts,
                "usd_missing",
            )),
        );
        let r_unk = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("unknown cost recovery pass");
        assert_eq!(r_unk.builds_started, 0);
        assert!(
            h.af.calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::CostSince { .. })),
            "unattached crash recovery build must check cost_since"
        );
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );

        h.af.clear_calls();
        h.af.set_cost(
            &h.project_id,
            Err(PortError::CommandFailed {
                code: Some(2),
                message: "cost failed".to_string(),
            }),
        );
        let r_err = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("error cost recovery pass");
        assert_eq!(r_err.builds_started, 0);
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );

        h.af.clear_calls();
        h.af.set_cost(
            &h.project_id,
            Ok(crate::factory::ports::CostSnapshot::known(
                base_ts,
                12.0,
                std::collections::BTreeMap::new(),
            )),
        );
        let r_exceeded = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("exceeded budget recovery pass");
        assert_eq!(r_exceeded.phase, LoopPhase::Paused);
        assert_eq!(r_exceeded.builds_started, 0);
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
        let st =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state");
        assert_eq!(st["loop"]["state"], "paused");
        assert_eq!(st["loop"]["loop"]["pausedReason"], "daily_budget");
    }

    struct StopOnCostSinceAf {
        inner: Arc<FakeAf>,
        db: Arc<DeskDb>,
    }

    impl AfPort for StopOnCostSinceAf {
        fn board<'a>(
            &'a self,
            project: &'a ProjectRef,
        ) -> PortFuture<'a, Result<BoardSnapshot, PortError>> {
            self.inner.board(project)
        }

        fn run_done_sha<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<DoneSha, PortError>> {
            self.inner.run_done_sha(project, run)
        }

        fn cost_since<'a>(
            &'a self,
            project: &'a ProjectRef,
            since: Timestamp,
        ) -> PortFuture<'a, Result<crate::factory::ports::CostSnapshot, PortError>> {
            let db = Arc::clone(&self.db);
            let inner = Arc::clone(&self.inner);
            let project_owned = project.clone();
            Box::pin(async move {
                let res = inner.cost_since(&project_owned, since).await;
                let _ = db.set_estop(true);
                res
            })
        }

        fn cost_run<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<crate::factory::ports::CostSnapshot, PortError>> {
            self.inner.cost_run(project, run)
        }

        fn start<'a>(
            &'a self,
            project: &'a ProjectRef,
            req: StartRequest,
        ) -> PortFuture<'a, Result<StartOutcome, PortError>> {
            self.inner.start(project, req)
        }

        fn publish<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<crate::factory::ports::PublishOutcome, PortError>> {
            self.inner.publish(project, run)
        }

        fn abort<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
            cause: af_factory_core::AbortCause,
        ) -> PortFuture<'a, Result<AbortOutcome, PortError>> {
            self.inner.abort(project, run, cause)
        }

        fn diff<'a>(
            &'a self,
            project: &'a ProjectRef,
            base: &'a str,
            head_sha: &'a str,
        ) -> PortFuture<'a, Result<String, PortError>> {
            self.inner.diff(project, base, head_sha)
        }
    }

    #[tokio::test]
    async fn safety_mid_pass_stop_preserves_committed_failure_and_pause_reason() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-mid-stop-failures",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({
                "dailyBudgetUsd": 50.0,
                "itemBudgetUsd": 20.0,
                "consecutiveFailureLimit": 1,
                "maxConcurrentBuilds": 2
            })),
            base_ts,
        )
        .expect("limits");

        let sha = "a".repeat(40);
        let fail_issue = sample_issue(920, "maintainer", "Aborted run before estop", base_ts);
        let fail_item = ItemState {
            id: "fail-920".to_string(),
            issue: fail_issue.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-920".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Building {
                request_id: "req-920".to_string(),
                run: Some("run-920".to_string()),
            },
        };
        let hold_issue = sample_issue(
            921,
            "maintainer",
            "Second item triggers cost_since",
            base_ts,
        );
        let hold_item = ItemState {
            id: "verify-921".to_string(),
            issue: hold_issue.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-921".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Gates,
                run: "run-921".to_string(),
                done_sha: sha.clone(),
                pr: Some(PrRef {
                    number: 921,
                    url: "https://github.com/acme/demo/pull/921".to_string(),
                    head_sha: sha.clone(),
                }),
                gates: None,
                ci_wait_since: None,
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &fail_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-920".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 920");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &hold_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-921".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 921");
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: None,
                number: 921,
                url: "https://github.com/acme/demo/pull/921".to_string(),
                state: PrState::Open,
                head_sha: sha,
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    provider: None,
                    run: RunId::new("run-920"),
                    origin: Some(format!("issue:{}#920", h.repo_ref.slug())),
                    request_id: Some("req-920".to_string()),
                    desired: BoardRunDesired::Aborted,
                    waiting: WaitingKind::None,
                    card_state: "CANCELLED".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                }],
                requests: Vec::new(),
                prs: Vec::new(),
                ..BoardSnapshot::default()
            }),
        );

        let af_wrapper: Arc<dyn AfPort> = Arc::new(StopOnCostSinceAf {
            inner: Arc::clone(&h.af),
            db: Arc::clone(&h.db),
        });
        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: af_wrapper,
                clock: h.clock.clone(),
                inbox: h.inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );
        let report = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("mid-pass estop after failure");
        assert_eq!(report.phase, LoopPhase::Stopped);
        assert_eq!(report.stop_reason, Some(StopReason::Estop));
        let st =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state");
        assert_eq!(st["loop"]["state"], "stopped");
        assert_eq!(st["loop"]["loop"]["reason"], "estop");
        assert_eq!(st["loop"]["loop"]["consecutiveFailures"], 1);
        assert_eq!(st["loop"]["loop"]["pausedReason"], "failures");
    }

    #[tokio::test]
    async fn safety_concurrent_resume_not_clobbered_by_inflight_pass() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-concurrent-resume",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 3,
                "currentDay": "2025-12-05",
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("seed failures pause");

        let hooked = Arc::new(HookedGithub {
            inner: Arc::clone(&h.gh),
            on_viewer_login: Mutex::new(None),
            on_list_issues: Mutex::new(None),
        });
        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: hooked.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: h.inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );

        let db_cb = Arc::clone(&h.db);
        let sup_cb = Arc::clone(&sup);
        let pid_cb = h.project_id.clone();
        *hooked
            .on_viewer_login
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_cb.resume_project_factory(&pid_cb);
            sup_cb.mark_project_resumed(&pid_cb);
        }));

        let r1 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("concurrent resume with mark");
        assert_eq!(r1.phase, LoopPhase::Idle);
        let st1 = h.db.get_factory_project_state(&h.project_id).expect("st1");
        assert_eq!(st1["loop"]["state"], "idle");
        assert_eq!(st1["loop"]["loop"]["pausedReason"], Value::Null);
        assert_eq!(st1["loop"]["loop"]["consecutiveFailures"], 0);

        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 3
            }),
        )
        .expect("reseed failures pause");
        sup.clear_viewer_login_cache();
        let db_only = Arc::clone(&h.db);
        let pid_only = h.project_id.clone();
        *hooked
            .on_viewer_login
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_only.resume_project_factory(&pid_only);
        }));
        let r2 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("concurrent db-only resume");
        assert_eq!(r2.phase, LoopPhase::Idle);
        let st2 = h.db.get_factory_project_state(&h.project_id).expect("st2");
        assert_eq!(st2["loop"]["state"], "idle");
        assert_eq!(st2["loop"]["loop"]["pausedReason"], Value::Null);
        assert_eq!(st2["loop"]["loop"]["consecutiveFailures"], 0);
    }

    #[test]
    fn safety_record_success_does_not_reset_streak_at_or_above_limit() {
        let limits = FactoryLimits {
            consecutive_failure_limit: 3,
            ..FactoryLimits::default()
        };
        let mut at_limit = LoopState {
            mode: AutonomyMode::SoftwareFactory,
            enabled: true,
            global_kill_switch: false,
            project_kill_switch: false,
            boot_hold: false,
            estop: false,
            paused_reason: Some(PauseReason::DailyBudget),
            current_day: LocalDay::new("2025-12-05"),
            spend_today_usd: 15.0,
            consecutive_failures: 3,
            active_builds: 0,
            open_prs: 0,
        };
        assert!(!can_reset_failure_streak(&at_limit, &limits));
        at_limit.paused_reason = None;
        assert!(!can_reset_failure_streak(&at_limit, &limits));
        at_limit.consecutive_failures = 2;
        assert!(can_reset_failure_streak(&at_limit, &limits));
    }

    struct HookedAf {
        inner: Arc<FakeAf>,
        on_cost_since: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        on_abort: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl HookedAf {
        pub fn new(inner: Arc<FakeAf>) -> Self {
            Self {
                inner,
                on_cost_since: Mutex::new(None),
                on_abort: Mutex::new(None),
            }
        }
    }

    impl AfPort for HookedAf {
        fn board<'a>(
            &'a self,
            project: &'a ProjectRef,
        ) -> PortFuture<'a, Result<BoardSnapshot, PortError>> {
            self.inner.board(project)
        }

        fn run_done_sha<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<DoneSha, PortError>> {
            self.inner.run_done_sha(project, run)
        }

        fn cost_since<'a>(
            &'a self,
            project: &'a ProjectRef,
            since: Timestamp,
        ) -> PortFuture<'a, Result<crate::factory::ports::CostSnapshot, PortError>> {
            let hook = self
                .on_cost_since
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            let inner = Arc::clone(&self.inner);
            let project_owned = project.clone();
            Box::pin(async move {
                let res = inner.cost_since(&project_owned, since).await;
                if let Some(cb) = hook {
                    cb();
                }
                res
            })
        }

        fn cost_run<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<crate::factory::ports::CostSnapshot, PortError>> {
            self.inner.cost_run(project, run)
        }

        fn start<'a>(
            &'a self,
            project: &'a ProjectRef,
            req: StartRequest,
        ) -> PortFuture<'a, Result<StartOutcome, PortError>> {
            self.inner.start(project, req)
        }

        fn publish<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
        ) -> PortFuture<'a, Result<crate::factory::ports::PublishOutcome, PortError>> {
            self.inner.publish(project, run)
        }

        fn abort<'a>(
            &'a self,
            project: &'a ProjectRef,
            run: &'a RunId,
            cause: af_factory_core::AbortCause,
        ) -> PortFuture<'a, Result<AbortOutcome, PortError>> {
            let hook = self
                .on_abort
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            let inner = Arc::clone(&self.inner);
            let project_owned = project.clone();
            let run_owned = run.clone();
            Box::pin(async move {
                let res = inner.abort(&project_owned, &run_owned, cause).await;
                if let Some(cb) = hook {
                    cb();
                }
                res
            })
        }

        fn diff<'a>(
            &'a self,
            project: &'a ProjectRef,
            base: &'a str,
            head_sha: &'a str,
        ) -> PortFuture<'a, Result<String, PortError>> {
            self.inner.diff(project, base, head_sha)
        }
    }

    #[tokio::test]
    async fn safety_delayed_resume_notify_same_seq_preserves_post_resume_failure() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-delayed-resume-same-seq",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({
                "dailyBudgetUsd": 50.0,
                "itemBudgetUsd": 20.0,
                "consecutiveFailureLimit": 1,
                "maxConcurrentBuilds": 2
            })),
            base_ts,
        )
        .expect("limits");
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 1,
                "currentDay": "2025-12-05",
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("seed paused");
        h.db.resume_project_factory(&h.project_id)
            .expect("commit resume seq 1 before notify");

        let sha = "b".repeat(40);
        let fail_issue = sample_issue(930, "maintainer", "Post-resume failure", base_ts);
        let fail_item = ItemState {
            id: "fail-930".to_string(),
            issue: fail_issue.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-930".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Building {
                request_id: "req-930".to_string(),
                run: Some("run-930".to_string()),
            },
        };
        let ci_issue = sample_issue(931, "maintainer", "Pending CI triggers cost_since", base_ts);
        let ci_item = ItemState {
            id: "verify-931".to_string(),
            issue: ci_issue.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-931".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Ci,
                run: "run-931".to_string(),
                done_sha: sha.clone(),
                pr: Some(PrRef {
                    number: 931,
                    url: "https://github.com/acme/demo/pull/931".to_string(),
                    head_sha: sha.clone(),
                }),
                gates: None,
                ci_wait_since: Some(base_ts),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &fail_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-930".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 930");
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &ci_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-931".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 931");
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: None,
                number: 931,
                url: "https://github.com/acme/demo/pull/931".to_string(),
                state: PrState::Open,
                head_sha: sha,
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    provider: None,
                    run: RunId::new("run-930"),
                    origin: Some(format!("issue:{}#930", h.repo_ref.slug())),
                    request_id: Some("req-930".to_string()),
                    desired: BoardRunDesired::Aborted,
                    waiting: WaitingKind::None,
                    card_state: "CANCELLED".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                }],
                requests: Vec::new(),
                prs: Vec::new(),
                ..BoardSnapshot::default()
            }),
        );

        let hooked_af = Arc::new(HookedAf::new(Arc::clone(&h.af)));
        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: hooked_af.clone(),
                clock: h.clock.clone(),
                inbox: h.inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );
        let sup_cb = Arc::clone(&sup);
        let pid_cb = h.project_id.clone();
        *hooked_af
            .on_cost_since
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            sup_cb.mark_project_resumed(&pid_cb);
        }));

        let report = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass with delayed resume notify");
        assert_eq!(report.phase, LoopPhase::Paused);
        let st =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state");
        assert_eq!(st["loop"]["state"], "paused");
        assert_eq!(st["loop"]["loop"]["resumeSeq"], 1);
        assert_eq!(st["loop"]["loop"]["consecutiveFailures"], 1);
        assert_eq!(st["loop"]["loop"]["pausedReason"], "failures");

        let entry = sup.get_or_create_project_handle(&h.project_id);
        let mut cursor = ResumeCursor { epoch: 0, seq: 1 };
        let mut direct_state = LoopState {
            mode: AutonomyMode::SoftwareFactory,
            enabled: true,
            global_kill_switch: false,
            project_kill_switch: false,
            boot_hold: false,
            estop: false,
            paused_reason: Some(PauseReason::Failures),
            current_day: LocalDay::new("2025-12-05"),
            spend_today_usd: 0.0,
            consecutive_failures: 1,
            active_builds: 0,
            open_prs: 0,
        };
        sup.sync_resume_from_db(&h.project_id, &entry, &mut direct_state, &mut cursor)
            .await
            .expect("direct sync");
        assert_eq!(cursor.epoch, 1);
        assert_eq!(cursor.seq, 1);
        assert_eq!(direct_state.consecutive_failures, 1);
        assert_eq!(direct_state.paused_reason, Some(PauseReason::Failures));
    }

    #[tokio::test]
    async fn safety_newer_resume_seq_applies_once_and_preserves_subsequent_failure() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-newer-resume-seq",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let limits_json = json!({
            "dailyBudgetUsd": 50.0,
            "itemBudgetUsd": 20.0,
            "consecutiveFailureLimit": 1,
            "maxConcurrentBuilds": 2
        });
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&limits_json),
            base_ts,
        )
        .expect("limits");
        let limits = parse_factory_limits(Some(&limits_json));
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 1,
                "resumeSeq": 1,
                "currentDay": "2025-12-05",
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("seed seq 1");

        let entry = h.supervisor.get_or_create_project_handle(&h.project_id);
        h.supervisor.mark_project_resumed(&h.project_id);
        let mut cursor = ResumeCursor { epoch: 1, seq: 1 };
        let mut loop_state = LoopState {
            mode: AutonomyMode::SoftwareFactory,
            enabled: true,
            global_kill_switch: false,
            project_kill_switch: false,
            boot_hold: false,
            estop: false,
            paused_reason: Some(PauseReason::Failures),
            current_day: LocalDay::new("2025-12-05"),
            spend_today_usd: 0.0,
            consecutive_failures: 1,
            active_builds: 0,
            open_prs: 0,
        };

        h.db.resume_project_factory(&h.project_id)
            .expect("commit resume seq 2");
        h.supervisor
            .sync_resume_from_db(&h.project_id, &entry, &mut loop_state, &mut cursor)
            .await
            .expect("sync seq 2");
        assert_eq!(cursor.seq, 2);
        assert_eq!(cursor.epoch, 1);
        assert_eq!(loop_state.consecutive_failures, 0);
        assert_eq!(loop_state.paused_reason, None);

        h.supervisor
            .record_failure_with_resume_sync(
                &h.project_id,
                &entry,
                &mut loop_state,
                &limits,
                true,
                &mut cursor,
            )
            .await
            .expect("post-resume failure after seq 2");
        assert_eq!(loop_state.consecutive_failures, 1);
        assert_eq!(loop_state.paused_reason, Some(PauseReason::Failures));

        h.supervisor.mark_project_resumed(&h.project_id);
        h.supervisor
            .sync_resume_from_db(&h.project_id, &entry, &mut loop_state, &mut cursor)
            .await
            .expect("delayed epoch bump for seq 2");
        assert_eq!(cursor.epoch, 2);
        assert_eq!(cursor.seq, 2);
        assert_eq!(loop_state.consecutive_failures, 1);
        assert_eq!(loop_state.paused_reason, Some(PauseReason::Failures));

        let limits_two = json!({
            "dailyBudgetUsd": 50.0,
            "itemBudgetUsd": 20.0,
            "consecutiveFailureLimit": 2,
            "maxConcurrentBuilds": 2
        });
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&limits_two),
            base_ts,
        )
        .expect("limits 2");
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 2,
                "resumeSeq": 1,
                "currentDay": "2025-12-05",
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("reseed seq 1");
        let fail_issue = sample_issue(940, "maintainer", "Post-seq2 single failure", base_ts);
        let fail_item = ItemState {
            id: "fail-940".to_string(),
            issue: fail_issue.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-940".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Building {
                request_id: "req-940".to_string(),
                run: Some("run-940".to_string()),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &fail_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-940".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 940");
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    provider: None,
                    run: RunId::new("run-940"),
                    origin: Some(format!("issue:{}#940", h.repo_ref.slug())),
                    request_id: Some("req-940".to_string()),
                    desired: BoardRunDesired::Aborted,
                    waiting: WaitingKind::None,
                    card_state: "CANCELLED".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                }],
                requests: Vec::new(),
                prs: Vec::new(),
                ..BoardSnapshot::default()
            }),
        );
        let hooked_gh = Arc::new(HookedGithub {
            inner: Arc::clone(&h.gh),
            on_viewer_login: Mutex::new(None),
            on_list_issues: Mutex::new(None),
        });
        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: hooked_gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: h.inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );
        let db_cb = Arc::clone(&h.db);
        let sup_cb = Arc::clone(&sup);
        let pid_cb = h.project_id.clone();
        *hooked_gh
            .on_viewer_login
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_cb.resume_project_factory(&pid_cb);
            sup_cb.mark_project_resumed(&pid_cb);
        }));
        let report = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass with seq 2 resume then single failure");
        assert_eq!(report.phase, LoopPhase::Idle);
        let st =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state");
        assert_eq!(st["loop"]["state"], "idle");
        assert_eq!(st["loop"]["loop"]["resumeSeq"], 2);
        assert_eq!(st["loop"]["loop"]["consecutiveFailures"], 1);
        assert_eq!(st["loop"]["loop"]["pausedReason"], Value::Null);
    }

    #[tokio::test]
    async fn safety_stopped_fallback_concurrent_resume_preserves_daily_budget_pause() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "safety-stopped-daily-budget",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({
                "dailyBudgetUsd": 25.0,
                "consecutiveFailureLimit": 3,
                "maxConcurrentBuilds": 2
            })),
            base_ts,
        )
        .expect("limits");
        h.db.upsert_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 3,
                "spendToday": 30.0,
                "currentDay": "2025-12-05",
                "factoryEnabledAt": base_ts
            }),
        )
        .expect("seed failures + daily spend");
        h.db.set_project_kill_switch(&h.project_id, true)
            .expect("set project kill switch");

        let build_issue = sample_issue(
            950,
            "maintainer",
            "Stopped fallback sticky daily budget",
            base_ts,
        );
        let build_item = ItemState {
            id: "build-950".to_string(),
            issue: build_issue.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-950".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Building {
                request_id: "req-950".to_string(),
                run: Some("run-950".to_string()),
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &build_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-950".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert 950");
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    provider: None,
                    run: RunId::new("run-950"),
                    origin: Some("issue:950".to_string()),
                    request_id: Some("req-950".to_string()),
                    desired: BoardRunDesired::Live,
                    waiting: WaitingKind::None,
                    card_state: "WORKING".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                }],
                requests: vec![],
                prs: vec![],
                on_hold: false,
                capacity: None,
            }),
        );

        let hooked_af = Arc::new(HookedAf::new(Arc::clone(&h.af)));
        let db_cb = Arc::clone(&h.db);
        let pid_cb = h.project_id.clone();
        *hooked_af.on_abort.lock().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(move || {
            let _ = db_cb.resume_project_factory(&pid_cb);
        }));

        let (_tx, rx) = watch::channel(false);
        let sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: hooked_af,
                clock: h.clock.clone(),
                inbox: h.inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );

        let report = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("stopped fallback pass");
        assert_eq!(report.phase, LoopPhase::Stopped);
        assert_eq!(report.stop_reason, Some(StopReason::ProjectKillSwitch));
        let st =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state");
        assert_eq!(st["loop"]["state"], "stopped");
        assert_eq!(st["loop"]["loop"]["resumeSeq"], 1);
        assert_eq!(st["loop"]["loop"]["consecutiveFailures"], 0);
        assert_eq!(st["loop"]["loop"]["pausedReason"], "daily_budget");
    }

    #[tokio::test]
    async fn factory_notice_summary_uses_async_executor_and_falls_back_without_duplicating() {
        struct FixedNoticeExec(std::sync::atomic::AtomicUsize, &'static str);
        impl crate::utility_model::UtilityModelExecutor for FixedNoticeExec {
            fn execute<'a>(
                &'a self,
                _provider: &'a str,
                _model: Option<&'a str>,
                _request: &'a crate::utility_model::UtilityModelRequest,
            ) -> crate::utility_model::UtilityModelFuture<'a> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let out = self.1.to_string();
                Box::pin(async move { Ok(out) })
            }
        }
        let long_detail = format!("First line of notice\n{}", "x".repeat(240));
        let enabled_settings = json!({
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
            "utilityModel": {
                "provider": "claude",
                "model": "haiku-4.5",
                "jobs": { "noticeSummaries": true }
            }
        });
        let exec_impl = Arc::new(FixedNoticeExec(
            std::sync::atomic::AtomicUsize::new(0),
            "Short factory summary",
        ));
        let exec: Arc<dyn crate::utility_model::UtilityModelExecutor> = exec_impl.clone();
        let summarized = summarize_factory_notice_detail(
            &enabled_settings,
            "factory:p-1:item-1",
            &long_detail,
            Some(&exec),
        )
        .await;
        assert!(summarized.starts_with("Short factory summary\n\nFirst line of notice"));
        assert_eq!(exec_impl.0.load(std::sync::atomic::Ordering::SeqCst), 1);

        let fallback = summarize_factory_notice_detail(
            &json!({
                "utilityModel": {
                    "provider": "auto",
                    "jobs": { "noticeSummaries": true }
                }
            }),
            "factory:p-1:item-2",
            &long_detail,
            Some(&exec),
        )
        .await;
        assert_eq!(fallback, long_detail);
        assert_eq!(exec_impl.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn init_revise_git_repo(repo_dir: &Path) -> (String, String, String, String, String) {
        let git = |args: &[&str]| -> String {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(repo_dir)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .to_ascii_lowercase()
        };
        let _ = fs::remove_dir_all(repo_dir.join(".git"));
        git(&["init", "-b", "main"]);
        fs::write(repo_dir.join("x.rs"), "fn f() -> i32 { 0 }\n").unwrap();
        git(&["add", "x.rs"]);
        git(&["commit", "-m", "base0"]);
        let base0 = git(&["rev-parse", "HEAD"]);
        git(&["checkout", "-b", "feat"]);
        fs::write(repo_dir.join("x.rs"), "fn f() -> i32 { 1 }\n").unwrap();
        git(&["add", "x.rs"]);
        git(&["commit", "-m", "head1"]);
        let head1 = git(&["rev-parse", "HEAD"]);
        fs::write(repo_dir.join("x.rs"), "fn f() -> i32 { 2 }\n").unwrap();
        git(&["add", "x.rs"]);
        git(&["commit", "-m", "head2"]);
        let head2 = git(&["rev-parse", "HEAD"]);
        fs::write(repo_dir.join("x.rs"), "fn f() -> i32 { 3 }\n").unwrap();
        git(&["add", "x.rs"]);
        git(&["commit", "-m", "head3"]);
        let head3 = git(&["rev-parse", "HEAD"]);
        git(&["checkout", "main"]);
        fs::write(repo_dir.join("main.txt"), "moved\n").unwrap();
        git(&["add", "main.txt"]);
        git(&["commit", "-m", "base tip"]);
        let base_tip = git(&["rev-parse", "HEAD"]);
        assert_ne!(base0, base_tip);
        (base0, base_tip, head1, head2, head3)
    }

    #[tokio::test]
    async fn auto_revise_dispatches_up_to_cap_escalates_respects_zero_estop_and_providers() {
        use super::super::signed_readiness::test_support::{
            TestSigner, make_private_dir, make_v2_round, ok_attempt,
            write_v2_history_and_checkpoint,
        };
        use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, TrustKind};

        let coding_providers: Vec<_> = SupportedProvider::ALL
            .into_iter()
            .filter(|p| p.descriptor().capabilities.af_coding_delegation)
            .collect();
        assert!(!coding_providers.is_empty());

        let base_ts = 1_764_892_800;
        let setup_signed_ci = |label: &str,
                               max_fix: u32,
                               pr_num: u64,
                               provider_id: Option<&str>,
                               rev_num: u64,
                               run_id: &str| {
            let h = setup_harness(
                label,
                HostMode::Normal,
                FakeGithub::new("maintainer"),
                base_ts,
            );
            let repo_path = PathBuf::from(h.db.get_project(&h.project_id).unwrap().path);
            let (base0, base_tip, head1, head2, head3) = init_revise_git_repo(&repo_path);
            fs::write(
                repo_path.join("VISION.md"),
                "# Vision\n\nShip reliable fixes.\n",
            )
            .unwrap();
            let (_tx, rx) = watch::channel(false);
            let mut sup = FactorySupervisor::new(
                Arc::clone(&h.db),
                h.data_dir.clone(),
                h.host_state.mode_handle(),
                Arc::clone(&h.realtime),
                FactoryPorts {
                    github: h.gh.clone(),
                    af: h.af.clone(),
                    clock: h.clock.clone(),
                    inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
                },
                FactoryLoopConfig {
                    pass_interval: Duration::from_millis(50),
                    intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                    viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                    spawn_background_tasks: false,
                },
                rx,
            );
            let history_root = h.root.join("history-root");
            make_private_dir(&history_root);
            let project_hash = af_review_gate::sha256_hex(h.project_id.as_bytes());
            let signed_dir = h.data_dir.join("verified-projects").join(&project_hash);
            let history_dir = history_root.join(&project_hash);
            make_private_dir(&signed_dir);
            make_private_dir(&history_dir);
            Arc::get_mut(&mut sup).unwrap().history_root = Some(history_root);

            h.db.set_project_factory_mode_at(
                &h.project_id,
                "software_factory",
                Some(&json!({
                    "dailyBudgetUsd": 25.0,
                    "trustedAuthors": ["teammate"],
                    "maxFixAttempts": max_fix
                })),
                base_ts,
            )
            .unwrap();
            if let Some(pid) = provider_id {
                h.db.update_project(&h.project_id, &json!({ "defaultProvider": pid }))
                    .unwrap();
            }

            let manifest_sha = "b".repeat(64);
            let item_id = format!("revise-{pr_num}");
            let req_id = format!("req-{pr_num}-0");
            let issue_snap = sample_issue(pr_num, "maintainer", "Auto revise", base_ts);
            let item = ItemState {
                id: item_id.clone(),
                issue: issue_snap.to_issue_ref(&h.repo_ref),
                work_type: Some(WorkType::Bug),
                trust: Some(TrustKind::Trusted),
                last_request_id: Some(req_id.clone()),
                protected_touched: false,
                retry_count: 0,
                fix_attempts: 0,
                revise_feedback: None,
                previous_prs: Vec::new(),
                previous_runs: Vec::new(),
                spec_approval: None,
                provider: provider_id.map(str::to_string),
                post_merge: None,
                data: StageData::Verifying {
                    substage: VerifySubstage::Ci,
                    run: run_id.to_string(),
                    done_sha: head1.clone(),
                    pr: Some(PrRef {
                        number: pr_num,
                        url: format!("https://github.com/acme/demo/pull/{pr_num}"),
                        head_sha: head1.clone(),
                    }),
                    gates: Some(GateReport {
                        passed: true,
                        head_sha: head1.clone(),
                        reviewable_lines: 4,
                        reviewable_files: 1,
                        protected_paths: vec![],
                        diff_integrity: DiffIntegrity::Complete,
                        failure_reason: None,
                        comment_policy_violations: 0,
                        comment_policy_summary: Vec::new(),
                    }),
                    ci_wait_since: Some(base_ts),
                },
            };
            h.db.insert_factory_item_from_issue(
                &h.project_id,
                &item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some(req_id),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
            h.gh.upsert_pr(
                &h.repo_ref,
                PrSnapshot {
                    base: Some(("main".to_string(), base_tip.clone())),
                    number: pr_num,
                    url: format!("https://github.com/acme/demo/pull/{pr_num}"),
                    state: PrState::Open,
                    head_sha: head1.clone(),
                    merge_sha: None,
                    mergeable: crate::factory::ports::PrMergeable::Mergeable,
                    checks: CiSnapshot {
                        checks: vec![CiCheckRun {
                            name: "unit".into(),
                            conclusion: CiCheckConclusion::Failure,
                        }],
                    },
                },
            );
            h.af.set_board(
                &h.project_id,
                Ok(BoardSnapshot {
                    runs: vec![BoardRunEntry {
                        provider: provider_id.map(str::to_string),
                        run: RunId::new(run_id),
                        origin: Some(format!("issue:{pr_num}")),
                        request_id: Some(format!("req-{pr_num}-0")),
                        desired: BoardRunDesired::Done,
                        waiting: WaitingKind::None,
                        card_state: "READY_TO_MERGE".to_string(),
                        done_sha: DoneSha::known(&head1),
                        provider_block: None,
                    }],
                    requests: vec![],
                    prs: vec![],
                    on_hold: false,
                    capacity: None,
                }),
            );
            let signer = TestSigner::generate();
            let repo_slug = format!("{}/{}", h.repo_ref.owner, h.repo_ref.name);
            let policy = json!({
                "repo": &repo_slug,
                "branch": "main",
                "key": signer.public_key_b64,
            });
            fs::write(signed_dir.join("policy.json"), policy.to_string()).unwrap();
            let round = make_v2_round(
                1,
                &head1,
                &base0,
                &manifest_sha,
                "changes_requested",
                (None, None),
                [
                    vec![ok_attempt(
                        1,
                        "s1",
                        &head1,
                        &base0,
                        &manifest_sha,
                        "request_changes",
                    )],
                    vec![ok_attempt(
                        1,
                        "s2",
                        &head1,
                        &base0,
                        &manifest_sha,
                        "approve",
                    )],
                ],
            );
            write_v2_history_and_checkpoint(
                &signer,
                (&signed_dir, &history_dir),
                &h.project_id,
                &repo_slug,
                pr_num,
                rev_num,
                vec![round],
            );
            (
                h,
                sup,
                _tx,
                signer,
                signed_dir,
                history_dir,
                repo_slug,
                item_id,
                base0,
                base_tip,
                head1,
                head2,
                head3,
                manifest_sha,
            )
        };

        let first_provider = coding_providers[0].id();
        let (
            h,
            sup,
            _tx,
            signer,
            signed_dir,
            history_dir,
            repo_slug,
            item_id,
            base0,
            base_tip,
            head1,
            head2,
            head3,
            manifest_sha,
        ) = setup_signed_ci(
            "auto-revise-cap",
            2,
            801,
            Some(first_provider),
            1,
            "run-801-0",
        );
        h.af.enqueue_start(Ok(StartOutcome::Accepted {
            run: RunId::new("run-801-1"),
        }));
        let p1 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(p1.builds_started, 1);
        let row1 =
            h.db.get_factory_item_state(&h.project_id, &item_id)
                .unwrap()
                .unwrap();
        assert_eq!(row1.state.fix_attempts, 1);
        assert_eq!(row1.state.retry_count, 0);
        assert_eq!(row1.state.live_build_run(), Some("run-801-1"));
        let api1 = h.db.get_factory_item(&h.project_id, &item_id).unwrap();
        assert_eq!(api1["item"]["fixAttempts"], 1);
        assert_eq!(api1["item"]["attempts"], 1);
        assert_eq!(api1["item"]["maxFixAttempts"], 2);
        assert_eq!(api1["item"]["workType"], "bug");
        assert_eq!(api1["item"]["step"], "building");

        let row1 =
            h.db.apply_item_event(
                &h.project_id,
                &item_id,
                row1.rev,
                &ItemEvent::RunDone { sha: head2.clone() },
                "2025-12-05T00:05:00Z",
            )
            .unwrap();
        let row1 =
            h.db.apply_item_event(
                &h.project_id,
                &item_id,
                row1.rev,
                &ItemEvent::Published {
                    pr: PrRef {
                        number: 801,
                        url: "https://github.com/acme/demo/pull/801".to_string(),
                        head_sha: head2.clone(),
                    },
                },
                "2025-12-05T00:06:00Z",
            )
            .unwrap();
        let _row1 =
            h.db.apply_item_event(
                &h.project_id,
                &item_id,
                row1.rev,
                &ItemEvent::GatesEvaluated {
                    report: GateReport {
                        passed: true,
                        head_sha: head2.clone(),
                        reviewable_lines: 5,
                        reviewable_files: 1,
                        protected_paths: vec![],
                        diff_integrity: DiffIntegrity::Complete,
                        failure_reason: None,
                        comment_policy_violations: 0,
                        comment_policy_summary: Vec::new(),
                    },
                    at: base_ts + 360,
                },
                "2025-12-05T00:07:00Z",
            )
            .unwrap();
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), base_tip.clone())),
                number: 801,
                url: "https://github.com/acme/demo/pull/801".to_string(),
                state: PrState::Open,
                head_sha: head2.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: af_factory_core::CiSnapshot {
                    checks: vec![af_factory_core::CiCheckRun {
                        name: "unit".into(),
                        conclusion: af_factory_core::CiCheckConclusion::Failure,
                    }],
                },
            },
        );
        let r1 = make_v2_round(
            1,
            &head1,
            &base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &head1,
                    &base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &head1,
                    &base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        let r2 = make_v2_round(
            2,
            &head2,
            &base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s3",
                    &head2,
                    &base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s4",
                    &head2,
                    &base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&signed_dir, &history_dir),
            &h.project_id,
            &repo_slug,
            801,
            2,
            vec![r1.clone(), r2.clone()],
        );
        h.af.enqueue_start(Ok(StartOutcome::Accepted {
            run: RunId::new("run-801-2"),
        }));
        let p2 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(p2.builds_started, 1);
        let row2 =
            h.db.get_factory_item_state(&h.project_id, &item_id)
                .unwrap()
                .unwrap();
        assert_eq!(row2.state.fix_attempts, 2);
        assert_eq!(row2.state.retry_count, 0);
        assert_eq!(row2.state.live_build_run(), Some("run-801-2"));

        let row2 =
            h.db.apply_item_event(
                &h.project_id,
                &item_id,
                row2.rev,
                &ItemEvent::RunDone { sha: head3.clone() },
                "2025-12-05T00:08:00Z",
            )
            .unwrap();
        let row2 =
            h.db.apply_item_event(
                &h.project_id,
                &item_id,
                row2.rev,
                &ItemEvent::Published {
                    pr: PrRef {
                        number: 801,
                        url: "https://github.com/acme/demo/pull/801".to_string(),
                        head_sha: head3.clone(),
                    },
                },
                "2025-12-05T00:09:00Z",
            )
            .unwrap();
        let _row2 =
            h.db.apply_item_event(
                &h.project_id,
                &item_id,
                row2.rev,
                &ItemEvent::GatesEvaluated {
                    report: GateReport {
                        passed: true,
                        head_sha: head3.clone(),
                        reviewable_lines: 6,
                        reviewable_files: 1,
                        protected_paths: vec![],
                        diff_integrity: DiffIntegrity::Complete,
                        failure_reason: None,
                        comment_policy_violations: 0,
                        comment_policy_summary: Vec::new(),
                    },
                    at: base_ts + 540,
                },
                "2025-12-05T00:10:00Z",
            )
            .unwrap();
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), base_tip.clone())),
                number: 801,
                url: "https://github.com/acme/demo/pull/801".to_string(),
                state: PrState::Open,
                head_sha: head3.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: af_factory_core::CiSnapshot {
                    checks: vec![af_factory_core::CiCheckRun {
                        name: "unit".into(),
                        conclusion: af_factory_core::CiCheckConclusion::Failure,
                    }],
                },
            },
        );
        let r3 = make_v2_round(
            3,
            &head3,
            &base0,
            &manifest_sha,
            "needs_human",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s5",
                    &head3,
                    &base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s6",
                    &head3,
                    &base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&signed_dir, &history_dir),
            &h.project_id,
            &repo_slug,
            801,
            3,
            vec![r1, r2, r3],
        );
        let p3 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(p3.builds_started, 0);
        let row3 =
            h.db.get_factory_item_state(&h.project_id, &item_id)
                .unwrap()
                .unwrap();
        assert_eq!(row3.state.fix_attempts, 2);
        assert_eq!(row3.state.retry_count, 0);
        assert!(matches!(
            row3.state.data,
            StageData::Held {
                reason: HeldReason::NeedsHuman,
                ..
            }
        ));
        assert_eq!(
            h.db.get_open_factory_inbox_kind(&h.project_id, &item_id)
                .unwrap(),
            Some(InboxKind::Held {
                reason: HeldReason::NeedsHuman
            })
        );
        let start_calls: Vec<_> =
            h.af.calls()
                .into_iter()
                .filter_map(|c| match c {
                    AfCallRecord::Start { request, .. } => Some(*request),
                    _ => None,
                })
                .collect();
        assert_eq!(start_calls.len(), 2);
        assert_ne!(start_calls[0].request_id, start_calls[1].request_id);
        assert_eq!(start_calls[0].provider, first_provider);
        assert_eq!(start_calls[1].provider, first_provider);
        let _ = fs::remove_dir_all(&h.root);

        let (hz, supz, _txz, _, _, _, _, item_z, _, _, _, _, _, _) = setup_signed_ci(
            "auto-revise-zero",
            0,
            802,
            Some(first_provider),
            1,
            "run-802-0",
        );
        let pz = supz
            .run_pass(&hz.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(pz.builds_started, 0);
        let rz = hz
            .db
            .get_factory_item_state(&hz.project_id, &item_z)
            .unwrap()
            .unwrap();
        assert_eq!(rz.state.fix_attempts, 0);
        assert!(matches!(
            rz.state.data,
            StageData::Held {
                reason: HeldReason::NeedsHuman,
                ..
            }
        ));
        let _ = fs::remove_dir_all(&hz.root);

        let (h1, sup1, _tx1, s1, sd1, hd1, rs1, item_1, b0_1, bt_1, h1_1, h2_1, _, ms1) =
            setup_signed_ci(
                "auto-revise-one",
                1,
                805,
                Some(first_provider),
                1,
                "run-805-0",
            );
        h1.af.enqueue_start(Ok(StartOutcome::Accepted {
            run: RunId::new("run-805-1"),
        }));
        let p1_one = sup1
            .run_pass(&h1.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(p1_one.builds_started, 1);
        let r1_row = h1
            .db
            .get_factory_item_state(&h1.project_id, &item_1)
            .unwrap()
            .unwrap();
        assert_eq!(r1_row.state.fix_attempts, 1);
        let r1_row = h1
            .db
            .apply_item_event(
                &h1.project_id,
                &item_1,
                r1_row.rev,
                &ItemEvent::RunDone { sha: h2_1.clone() },
                "2025-12-05T00:05:00Z",
            )
            .unwrap();
        let r1_row = h1
            .db
            .apply_item_event(
                &h1.project_id,
                &item_1,
                r1_row.rev,
                &ItemEvent::Published {
                    pr: PrRef {
                        number: 805,
                        url: "https://github.com/acme/demo/pull/805".to_string(),
                        head_sha: h2_1.clone(),
                    },
                },
                "2025-12-05T00:06:00Z",
            )
            .unwrap();
        let _r1_row = h1
            .db
            .apply_item_event(
                &h1.project_id,
                &item_1,
                r1_row.rev,
                &ItemEvent::GatesEvaluated {
                    report: GateReport {
                        passed: true,
                        head_sha: h2_1.clone(),
                        reviewable_lines: 4,
                        reviewable_files: 1,
                        protected_paths: vec![],
                        diff_integrity: DiffIntegrity::Complete,
                        failure_reason: None,
                        comment_policy_violations: 0,
                        comment_policy_summary: Vec::new(),
                    },
                    at: base_ts + 360,
                },
                "2025-12-05T00:07:00Z",
            )
            .unwrap();
        h1.gh.upsert_pr(
            &h1.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), bt_1.clone())),
                number: 805,
                url: "https://github.com/acme/demo/pull/805".to_string(),
                state: PrState::Open,
                head_sha: h2_1.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: af_factory_core::CiSnapshot {
                    checks: vec![af_factory_core::CiCheckRun {
                        name: "unit".into(),
                        conclusion: af_factory_core::CiCheckConclusion::Failure,
                    }],
                },
            },
        );
        let one_r1 = make_v2_round(
            1,
            &h1_1,
            &b0_1,
            &ms1,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(1, "s1", &h1_1, &b0_1, &ms1, "request_changes")],
                vec![ok_attempt(1, "s2", &h1_1, &b0_1, &ms1, "approve")],
            ],
        );
        let one_r2 = make_v2_round(
            2,
            &h2_1,
            &b0_1,
            &ms1,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(1, "s3", &h2_1, &b0_1, &ms1, "request_changes")],
                vec![ok_attempt(1, "s4", &h2_1, &b0_1, &ms1, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &s1,
            (&sd1, &hd1),
            &h1.project_id,
            &rs1,
            805,
            2,
            vec![one_r1, one_r2],
        );
        let p2_one = sup1
            .run_pass(&h1.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(p2_one.builds_started, 0);
        let r2_row = h1
            .db
            .get_factory_item_state(&h1.project_id, &item_1)
            .unwrap()
            .unwrap();
        assert_eq!(r2_row.state.fix_attempts, 1);
        assert!(matches!(
            r2_row.state.data,
            StageData::Held {
                reason: HeldReason::NeedsHuman,
                ..
            }
        ));
        let _ = fs::remove_dir_all(&h1.root);

        let (he, supe, _txe, _, _, _, _, item_e, _, _, _, _, _, _) = setup_signed_ci(
            "auto-revise-estop",
            2,
            803,
            Some(first_provider),
            1,
            "run-803-0",
        );
        he.db.set_estop(true).unwrap();
        let pe = supe
            .run_pass(&he.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(pe.stop_reason, Some(StopReason::Estop));
        assert_eq!(pe.builds_started, 0);
        let re = he
            .db
            .get_factory_item_state(&he.project_id, &item_e)
            .unwrap()
            .unwrap();
        assert_eq!(re.state.fix_attempts, 0);
        assert_eq!(re.state.stage(), ItemStage::Verifying);
        assert!(
            he.af
                .calls()
                .into_iter()
                .all(|c| !matches!(c, AfCallRecord::Start { .. }))
        );
        let _ = fs::remove_dir_all(&he.root);

        if let Some(second_provider) = coding_providers.get(1) {
            let (hp, supp, _txp, _, _, _, _, item_p, _, _, _, _, _, _) = setup_signed_ci(
                "auto-revise-provider-2",
                2,
                804,
                Some(second_provider.id()),
                1,
                "run-804-0",
            );
            hp.af.enqueue_start(Ok(StartOutcome::Accepted {
                run: RunId::new("run-804-1"),
            }));
            let pp = supp
                .run_pass(&hp.project_id, PassTrigger::Tick)
                .await
                .unwrap();
            assert_eq!(pp.builds_started, 1);
            let rp = hp
                .db
                .get_factory_item_state(&hp.project_id, &item_p)
                .unwrap()
                .unwrap();
            assert_eq!(rp.state.fix_attempts, 1);
            assert_eq!(rp.state.provider.as_deref(), Some(second_provider.id()));
            let _ = fs::remove_dir_all(&hp.root);
        }
    }

    #[tokio::test]
    async fn auto_revise_r1_real_verify_layout_stale_feedback_budget_pause_and_notice() {
        use super::super::signed_readiness::test_support::{
            TestSigner, make_private_dir, make_v2_round, ok_attempt,
            write_v2_history_and_checkpoint,
        };
        use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, TrustKind};

        let coding_providers: Vec<_> = SupportedProvider::ALL
            .into_iter()
            .filter(|p| p.descriptor().capabilities.af_coding_delegation)
            .collect();
        let provider_id = coding_providers[0].id();
        let base_ts = 1_764_892_800;

        let setup_env = |label: &str, limits: Value| {
            let h = setup_harness(
                label,
                HostMode::Normal,
                FakeGithub::new("maintainer"),
                base_ts,
            );
            fs::write(
                PathBuf::from(h.db.get_project(&h.project_id).unwrap().path).join("VISION.md"),
                "# Vision\n\nReliable auto-revise.\n",
            )
            .unwrap();
            let (tx, rx) = watch::channel(false);
            let mut sup = FactorySupervisor::new(
                Arc::clone(&h.db),
                h.data_dir.clone(),
                h.host_state.mode_handle(),
                Arc::clone(&h.realtime),
                FactoryPorts {
                    github: h.gh.clone(),
                    af: h.af.clone(),
                    clock: h.clock.clone(),
                    inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
                },
                FactoryLoopConfig {
                    pass_interval: Duration::from_millis(50),
                    intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                    viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                    spawn_background_tasks: false,
                },
                rx,
            );
            let history_root = h.root.join("history-root");
            make_private_dir(&history_root);
            let project_hash = af_review_gate::sha256_hex(h.project_id.as_bytes());
            let signed_dir = h.data_dir.join("verified-projects").join(&project_hash);
            let history_dir = history_root.join(&project_hash);
            make_private_dir(&signed_dir);
            make_private_dir(&history_dir);
            Arc::get_mut(&mut sup).unwrap().history_root = Some(history_root);
            let signer = TestSigner::generate();
            let policy = json!({
                "repo": format!("{}/{}", h.repo_ref.owner, h.repo_ref.name),
                "branch": "main",
                "key": signer.public_key_b64,
            });
            fs::write(signed_dir.join("policy.json"), policy.to_string()).unwrap();
            h.db.set_project_factory_mode_at(
                &h.project_id,
                "software_factory",
                Some(&limits),
                base_ts,
            )
            .unwrap();
            h.db.update_project(&h.project_id, &json!({ "defaultProvider": provider_id }))
                .unwrap();
            (h, sup, tx, signer, signed_dir, history_dir)
        };

        let (h, sup, _tx, signer, signed_dir, history_dir) = setup_env(
            "r1-no-proof-ci-red",
            json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2,
                "maxOpenPrs": 1
            }),
        );
        let repo_path = PathBuf::from(h.db.get_project(&h.project_id).unwrap().path);
        let (base0, base_tip, head1, head2, _) = init_revise_git_repo(&repo_path);
        let manifest_sha = "b".repeat(64);
        let repo_slug = format!("{}/{}", h.repo_ref.owner, h.repo_ref.name);
        let issue_snap = sample_issue(811, "maintainer", "Fix auth", base_ts);
        let item = ItemState {
            id: "r1-811".to_string(),
            issue: issue_snap.to_issue_ref(&h.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-811-0".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Gates,
                run: "run-811-0".to_string(),
                done_sha: head1.clone(),
                pr: Some(PrRef {
                    number: 811,
                    url: "https://github.com/acme/demo/pull/811".to_string(),
                    head_sha: head1.clone(),
                }),
                gates: None,
                ci_wait_since: None,
            },
        };
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-811-0".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .unwrap();
        h.gh.upsert_pr(
            &h.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), base_tip.clone())),
                number: 811,
                url: "https://github.com/acme/demo/pull/811".to_string(),
                state: PrState::Open,
                head_sha: head1.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot {
                    checks: vec![CiCheckRun {
                        name: "local-verify".into(),
                        conclusion: CiCheckConclusion::Failure,
                    }],
                },
            },
        );
        h.af.set_diff(
            &h.project_id,
            "main",
            &head1,
            Ok("diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-fn f() -> i32 { 0 }\n+fn f() -> i32 { 1 }\n".to_string()),
        );
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![],
                requests: vec![],
                prs: vec![],
                on_hold: false,
                capacity: None,
            }),
        );
        let mut att0 = ok_attempt(1, "s1", &head1, &base0, &manifest_sha, "request_changes");
        att0["findings"] = json!([{
            "severity": "blocking",
            "path": "src/auth.rs",
            "line": 12,
            "message": "remove hardcoded token sk-1234567890abcdef1234567890"
        }]);
        let r1 = make_v2_round(
            1,
            &head1,
            &base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![att0],
                vec![ok_attempt(
                    1,
                    "s2",
                    &head1,
                    &base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&signed_dir, &history_dir),
            &h.project_id,
            &repo_slug,
            811,
            1,
            vec![r1],
        );
        h.af.enqueue_start(Ok(StartOutcome::Accepted {
            run: RunId::new("run-811-1"),
        }));
        let pass1 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(pass1.gates_evaluated, 1);
        assert!(
            !h.db
                .list_factory_review_gate_reports(&h.project_id, "r1-811")
                .unwrap()
                .is_empty(),
            "server gate report must be stored before rejection check"
        );
        let pass2 = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        let row =
            h.db.get_factory_item_state(&h.project_id, "r1-811")
                .unwrap()
                .unwrap();
        let st = h.db.get_factory_project_state(&h.project_id).unwrap();
        assert_eq!(
            pass2.builds_started,
            1,
            "stage={:?} data={:?} lastError={}",
            row.state.stage(),
            row.state.data,
            st["loop"]["loop"]["lastError"]
        );
        assert_eq!(row.state.fix_attempts, 1);
        assert_eq!(row.state.previous_runs, vec!["run-811-0".to_string()]);
        assert_eq!(row.state.previous_prs.len(), 1);
        assert_eq!(row.state.previous_prs[0].number, 811);
        let fb = row.state.revise_feedback.as_ref().expect("feedback stored");
        assert_eq!(fb.pr_number, 811);
        assert_eq!(fb.findings.len(), 1);
        assert!(fb.findings[0].contains("src/auth.rs:12"));
        assert!(!fb.findings[0].contains("sk-1234567890abcdef1234567890"));
        let start_req =
            h.af.calls()
                .into_iter()
                .find_map(|c| match c {
                    AfCallRecord::Start { request, .. } => Some(*request),
                    _ => None,
                })
                .expect("start called");
        assert_eq!(start_req.revise_feedback.as_ref(), Some(fb));
        assert_eq!(
            count_open_prs(std::slice::from_ref(&row.state), None, None),
            1,
            "previous open PR remains counted against maxOpenPrs"
        );
        let mut terminal_with_open_prev = row.state.clone();
        terminal_with_open_prev.data = StageData::Rejected {
            reason: af_factory_core::RejectedReason::Dismissed,
        };
        assert_eq!(
            count_open_prs(std::slice::from_ref(&terminal_with_open_prev), None, None),
            1,
            "terminal item with still-open previous PR must remain counted"
        );
        let mut closed_map = BTreeMap::new();
        closed_map.insert(
            811,
            PrSnapshot {
                base: Some(("main".to_string(), base_tip.clone())),
                number: 811,
                url: "https://github.com/acme/demo/pull/811".to_string(),
                state: PrState::Closed,
                head_sha: head1.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        assert_eq!(
            count_open_prs(std::slice::from_ref(&row.state), Some(&closed_map), None),
            0
        );
        assert_eq!(
            count_open_prs(
                std::slice::from_ref(&terminal_with_open_prev),
                Some(&closed_map),
                None,
            ),
            0
        );
        let mut question_state = row.state.clone();
        question_state.data = StageData::Held {
            reason: HeldReason::NeedsHuman,
            previous: Box::new(HeldPreviousStage::Building {
                request_id: "req-811-1".to_string(),
                run: Some("run-811-1".to_string()),
                run_confirmed_absent: false,
            }),
        };
        let notice = build_inbox_notice(
            &h.project_id,
            &question_state,
            "r1-811",
            InboxKind::Held {
                reason: HeldReason::NeedsHuman,
            },
            InboxPriority::Normal,
        );
        assert!(
            notice
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("작업 에이전트가 사람 응답을 기다립니다")),
            "{:?}",
            notice.detail
        );
        let _ = fs::remove_dir_all(&h.root);

        let (hs, sups, _txs, s_signer, s_dir, s_hist) = setup_env(
            "r1-stale-rejection",
            json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2
            }),
        );
        let s_repo = PathBuf::from(hs.db.get_project(&hs.project_id).unwrap().path);
        let (s_base0, s_base_tip, s_head1, s_head2, _) = init_revise_git_repo(&s_repo);
        let s_slug = format!("{}/{}", hs.repo_ref.owner, hs.repo_ref.name);
        let stale_item = ItemState {
            id: "r1-812".to_string(),
            issue: sample_issue(812, "maintainer", "Stale", base_ts).to_issue_ref(&hs.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-812-0".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Ci,
                run: "run-812-0".to_string(),
                done_sha: s_head2.clone(),
                pr: Some(PrRef {
                    number: 812,
                    url: "https://github.com/acme/demo/pull/812".to_string(),
                    head_sha: s_head2.clone(),
                }),
                gates: Some(GateReport {
                    passed: true,
                    head_sha: s_head2.clone(),
                    reviewable_lines: 2,
                    reviewable_files: 1,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: Vec::new(),
                }),
                ci_wait_since: Some(base_ts),
            },
        };
        hs.db
            .insert_factory_item_from_issue(
                &hs.project_id,
                &stale_item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-812-0".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
        hs.gh.upsert_pr(
            &hs.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), s_base_tip.clone())),
                number: 812,
                url: "https://github.com/acme/demo/pull/812".to_string(),
                state: PrState::Open,
                head_sha: s_head2.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        let stale_r1 = make_v2_round(
            1,
            &s_head1,
            &s_base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &s_head1,
                    &s_base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &s_head1,
                    &s_base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &s_signer,
            (&s_dir, &s_hist),
            &hs.project_id,
            &s_slug,
            812,
            1,
            vec![stale_r1],
        );
        let sp = sups
            .run_pass(&hs.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(sp.builds_started, 0);
        let srow = hs
            .db
            .get_factory_item_state(&hs.project_id, "r1-812")
            .unwrap()
            .unwrap();
        assert_eq!(srow.state.fix_attempts, 0);
        assert_eq!(srow.state.stage(), ItemStage::Verifying);
        let loop_state = hs.db.get_factory_project_state(&hs.project_id).unwrap();
        assert!(
            loop_state["loop"]["loop"]["lastError"]
                .as_str()
                .is_some_and(|e| e.contains("stale_review_rejection")),
            "{}",
            loop_state["loop"]["loop"]
        );
        let _ = fs::remove_dir_all(&hs.root);

        let (hb, supb, _txb, b_signer, b_dir, b_hist) = setup_env(
            "r1-cumulative-budget",
            json!({
                "dailyBudgetUsd": 25.0,
                "itemBudgetUsd": 1.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2
            }),
        );
        let b_repo = PathBuf::from(hb.db.get_project(&hb.project_id).unwrap().path);
        let (b_base0, b_base_tip, b_head1, b_head2, _) = init_revise_git_repo(&b_repo);
        let b_slug = format!("{}/{}", hb.repo_ref.owner, hb.repo_ref.name);
        let b_item = ItemState {
            id: "r1-813".to_string(),
            issue: sample_issue(813, "maintainer", "Budget", base_ts).to_issue_ref(&hb.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-813-1".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 1,
            revise_feedback: None,
            previous_prs: vec![PrRef {
                number: 813,
                url: "https://github.com/acme/demo/pull/813".to_string(),
                head_sha: b_head1.clone(),
            }],
            previous_runs: vec!["run-813-0".to_string()],
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Ready {
                run: "run-813-1".to_string(),
                done_sha: b_head2.clone(),
                pr: PrRef {
                    number: 813,
                    url: "https://github.com/acme/demo/pull/813".to_string(),
                    head_sha: b_head2.clone(),
                },
                head_sha: b_head2.clone(),
            },
        };
        hb.db
            .insert_factory_item_from_issue(
                &hb.project_id,
                &b_item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-813-0".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
        hb.gh.upsert_pr(
            &hb.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), b_base_tip.clone())),
                number: 813,
                url: "https://github.com/acme/demo/pull/813".to_string(),
                state: PrState::Open,
                head_sha: b_head2.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        let mut by_run = std::collections::BTreeMap::new();
        by_run.insert("run-813-0".to_string(), 0.6);
        by_run.insert("run-813-1".to_string(), 0.5);
        hb.af.set_cost(
            &hb.project_id,
            Ok(crate::factory::ports::CostSnapshot::known(
                base_ts, 1.1, by_run,
            )),
        );
        let b_r1 = make_v2_round(
            1,
            &b_head2,
            &b_base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &b_head2,
                    &b_base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &b_head2,
                    &b_base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &b_signer,
            (&b_dir, &b_hist),
            &hb.project_id,
            &b_slug,
            813,
            1,
            vec![b_r1],
        );
        let bp = supb
            .run_pass(&hb.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(bp.builds_started, 0);
        let brow = hb
            .db
            .get_factory_item_state(&hb.project_id, "r1-813")
            .unwrap()
            .unwrap();
        assert_eq!(brow.state.fix_attempts, 1);
        assert!(matches!(
            brow.state.data,
            StageData::Held {
                reason: HeldReason::ItemBudget,
                ..
            }
        ));
        let _ = fs::remove_dir_all(&hb.root);

        let (hq, supq, _txq, _, _, _) = setup_env(
            "r1-queued-cumulative-budget",
            json!({
                "dailyBudgetUsd": 25.0,
                "itemBudgetUsd": 1.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2
            }),
        );
        let q_item = ItemState {
            id: "r1-815".to_string(),
            issue: sample_issue(815, "maintainer", "Queued budget", base_ts)
                .to_issue_ref(&hq.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-815-1".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 1,
            revise_feedback: Some(af_factory_core::ReviseFeedback {
                round: 1,
                pr_number: 815,
                head_sha: head1.clone(),
                findings: vec!["[major] x.rs:1 - fix".to_string()],
            }),
            previous_prs: vec![PrRef {
                number: 815,
                url: "https://github.com/acme/demo/pull/815".to_string(),
                head_sha: head1.clone(),
            }],
            previous_runs: vec!["run-815-0".to_string()],
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Queued {
                request_id: "req-815-1".to_string(),
                resume_required: false,
            },
        };
        hq.db
            .insert_factory_item_from_issue(
                &hq.project_id,
                &q_item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-815-0".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
        let mut q_by_run = std::collections::BTreeMap::new();
        q_by_run.insert("run-815-0".to_string(), 1.2);
        hq.af.set_cost(
            &hq.project_id,
            Ok(crate::factory::ports::CostSnapshot::known(
                base_ts, 1.2, q_by_run,
            )),
        );
        let qp = supq
            .run_pass(&hq.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(qp.builds_started, 0);
        let qrow = hq
            .db
            .get_factory_item_state(&hq.project_id, "r1-815")
            .unwrap()
            .unwrap();
        assert!(matches!(
            qrow.state.data,
            StageData::Held {
                reason: HeldReason::ItemBudget,
                ..
            }
        ));
        let _ = fs::remove_dir_all(&hq.root);

        let (hp, supp, _txp, p_signer, p_dir, p_hist) = setup_env(
            "r1-paused-ready-demote",
            json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2
            }),
        );
        let p_repo = PathBuf::from(hp.db.get_project(&hp.project_id).unwrap().path);
        let (p_base0, p_base_tip, p_head1, _, _) = init_revise_git_repo(&p_repo);
        hp.db
            .merge_factory_loop_state(
                &hp.project_id,
                "paused",
                &json!({ "pausedReason": "failures", "consecutiveFailures": 3 }),
            )
            .unwrap();
        let p_slug = format!("{}/{}", hp.repo_ref.owner, hp.repo_ref.name);
        let ready_item = ItemState {
            id: "r1-814".to_string(),
            issue: sample_issue(814, "maintainer", "Ready demote", base_ts)
                .to_issue_ref(&hp.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-814-0".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Ready {
                run: "run-814-0".to_string(),
                done_sha: p_head1.clone(),
                pr: PrRef {
                    number: 814,
                    url: "https://github.com/acme/demo/pull/814".to_string(),
                    head_sha: p_head1.clone(),
                },
                head_sha: p_head1.clone(),
            },
        };
        hp.db
            .insert_factory_item_from_issue(
                &hp.project_id,
                &ready_item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-814-0".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
        hp.gh.upsert_pr(
            &hp.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), p_base_tip.clone())),
                number: 814,
                url: "https://github.com/acme/demo/pull/814".to_string(),
                state: PrState::Open,
                head_sha: p_head1.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        let p_r1 = make_v2_round(
            1,
            &p_head1,
            &p_base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &p_head1,
                    &p_base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &p_head1,
                    &p_base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &p_signer,
            (&p_dir, &p_hist),
            &hp.project_id,
            &p_slug,
            814,
            1,
            vec![p_r1],
        );
        let pp = supp
            .run_pass(&hp.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(pp.builds_started, 0);
        let prow = hp
            .db
            .get_factory_item_state(&hp.project_id, "r1-814")
            .unwrap()
            .unwrap();
        assert_eq!(prow.state.stage(), ItemStage::Verifying);
        assert_eq!(prow.state.fix_attempts, 0);
        let _ = fs::remove_dir_all(&hp.root);

        let (hr, supr, _txr, r_signer, r_dir, r_hist) = setup_env(
            "r3-ready-stale-demote",
            json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2
            }),
        );
        let r_repo = PathBuf::from(hr.db.get_project(&hr.project_id).unwrap().path);
        let (r_base0, r_base_tip, r_head1, r_head2, _) = init_revise_git_repo(&r_repo);
        let r_slug = format!("{}/{}", hr.repo_ref.owner, hr.repo_ref.name);
        let r_item = ItemState {
            id: "r3-815".to_string(),
            issue: sample_issue(815, "maintainer", "ReadyStale", base_ts)
                .to_issue_ref(&hr.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-815-0".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: vec![PrRef {
                number: 815,
                url: "https://github.com/acme/demo/pull/815".to_string(),
                head_sha: r_head1.clone(),
            }],
            previous_runs: vec![],
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Ready {
                run: "run-815-0".to_string(),
                done_sha: r_head2.clone(),
                pr: PrRef {
                    number: 815,
                    url: "https://github.com/acme/demo/pull/815".to_string(),
                    head_sha: r_head2.clone(),
                },
                head_sha: r_head2.clone(),
            },
        };
        assert!(!has_own_open_previous_pr(&r_item, &BTreeMap::new()));
        hr.db
            .insert_factory_item_from_issue(
                &hr.project_id,
                &r_item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-815-0".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
        hr.gh.upsert_pr(
            &hr.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), r_base_tip.clone())),
                number: 815,
                url: "https://github.com/acme/demo/pull/815".to_string(),
                state: PrState::Open,
                head_sha: r_head2.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        let r_stale = make_v2_round(
            1,
            &r_head1,
            &r_base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &r_head1,
                    &r_base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &r_head1,
                    &r_base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &r_signer,
            (&r_dir, &r_hist),
            &hr.project_id,
            &r_slug,
            815,
            1,
            vec![r_stale],
        );
        let rp = supr
            .run_pass(&hr.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(rp.builds_started, 0);
        let rrow = hr
            .db
            .get_factory_item_state(&hr.project_id, "r3-815")
            .unwrap()
            .unwrap();
        assert_eq!(rrow.state.stage(), ItemStage::Verifying);
        assert_eq!(rrow.state.fix_attempts, 0);
        let rstate = hr.db.get_factory_project_state(&hr.project_id).unwrap();
        assert!(
            rstate["loop"]["loop"]["lastError"]
                .as_str()
                .is_some_and(|e| e.contains("stale_review_rejection")),
            "{}",
            rstate["loop"]["loop"]
        );
        let _ = fs::remove_dir_all(&hr.root);

        let (hc, supc, _txc, _, _, _) = setup_env(
            "r3-closed-prev-pr-no-repoll",
            json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2
            }),
        );
        let c_head = "a".repeat(40);
        let c_item = ItemState {
            id: "r3-816".to_string(),
            issue: sample_issue(816, "maintainer", "ClosedPrev", base_ts)
                .to_issue_ref(&hc.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-816-0".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 1,
            revise_feedback: None,
            previous_prs: vec![
                PrRef {
                    number: 816,
                    url: "https://github.com/acme/demo/pull/816".to_string(),
                    head_sha: c_head.clone(),
                },
                PrRef {
                    number: 818,
                    url: "https://github.com/acme/demo/pull/818".to_string(),
                    head_sha: c_head.clone(),
                },
            ],
            previous_runs: vec!["run-816-0".to_string()],
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Rejected {
                reason: af_factory_core::RejectedReason::Dismissed,
            },
        };
        hc.db
            .insert_factory_item_from_issue(
                &hc.project_id,
                &c_item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-816-0".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
        hc.gh.upsert_pr(
            &hc.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), "b".repeat(40))),
                number: 816,
                url: "https://github.com/acme/demo/pull/816".to_string(),
                state: PrState::Closed,
                head_sha: c_head.clone(),
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        hc.gh.upsert_pr(
            &hc.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), "b".repeat(40))),
                number: 818,
                url: "https://github.com/acme/demo/pull/818".to_string(),
                state: PrState::Merged,
                head_sha: c_head.clone(),
                merge_sha: Some("c".repeat(40)),
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        hc.gh.clear_calls();
        let _ = supc
            .run_pass(&hc.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        let pass1_calls = hc.gh.calls();
        assert_eq!(
            pass1_calls
                .iter()
                .filter(|c| matches!(c, GithubCall::PrStatus { number: 816, .. }))
                .count(),
            1
        );
        assert_eq!(
            pass1_calls
                .iter()
                .filter(|c| matches!(c, GithubCall::PrStatus { number: 818, .. }))
                .count(),
            1
        );
        hc.gh.clear_calls();
        let _ = supc
            .run_pass(&hc.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        let pass2_calls = hc.gh.calls();
        assert_eq!(
            pass2_calls
                .iter()
                .filter(|c| matches!(c, GithubCall::PrStatus { number: 816, .. }))
                .count(),
            0
        );
        assert_eq!(
            pass2_calls
                .iter()
                .filter(|c| matches!(c, GithubCall::PrStatus { number: 818, .. }))
                .count(),
            0
        );
        let closed_cache = supc
            .projects
            .lock()
            .unwrap()
            .get(&hc.project_id)
            .expect("worker handle")
            .known_closed_prs();
        assert!(closed_cache.contains(&816));
        assert!(closed_cache.contains(&818));
        assert_eq!(
            count_open_prs(std::slice::from_ref(&c_item), None, Some(&closed_cache)),
            0
        );
        {
            let worker = supc
                .projects
                .lock()
                .unwrap()
                .get(&hc.project_id)
                .expect("worker handle")
                .clone();
            let mut guard = worker.closed_prs.lock().unwrap();
            assert_eq!(guard.get(&818), Some(&CachedPrTerminal::Merged));
            guard.insert(
                816,
                CachedPrTerminal::ClosedUntil(std::time::Instant::now() - Duration::from_secs(1)),
            );
        }
        hc.gh.upsert_pr(
            &hc.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), "b".repeat(40))),
                number: 816,
                url: "https://github.com/acme/demo/pull/816".to_string(),
                state: PrState::Open,
                head_sha: c_head,
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot::default(),
            },
        );
        hc.gh.clear_calls();
        let _ = supc
            .run_pass(&hc.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        let pass3_calls = hc.gh.calls();
        assert_eq!(
            pass3_calls
                .iter()
                .filter(|c| matches!(c, GithubCall::PrStatus { number: 816, .. }))
                .count(),
            1
        );
        assert_eq!(
            pass3_calls
                .iter()
                .filter(|c| matches!(c, GithubCall::PrStatus { number: 818, .. }))
                .count(),
            0
        );
        let closed_after_reopen = supc
            .projects
            .lock()
            .unwrap()
            .get(&hc.project_id)
            .expect("worker handle")
            .known_closed_prs();
        assert!(!closed_after_reopen.contains(&816));
        assert!(closed_after_reopen.contains(&818));
        assert_eq!(
            count_open_prs(
                std::slice::from_ref(&c_item),
                None,
                Some(&closed_after_reopen)
            ),
            1
        );
        let _ = fs::remove_dir_all(&hc.root);

        let (hv, supv, _txv, v_signer, v_dir, v_hist) = setup_env(
            "r3-verifying-stale-ci-fail",
            json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2
            }),
        );
        let v_repo = PathBuf::from(hv.db.get_project(&hv.project_id).unwrap().path);
        let (v_base0, v_base_tip, v_head1, v_head2, _) = init_revise_git_repo(&v_repo);
        let v_slug = format!("{}/{}", hv.repo_ref.owner, hv.repo_ref.name);
        let v_item = ItemState {
            id: "r3-817".to_string(),
            issue: sample_issue(817, "maintainer", "StaleCiFail", base_ts)
                .to_issue_ref(&hv.repo_ref),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some("req-817-0".to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: vec![],
            previous_runs: vec![],
            spec_approval: None,
            provider: Some(provider_id.to_string()),
            post_merge: None,
            data: StageData::Verifying {
                substage: VerifySubstage::Ci,
                run: "run-817-0".to_string(),
                done_sha: v_head2.clone(),
                pr: Some(PrRef {
                    number: 817,
                    url: "https://github.com/acme/demo/pull/817".to_string(),
                    head_sha: v_head2.clone(),
                }),
                gates: Some(GateReport {
                    passed: true,
                    head_sha: v_head2.clone(),
                    reviewable_lines: 2,
                    reviewable_files: 1,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: Vec::new(),
                }),
                ci_wait_since: Some(base_ts),
            },
        };
        hv.db
            .insert_factory_item_from_issue(
                &hv.project_id,
                &v_item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-817-0".to_string()),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
        hv.gh.upsert_pr(
            &hv.repo_ref,
            PrSnapshot {
                base: Some(("main".to_string(), v_base_tip)),
                number: 817,
                url: "https://github.com/acme/demo/pull/817".to_string(),
                state: PrState::Open,
                head_sha: v_head2,
                merge_sha: None,
                mergeable: crate::factory::ports::PrMergeable::Mergeable,
                checks: CiSnapshot {
                    checks: vec![af_factory_core::CiCheckRun {
                        name: "ci".to_string(),
                        conclusion: af_factory_core::CiCheckConclusion::Failure,
                    }],
                },
            },
        );
        let v_stale = make_v2_round(
            1,
            &v_head1,
            &v_base0,
            &manifest_sha,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(
                    1,
                    "s1",
                    &v_head1,
                    &v_base0,
                    &manifest_sha,
                    "request_changes",
                )],
                vec![ok_attempt(
                    1,
                    "s2",
                    &v_head1,
                    &v_base0,
                    &manifest_sha,
                    "approve",
                )],
            ],
        );
        write_v2_history_and_checkpoint(
            &v_signer,
            (&v_dir, &v_hist),
            &hv.project_id,
            &v_slug,
            817,
            1,
            vec![v_stale],
        );
        let _ = supv
            .run_pass(&hv.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        let vrow = hv
            .db
            .get_factory_item_state(&hv.project_id, "r3-817")
            .unwrap()
            .unwrap();
        assert!(
            matches!(
                vrow.state.data,
                StageData::Held {
                    reason: HeldReason::CiRed,
                    ..
                }
            ),
            "unexpected data={:?}",
            vrow.state.data
        );
        assert_eq!(vrow.state.fix_attempts, 0);
        let _ = fs::remove_dir_all(&hv.root);

        let _ = (head2, base_tip);
    }

    #[tokio::test]
    async fn learn_from_reviews_toggle_controls_lesson_recording_and_brief_injection() {
        use super::super::signed_readiness::test_support::{
            TestSigner, make_private_dir, make_v2_round, ok_attempt,
            write_v2_history_and_checkpoint,
        };
        use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, TrustKind};

        let coding_providers: Vec<_> = SupportedProvider::ALL
            .into_iter()
            .filter(|p| p.descriptor().capabilities.af_coding_delegation)
            .collect();
        let provider_id = coding_providers[0].id();
        let base_ts: Timestamp = 1_765_000_000;

        let make_env = |name: &str, tuning: Option<Value>| {
            let h = setup_harness(
                name,
                HostMode::Normal,
                FakeGithub::new("maintainer"),
                base_ts,
            );
            fs::write(
                PathBuf::from(h.db.get_project(&h.project_id).unwrap().path).join("VISION.md"),
                "# Vision\n\nReliable review lessons.\n",
            )
            .unwrap();
            let (tx, rx) = watch::channel(false);
            let mut sup = FactorySupervisor::new(
                Arc::clone(&h.db),
                h.data_dir.clone(),
                h.host_state.mode_handle(),
                Arc::clone(&h.realtime),
                FactoryPorts {
                    github: h.gh.clone(),
                    af: h.af.clone(),
                    clock: h.clock.clone(),
                    inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
                },
                FactoryLoopConfig {
                    pass_interval: Duration::from_millis(50),
                    intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                    viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                    spawn_background_tasks: false,
                },
                rx,
            );
            let history_root = h.root.join("history-root");
            make_private_dir(&history_root);
            let project_hash = af_review_gate::sha256_hex(h.project_id.as_bytes());
            let signed_dir = h.data_dir.join("verified-projects").join(&project_hash);
            let history_dir = history_root.join(&project_hash);
            make_private_dir(&signed_dir);
            make_private_dir(&history_dir);
            Arc::get_mut(&mut sup).unwrap().history_root = Some(history_root);
            let signer = TestSigner::generate();
            let policy = json!({
                "repo": format!("{}/{}", h.repo_ref.owner, h.repo_ref.name),
                "branch": "main",
                "key": signer.public_key_b64,
            });
            fs::write(signed_dir.join("policy.json"), policy.to_string()).unwrap();
            let limits = json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2,
                "maxConcurrentBuilds": 4,
                "maxOpenPrs": 4
            });
            let patch = match tuning.and_then(|v| v.get("learnFromReviews").cloned()) {
                Some(Value::Bool(b)) => af_desk_db::factory::FactoryTuningPatch {
                    spot_check_percent: None,
                    learn_from_reviews: Some(Some(b)),
                },
                _ => af_desk_db::factory::FactoryTuningPatch::default(),
            };
            h.db.set_project_factory_mode_with_tuning_at(
                &h.project_id,
                "software_factory",
                Some(&limits),
                patch,
                base_ts,
                af_desk_db::post_merge_watch::LimitsWriter::OWNER,
            )
            .unwrap();
            h.db.update_project(&h.project_id, &json!({ "defaultProvider": provider_id }))
                .unwrap();
            (h, sup, tx, signer, signed_dir, history_dir)
        };

        let run_rejection = async |h: &UnitHarness,
                                   sup: &Arc<FactorySupervisor>,
                                   signer: &TestSigner,
                                   signed_dir: &Path,
                                   history_dir: &Path,
                                   item_id: &'static str,
                                   pr_number: u64,
                                   trust: TrustKind,
                                   finding_msg: &'static str| {
            let repo_slug = format!("{}/{}", h.repo_ref.owner, h.repo_ref.name);
            let repo_path = PathBuf::from(h.db.get_project(&h.project_id).unwrap().path);
            let (base0, base_tip, head1, _, _) = init_revise_git_repo(&repo_path);
            let manifest_sha = "b".repeat(64);
            let issue_snap = sample_issue(pr_number, "maintainer", "Check lessons", base_ts);
            let run0 = format!("run-{pr_number}-0");
            let req0 = format!("req-{pr_number}-0");
            let item = ItemState {
                id: item_id.to_string(),
                issue: issue_snap.to_issue_ref(&h.repo_ref),
                work_type: Some(WorkType::Bug),
                trust: Some(trust),
                last_request_id: Some(req0.clone()),
                protected_touched: false,
                retry_count: 0,
                fix_attempts: 0,
                revise_feedback: None,
                previous_prs: Vec::new(),
                previous_runs: Vec::new(),
                spec_approval: None,
                provider: Some(provider_id.to_string()),
                post_merge: None,
                data: StageData::Verifying {
                    substage: VerifySubstage::Gates,
                    run: run0,
                    done_sha: head1.clone(),
                    pr: Some(PrRef {
                        number: pr_number,
                        url: format!("https://github.com/acme/demo/pull/{pr_number}"),
                        head_sha: head1.clone(),
                    }),
                    gates: None,
                    ci_wait_since: None,
                },
            };
            h.db.insert_factory_item_from_issue(
                &h.project_id,
                &item,
                &ItemEvent::IssueSeen {
                    trusted: trust == TrustKind::Trusted,
                    work_type: WorkType::Bug,
                    request_id: Some(req0),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
            h.gh.upsert_pr(
                &h.repo_ref,
                PrSnapshot {
                    base: Some(("main".to_string(), base_tip)),
                    number: pr_number,
                    url: format!("https://github.com/acme/demo/pull/{pr_number}"),
                    state: PrState::Open,
                    head_sha: head1.clone(),
                    merge_sha: None,
                    mergeable: crate::factory::ports::PrMergeable::Mergeable,
                    checks: CiSnapshot {
                        checks: vec![CiCheckRun {
                            name: "local-verify".into(),
                            conclusion: CiCheckConclusion::Failure,
                        }],
                    },
                },
            );
            h.af.set_diff(
                &h.project_id,
                "main",
                &head1,
                Ok("diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-fn f() -> i32 { 0 }\n+fn f() -> i32 { 1 }\n".to_string()),
            );
            h.af.set_board(
                &h.project_id,
                Ok(BoardSnapshot {
                    runs: vec![],
                    requests: vec![],
                    prs: vec![],
                    on_hold: false,
                    capacity: None,
                }),
            );
            let mut att0 = ok_attempt(1, "s1", &head1, &base0, &manifest_sha, "request_changes");
            att0["findings"] = json!([{
                "severity": "blocking",
                "path": "src/lib.rs",
                "line": 7,
                "message": finding_msg
            }]);
            let r1 = make_v2_round(
                1,
                &head1,
                &base0,
                &manifest_sha,
                "changes_requested",
                (None, None),
                [
                    vec![att0],
                    vec![ok_attempt(
                        1,
                        "s2",
                        &head1,
                        &base0,
                        &manifest_sha,
                        "approve",
                    )],
                ],
            );
            write_v2_history_and_checkpoint(
                signer,
                (signed_dir, history_dir),
                &h.project_id,
                &repo_slug,
                pr_number,
                1,
                vec![r1],
            );
            h.af.enqueue_start(Ok(StartOutcome::Accepted {
                run: RunId::new(format!("run-{pr_number}-1")),
            }));
            let _ = sup
                .run_pass(&h.project_id, PassTrigger::Tick)
                .await
                .unwrap();
            let _ = sup
                .run_pass(&h.project_id, PassTrigger::Tick)
                .await
                .unwrap();
        };

        let (h_on, sup_on, _tx_on, signer_on, sdir_on, hdir_on) =
            make_env("learn-default-on", None);
        run_rejection(
            &h_on,
            &sup_on,
            &signer_on,
            &sdir_on,
            &hdir_on,
            "learn-on-1",
            911,
            TrustKind::Trusted,
            "Keep handlers pure and deterministic",
        )
        .await;
        let lessons_on = h_on
            .db
            .list_factory_lessons_for_brief(&h_on.project_id, 20)
            .unwrap();
        assert_eq!(lessons_on.len(), 1);
        assert!(lessons_on[0].contains("Keep handlers pure and deterministic"));
        let start_on = h_on
            .af
            .calls()
            .into_iter()
            .find_map(|c| match c {
                AfCallRecord::Start { request, .. } => Some(*request),
                _ => None,
            })
            .expect("start called with lessons");
        assert_eq!(start_on.lessons.len(), 1);
        assert!(start_on.lessons[0].contains("Keep handlers pure and deterministic"));

        h_on.db
            .set_project_factory_mode_with_tuning_at(
                &h_on.project_id,
                "software_factory",
                None,
                af_desk_db::factory::FactoryTuningPatch {
                    spot_check_percent: None,
                    learn_from_reviews: Some(Some(false)),
                },
                base_ts,
                af_desk_db::post_merge_watch::LimitsWriter::OWNER,
            )
            .unwrap();
        run_rejection(
            &h_on,
            &sup_on,
            &signer_on,
            &sdir_on,
            &hdir_on,
            "learn-off-2",
            912,
            TrustKind::Trusted,
            "Should not be recorded when disabled",
        )
        .await;
        let lessons_after_off = h_on
            .db
            .list_factory_lessons_for_brief(&h_on.project_id, 20)
            .unwrap();
        assert_eq!(lessons_after_off.len(), 1);
        assert!(
            lessons_after_off
                .iter()
                .all(|l| !l.contains("Should not be recorded when disabled"))
        );
        let starts: Vec<StartRequest> = h_on
            .af
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                AfCallRecord::Start { request, .. } => Some(*request),
                _ => None,
            })
            .collect();
        let start_off = starts
            .iter()
            .find(|r| r.origin == "issue:912")
            .expect("start called for 912");
        assert!(start_off.lessons.is_empty());

        let (h_untrusted, sup_u, _tx_u, signer_u, sdir_u, hdir_u) =
            make_env("learn-untrusted", Some(json!({ "learnFromReviews": true })));
        run_rejection(
            &h_untrusted,
            &sup_u,
            &signer_u,
            &sdir_u,
            &hdir_u,
            "learn-untrusted-1",
            913,
            TrustKind::Admitted,
            "Must not learn from admitted untrusted work",
        )
        .await;
        assert!(
            h_untrusted
                .db
                .list_factory_lessons_for_brief(&h_untrusted.project_id, 20)
                .unwrap()
                .is_empty()
        );
        let _ = fs::remove_dir_all(&h_on.root);
        let _ = fs::remove_dir_all(&h_untrusted.root);
    }

    #[tokio::test]
    async fn learn_from_reviews_paused_passes_record_once_and_forget_ignores_line_change() {
        use super::super::signed_readiness::test_support::{
            TestSigner, make_private_dir, make_v2_round, ok_attempt,
            write_v2_history_and_checkpoint,
        };
        use af_factory_core::{CiCheckConclusion, CiCheckRun, CiSnapshot, TrustKind};

        let coding_providers: Vec<_> = SupportedProvider::ALL
            .into_iter()
            .filter(|p| p.descriptor().capabilities.af_coding_delegation)
            .collect();
        let provider_id = coding_providers[0].id();
        let base_ts: Timestamp = 1_765_000_000;

        let h = setup_harness(
            "learn-paused-and-forget-line",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        fs::write(
            PathBuf::from(h.db.get_project(&h.project_id).unwrap().path).join("VISION.md"),
            "# Vision\n\nReliable lesson dedup.\n",
        )
        .unwrap();
        let (_tx, rx) = watch::channel(false);
        let mut sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: Arc::new(DbInboxPort::new(Arc::clone(&h.db))),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );
        let history_root = h.root.join("history-root");
        make_private_dir(&history_root);
        let project_hash = af_review_gate::sha256_hex(h.project_id.as_bytes());
        let signed_dir = h.data_dir.join("verified-projects").join(&project_hash);
        let history_dir = history_root.join(&project_hash);
        make_private_dir(&signed_dir);
        make_private_dir(&history_dir);
        Arc::get_mut(&mut sup).unwrap().history_root = Some(history_root);
        let signer = TestSigner::generate();
        let policy = json!({
            "repo": format!("{}/{}", h.repo_ref.owner, h.repo_ref.name),
            "branch": "main",
            "key": signer.public_key_b64,
        });
        fs::write(signed_dir.join("policy.json"), policy.to_string()).unwrap();
        h.db.set_project_factory_mode_with_tuning_at(
            &h.project_id,
            "software_factory",
            Some(&json!({
                "dailyBudgetUsd": 25.0,
                "trustedAuthors": ["teammate"],
                "maxFixAttempts": 2,
                "maxConcurrentBuilds": 4,
                "maxOpenPrs": 4
            })),
            af_desk_db::factory::FactoryTuningPatch {
                spot_check_percent: None,
                learn_from_reviews: Some(Some(true)),
            },
            base_ts,
            af_desk_db::post_merge_watch::LimitsWriter::OWNER,
        )
        .unwrap();
        h.db.update_project(&h.project_id, &json!({ "defaultProvider": provider_id }))
            .unwrap();
        let seed_rejection = |item_id: &str, pr_number: u64, line: u64, message: &str| {
            let repo_slug = format!("{}/{}", h.repo_ref.owner, h.repo_ref.name);
            let repo_path = PathBuf::from(h.db.get_project(&h.project_id).unwrap().path);
            let (base0, base_tip, head1, _, _) = init_revise_git_repo(&repo_path);
            let manifest_sha = "b".repeat(64);
            let issue_snap = sample_issue(pr_number, "maintainer", "Check paused", base_ts);
            let run0 = format!("run-{pr_number}-0");
            let req0 = format!("req-{pr_number}-0");
            let item = ItemState {
                id: item_id.to_string(),
                issue: issue_snap.to_issue_ref(&h.repo_ref),
                work_type: Some(WorkType::Bug),
                trust: Some(TrustKind::Trusted),
                last_request_id: Some(req0.clone()),
                protected_touched: false,
                retry_count: 0,
                fix_attempts: 0,
                revise_feedback: None,
                previous_prs: Vec::new(),
                previous_runs: Vec::new(),
                spec_approval: None,
                provider: Some(provider_id.to_string()),
                post_merge: None,
                data: StageData::Verifying {
                    substage: VerifySubstage::Ci,
                    run: run0,
                    done_sha: head1.clone(),
                    pr: Some(PrRef {
                        number: pr_number,
                        url: format!("https://github.com/acme/demo/pull/{pr_number}"),
                        head_sha: head1.clone(),
                    }),
                    gates: None,
                    ci_wait_since: Some(base_ts),
                },
            };
            h.db.insert_factory_item_from_issue(
                &h.project_id,
                &item,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some(req0),
                },
                "2025-12-05T00:00:00Z",
            )
            .unwrap();
            h.gh.upsert_pr(
                &h.repo_ref,
                PrSnapshot {
                    base: Some(("main".to_string(), base_tip)),
                    number: pr_number,
                    url: format!("https://github.com/acme/demo/pull/{pr_number}"),
                    state: PrState::Open,
                    head_sha: head1.clone(),
                    merge_sha: None,
                    mergeable: crate::factory::ports::PrMergeable::Mergeable,
                    checks: CiSnapshot {
                        checks: vec![CiCheckRun {
                            name: "local-verify".into(),
                            conclusion: CiCheckConclusion::Failure,
                        }],
                    },
                },
            );
            h.af.set_board(
                &h.project_id,
                Ok(BoardSnapshot {
                    runs: vec![],
                    requests: vec![],
                    prs: vec![],
                    on_hold: false,
                    capacity: None,
                }),
            );
            let mut att0 = ok_attempt(1, "s1", &head1, &base0, &manifest_sha, "request_changes");
            att0["findings"] = json!([{
                "severity": "blocking",
                "path": "src/lib.rs",
                "line": line,
                "message": message
            }]);
            let r1 = make_v2_round(
                1,
                &head1,
                &base0,
                &manifest_sha,
                "changes_requested",
                (None, None),
                [
                    vec![att0],
                    vec![ok_attempt(
                        1,
                        "s2",
                        &head1,
                        &base0,
                        &manifest_sha,
                        "approve",
                    )],
                ],
            );
            write_v2_history_and_checkpoint(
                &signer,
                (&signed_dir, &history_dir),
                &h.project_id,
                &repo_slug,
                pr_number,
                1,
                vec![r1],
            );
        };
        let count_lesson_events = || -> i64 {
            h.db.with_conn(|conn| {
                let n = conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'factory.lesson.updated'",
                    [],
                    |r| r.get(0),
                )?;
                Ok(n)
            })
            .unwrap()
        };

        h.db.merge_factory_loop_state(
            &h.project_id,
            "paused",
            &json!({ "pausedReason": "failures", "consecutiveFailures": 9 }),
        )
        .unwrap();
        seed_rejection("paused-item-1", 921, 7, "Validate path boundaries");
        let _ = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        let events_after_first = count_lesson_events();
        assert_eq!(events_after_first, 1);
        let _ = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(count_lesson_events(), events_after_first);
        let state = h.db.get_factory_project_state(&h.project_id).unwrap();
        assert!(state["loop"]["loop"].get("lessonVerdictKeys").is_none());
        let lessons = state["lessons"].as_array().unwrap();
        assert_eq!(lessons.len(), 1);
        assert_eq!(lessons[0]["lesson"]["text"], "Validate path boundaries");
        assert_eq!(lessons[0]["lesson"]["times"], 1);
        let lesson_id = lessons[0]["id"].as_str().unwrap().to_string();

        assert!(
            h.db.remove_factory_lesson(&h.project_id, &lesson_id)
                .unwrap()
        );
        let events_after_forget = count_lesson_events();
        seed_rejection("paused-item-2", 922, 8, "Validate path boundaries");
        let _ = sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .unwrap();
        assert_eq!(count_lesson_events(), events_after_forget);
        assert!(
            h.db.list_factory_lessons_for_brief(&h.project_id, 20)
                .unwrap()
                .is_empty()
        );
        let _ = fs::remove_dir_all(&h.root);
    }

    #[test]
    fn spec_feedback_helpers_preserve_rounds_redact_and_advance_past_updated_at() {
        let entries = vec![
            "round A".to_string(),
            "round A".to_string(),
            "round B sk-1234567890abcdef1234567890".to_string(),
        ];
        let combined = combine_spec_feedback(&entries).expect("combined feedback");
        assert!(combined.starts_with("1. round A\n2. round A\n3. round B [REDACTED"));
        assert!(!combined.contains("sk-1234567890abcdef1234567890"));

        let spec = af_factory_core::SpecApprovalRecord {
            state: af_factory_core::SpecApprovalState::Pending,
            requested_at: None,
            decided_at: None,
            by: None,
            feedback: Some("raw sk-1234567890abcdef1234567890".to_string()),
            rounds: 2,
            sent_at: None,
        };
        let marker = spec_revision_marker(&spec);
        assert!(marker.contains("[REDACTED"));
        assert!(!marker.contains("sk-1234567890abcdef1234567890"));

        assert_eq!(
            next_spec_requested_at("2026-12-27T12:00:00Z", None, Some("2026-12-27T12:00:00Z")),
            "2026-12-27T12:00:01Z"
        );
    }

    fn drain_test_item(
        id: &str,
        number: u64,
        data: StageData,
        spec_approval: Option<af_factory_core::SpecApprovalRecord>,
    ) -> ItemState {
        ItemState {
            id: id.to_string(),
            issue: IssueRef {
                repo: "acme/demo".to_string(),
                number,
                title: format!("Issue {number}"),
                author: "maintainer".to_string(),
                labels: Vec::new(),
                created_at: 1_764_892_810,
            },
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some(format!("req-{number}")),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval,
            provider: Some("codex".to_string()),
            post_merge: None,
            data,
        }
    }

    fn insert_drain_item(h: &UnitHarness, item: ItemState) {
        h.db.insert_factory_item_from_issue(
            &h.project_id,
            &item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: item.work_type.unwrap_or(WorkType::Bug),
                request_id: item.last_request_id.clone(),
            },
            "2026-12-05T00:00:00Z",
        )
        .expect("insert drain item");
    }

    #[tokio::test]
    async fn project_drain_blocks_new_work_finishes_in_flight_and_persists_across_reload() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "drain-lifecycle",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        let vision_dir = h.root.join("repo").join(".agent-flow");
        fs::create_dir_all(&vision_dir).expect("mkdir");
        fs::write(vision_dir.join("VISION.md"), "# Vision\n").expect("vision");
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({
                "dailyBudgetUsd": 25.0,
                "maxConcurrentBuilds": 4,
                "specApproval": false,
                "trustedAuthors": ["teammate"]
            })),
            base_ts,
        )
        .expect("mode");

        h.gh.upsert_issue(
            &h.repo_ref,
            sample_issue(505, "maintainer", "New intake during drain", base_ts + 20),
        );
        insert_drain_item(
            &h,
            drain_test_item(
                "in-flight-501",
                501,
                StageData::Building {
                    request_id: "req-501".to_string(),
                    run: Some("run-501".to_string()),
                },
                None,
            ),
        );
        insert_drain_item(
            &h,
            drain_test_item(
                "queued-502",
                502,
                StageData::Queued {
                    request_id: "req-502".to_string(),
                    resume_required: false,
                },
                None,
            ),
        );
        insert_drain_item(
            &h,
            drain_test_item(
                "spec-503",
                503,
                StageData::Building {
                    request_id: "req-503".to_string(),
                    run: None,
                },
                Some(af_factory_core::SpecApprovalRecord {
                    state: af_factory_core::SpecApprovalState::Pending,
                    requested_at: Some("2026-12-05T00:00:00Z".to_string()),
                    decided_at: None,
                    by: None,
                    feedback: None,
                    rounds: 0,
                    sent_at: None,
                }),
            ),
        );

        let started =
            h.db.start_project_drain(&h.project_id, Some(Some(60)), base_ts)
                .expect("start drain");
        assert_eq!(started["draining"], true);
        assert_eq!(started["inFlight"], 1);
        assert_eq!(started["state"], "draining");

        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    run: RunId::new("run-501"),
                    origin: Some("issue:501".to_string()),
                    request_id: Some("req-501".to_string()),
                    desired: BoardRunDesired::Live,
                    waiting: WaitingKind::None,
                    card_state: "WORKING".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                    provider: Some("codex".to_string()),
                }],
                prs: Vec::new(),
                requests: Vec::new(),
                on_hold: false,
                capacity: None,
            }),
        );

        let (_tx, rx) = watch::channel(false);
        let reloaded_sup = FactorySupervisor::new(
            Arc::clone(&h.db),
            h.data_dir.clone(),
            h.host_state.mode_handle(),
            Arc::clone(&h.realtime),
            FactoryPorts {
                github: h.gh.clone(),
                af: h.af.clone(),
                clock: h.clock.clone(),
                inbox: h.inbox.clone(),
            },
            FactoryLoopConfig {
                pass_interval: Duration::from_millis(50),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
            rx,
        );

        let r1 = reloaded_sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("drain pass 1");
        assert!(r1.draining);
        assert_eq!(r1.builds_started, 0);
        assert_eq!(r1.intaken_queued, 0);
        assert_eq!(r1.aborted_runs, 0);
        assert!(reloaded_sup.is_project_draining(&h.project_id));
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. } | AfCallRecord::Abort { .. }))
        );
        let spec_item =
            h.db.get_factory_item_state(&h.project_id, "spec-503")
                .expect("get spec item")
                .expect("spec exists");
        assert!(spec_item.state.is_spec_pending());
        assert!(
            h.db.find_factory_item_state_by_work_key(&h.project_id, "issue:acme/demo#505")
                .expect("lookup 505")
                .is_none()
        );

        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    run: RunId::new("run-501"),
                    origin: Some("issue:501".to_string()),
                    request_id: Some("req-501".to_string()),
                    desired: BoardRunDesired::Aborted,
                    waiting: WaitingKind::None,
                    card_state: "ABORTED".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                    provider: Some("codex".to_string()),
                }],
                prs: Vec::new(),
                requests: Vec::new(),
                on_hold: false,
                capacity: None,
            }),
        );
        let r2 = reloaded_sup
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("drain pass 2");
        assert!(!r2.draining);
        assert_eq!(r2.phase, LoopPhase::Stopped);
        assert_eq!(r2.stop_reason, Some(StopReason::ProjectKillSwitch));
        assert!(!reloaded_sup.is_project_draining(&h.project_id));
        assert!(
            h.db.get_project(&h.project_id)
                .expect("project")
                .kill_switch
        );
        let state =
            h.db.get_factory_project_state(&h.project_id)
                .expect("factory state");
        assert_eq!(state["loop"]["state"], "stopped");
        assert!(state["drain"].is_null());
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. } | AfCallRecord::Abort { .. }))
        );
    }

    #[tokio::test]
    async fn project_drain_deadline_expiry_stops_and_aborts_live_build() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "drain-deadline",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        insert_drain_item(
            &h,
            drain_test_item(
                "in-flight-601",
                601,
                StageData::Building {
                    request_id: "req-601".to_string(),
                    run: Some("run-601".to_string()),
                },
                None,
            ),
        );
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    run: RunId::new("run-601"),
                    origin: Some("issue:601".to_string()),
                    request_id: Some("req-601".to_string()),
                    desired: BoardRunDesired::Live,
                    waiting: WaitingKind::None,
                    card_state: "WORKING".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                    provider: Some("codex".to_string()),
                }],
                prs: Vec::new(),
                requests: Vec::new(),
                on_hold: false,
                capacity: None,
            }),
        );

        let started =
            h.db.start_project_drain(&h.project_id, Some(Some(1)), base_ts)
                .expect("start drain");
        assert_eq!(started["draining"], true);
        h.supervisor.set_project_draining(&h.project_id, true);

        let r_before = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("before deadline");
        assert!(r_before.draining);
        assert_eq!(r_before.aborted_runs, 0);

        h.clock.advance(60);
        let r_expired = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("after deadline");
        assert!(!r_expired.draining);
        assert_eq!(r_expired.phase, LoopPhase::Stopped);
        assert_eq!(r_expired.stop_reason, Some(StopReason::ProjectKillSwitch));
        assert_eq!(r_expired.aborted_runs, 1);
        assert!(
            h.db.get_project(&h.project_id)
                .expect("project")
                .kill_switch
        );
        assert!(!h.supervisor.is_project_draining(&h.project_id));
        assert!(
            h.af.calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Abort { run, .. } if run.0 == "run-601"))
        );
    }

    #[tokio::test]
    async fn project_drain_survives_estop_allows_drain_item_retry_and_avoids_handle_leak() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "drain-estop-retry",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        h.supervisor.set_project_draining("untracked-project", true);
        assert!(!h.supervisor.has_project_task("untracked-project"));

        let vision_dir = h.root.join("repo").join(".agent-flow");
        fs::create_dir_all(&vision_dir).expect("mkdir");
        fs::write(vision_dir.join("VISION.md"), "# Vision\n").expect("vision");
        h.db.set_project_factory_mode_at(
            &h.project_id,
            "software_factory",
            Some(&json!({
                "dailyBudgetUsd": 25.0,
                "maxConcurrentBuilds": 4,
                "specApproval": false,
                "trustedAuthors": ["teammate"]
            })),
            base_ts,
        )
        .expect("mode");

        insert_drain_item(
            &h,
            drain_test_item(
                "drain-701",
                701,
                StageData::Building {
                    request_id: "req-701".to_string(),
                    run: Some("run-701".to_string()),
                },
                None,
            ),
        );
        insert_drain_item(
            &h,
            drain_test_item(
                "new-702",
                702,
                StageData::Queued {
                    request_id: "req-702".to_string(),
                    resume_required: false,
                },
                None,
            ),
        );

        let started =
            h.db.start_project_drain(&h.project_id, Some(Some(60)), base_ts)
                .expect("start drain");
        assert_eq!(started["draining"], true);
        assert_eq!(started["inFlight"], 1);

        h.db.set_estop(true).expect("enable estop");
        let r_estop = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("estop pass");
        assert_eq!(r_estop.phase, LoopPhase::Stopped);
        assert_eq!(r_estop.stop_reason, Some(StopReason::Estop));
        assert!(h.db.is_project_draining(&h.project_id).expect("drain kept"));
        let estop_state =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state during estop");
        assert_eq!(estop_state["loop"]["state"], "stopped");
        assert!(estop_state["drain"].is_null());

        h.db.set_estop(false).expect("clear estop");
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    run: RunId::new("run-701"),
                    origin: Some("issue:701".to_string()),
                    request_id: Some("req-701".to_string()),
                    desired: BoardRunDesired::Live,
                    waiting: WaitingKind::None,
                    card_state: "WORKING".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                    provider: Some("codex".to_string()),
                }],
                prs: Vec::new(),
                requests: Vec::new(),
                on_hold: false,
                capacity: None,
            }),
        );
        let r_resumed = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("pass after estop clear");
        assert!(r_resumed.draining);
        assert_eq!(r_resumed.builds_started, 0);
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );

        let retry_row =
            h.db.get_factory_item_state(&h.project_id, "drain-701")
                .expect("get 701")
                .expect("701 exists");
        let mut retry_state = retry_row.state.clone();
        retry_state.data = StageData::Queued {
            request_id: "req-701-retry".to_string(),
            resume_required: false,
        };
        retry_state.last_request_id = Some("req-701-retry".to_string());
        h.db.upsert_factory_item(
            &h.project_id,
            Some("drain-701"),
            "queued",
            "issue:acme/demo#701",
            &serde_json::to_value(&retry_state).expect("encode retry"),
        )
        .expect("requeue drain item");
        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: Vec::new(),
                prs: Vec::new(),
                requests: Vec::new(),
                on_hold: false,
                capacity: None,
            }),
        );
        let r_retry = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("retry pass during drain");
        assert!(r_retry.draining);
        assert_eq!(r_retry.builds_started, 1);
        let starts: Vec<String> =
            h.af.calls()
                .into_iter()
                .filter_map(|c| match c {
                    AfCallRecord::Start { request, .. } => Some(request.origin),
                    _ => None,
                })
                .collect();
        assert_eq!(starts, vec!["issue:701".to_string()]);
    }

    #[tokio::test]
    async fn project_drain_ignores_post_drain_approved_spec_and_completes() {
        let base_ts = 1_764_892_800;
        let h = setup_harness(
            "drain-approved-spec-no-deadlock",
            HostMode::Normal,
            FakeGithub::new("maintainer"),
            base_ts,
        );
        insert_drain_item(
            &h,
            drain_test_item(
                "in-flight-801",
                801,
                StageData::Building {
                    request_id: "req-801".to_string(),
                    run: Some("run-801".to_string()),
                },
                None,
            ),
        );
        insert_drain_item(
            &h,
            drain_test_item(
                "spec-802",
                802,
                StageData::Building {
                    request_id: "req-802".to_string(),
                    run: None,
                },
                Some(af_factory_core::SpecApprovalRecord {
                    state: af_factory_core::SpecApprovalState::Pending,
                    requested_at: Some("2026-12-05T00:00:00Z".to_string()),
                    decided_at: None,
                    by: None,
                    feedback: None,
                    rounds: 0,
                    sent_at: None,
                }),
            ),
        );

        let started =
            h.db.start_project_drain(&h.project_id, Some(Some(60)), base_ts)
                .expect("start drain");
        assert_eq!(started["draining"], true);
        assert_eq!(started["inFlight"], 1);
        assert_eq!(started["drain"]["total"], 1);

        let spec_row =
            h.db.get_factory_item_state(&h.project_id, "spec-802")
                .expect("get spec")
                .expect("spec exists");
        h.db.apply_item_event(
            &h.project_id,
            "spec-802",
            spec_row.rev,
            &ItemEvent::SpecDecided {
                decision: af_factory_core::SpecDecision::Approve,
                by: "user".to_string(),
                feedback: None,
                decided_at: "2026-12-05T00:01:00Z".to_string(),
            },
            "2026-12-05T00:01:00Z",
        )
        .expect("approve spec during drain");

        let mid_state =
            h.db.get_factory_project_state(&h.project_id)
                .expect("state after approve");
        assert_eq!(mid_state["drain"]["inFlight"], 1);

        h.af.set_board(
            &h.project_id,
            Ok(BoardSnapshot {
                runs: vec![BoardRunEntry {
                    run: RunId::new("run-801"),
                    origin: Some("issue:801".to_string()),
                    request_id: Some("req-801".to_string()),
                    desired: BoardRunDesired::Aborted,
                    waiting: WaitingKind::None,
                    card_state: "ABORTED".to_string(),
                    done_sha: DoneSha::Unknown,
                    provider_block: None,
                    provider: Some("codex".to_string()),
                }],
                prs: Vec::new(),
                requests: Vec::new(),
                on_hold: false,
                capacity: None,
            }),
        );

        let done = h
            .supervisor
            .run_pass(&h.project_id, PassTrigger::Tick)
            .await
            .expect("drain completes");
        assert!(!done.draining);
        assert_eq!(done.phase, LoopPhase::Stopped);
        assert_eq!(done.stop_reason, Some(StopReason::ProjectKillSwitch));
        assert!(
            h.db.get_project(&h.project_id)
                .expect("project")
                .kill_switch
        );
        assert!(
            !h.af
                .calls()
                .iter()
                .any(|c| matches!(c, AfCallRecord::Start { .. }))
        );
    }
}
