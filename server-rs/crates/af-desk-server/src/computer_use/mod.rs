pub mod helper_client;
pub mod protocol;
pub mod routes;
pub mod safety;
pub mod takeover;
pub mod tree_diff;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use af_desk_db::bot_policy::{
    ActionClass, ActionTarget, AutonomyLevel, BotCapability, BotGuard, BotState, DecisionEffect,
    GENERAL_APPROVAL_TTL_SEC, GuardMode, PolicyDecision, PolicySnapshot, RegisteredTool,
    TargetKind, ToolEnvelopeV1, ToolRoute, classify_computer_app_write, decide, is_valid_bundle_id,
};
use af_desk_db::rusqlite::OptionalExtension;
use af_desk_db::tool_schema::{builtin_tool_input_schema, validate_args};
use af_desk_db::write_bots::{COMPUTER_USE_ACTION_ID_PREFIX, CreateBotApprovalBoundInput};
use af_desk_db::{DbError, DeskDb};
use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as AsyncMutex, broadcast, watch};
use tokio::time::timeout;
use uuid::Uuid;

use crate::approved_recall::RecallProjectScope;
use crate::computer_use::helper_client::{
    DEFAULT_RPC_TIMEOUT, HelperClient, HelperClientError, HelperSpawnConfig, ManagedChildPid,
    current_platform_name, discover_helper_binary, open_permissions_pane, probe_helper_permissions,
    reset_tcc_permissions,
};
use crate::computer_use::protocol::{
    AxNodeSnapshot, ComputerActionRequest, ComputerActionResponse, ComputerStatusResponse,
    ComputerStopResponse, ComputerTakeoverResponse, OpenPermissionsResponse, PermissionPane,
    PermissionResetScope, ResetPermissionsResponse, TakeoverMode, extract_bundle_id,
    is_read_computer_method, is_supported_computer_method,
};
use crate::computer_use::safety::validate_action_safety;
use crate::computer_use::takeover::{
    ArbiterOwner, BotTakeoverSession, TakeoverRegistry, TakeoverState,
};
use crate::computer_use::tree_diff::TreeDiffStore;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::features::read_api::registry::Registry;
use crate::mobile_project_scope::bot_in_scope;
use crate::routes_batch1::run_db;

const CIRCUIT_CRASH_WINDOW: Duration = Duration::from_secs(60);
const CIRCUIT_CRASH_THRESHOLD: usize = 3;
const CIRCUIT_COOLDOWN: Duration = Duration::from_secs(300);
const UNTRUSTED_OPEN_TAG: &str = "<computer_use_untrusted_output>";
const UNTRUSTED_CLOSE_TAG: &str = "</computer_use_untrusted_output>";

#[derive(Debug, Clone)]
pub struct ComputerStreamUpdate {
    pub bot_id: Option<String>,
    pub estopped: bool,
}

#[derive(Debug, Clone)]
pub struct BotComputerStreamSnapshot {
    pub takeover_state: String,
    pub arbiter_owner: String,
    pub active_app: Option<String>,
    pub helper_available: bool,
    pub last_action_summary: Option<String>,
    pub estopped: bool,
}

#[derive(Debug)]
pub enum ComputerRouteError {
    BadRequest { code: &'static str, message: String },
    NotFound { code: &'static str, message: String },
    Conflict { code: &'static str, message: String },
    Internal { code: &'static str, message: String },
}

impl From<DbError> for ComputerRouteError {
    fn from(err: DbError) -> Self {
        match err {
            DbError::InvalidInput { code, message } => Self::BadRequest { code, message },
            DbError::NotFound { code, message } => Self::NotFound { code, message },
            DbError::Conflict { code, message } => Self::Conflict { code, message },
            DbError::Forbidden { code, message } => Self::Conflict { code, message },
            other => Self::Internal {
                code: "db_error",
                message: other.to_string(),
            },
        }
    }
}

struct LoadedBotPolicyContext {
    canonical_bot_id: String,
    bot_state: BotState,
    autonomy_level: AutonomyLevel,
    policy_epoch: i64,
    binding_generation: i64,
    estop: bool,
    capabilities: Vec<BotCapability>,
    guards: Vec<BotGuard>,
}

struct BotHelperSlot {
    client: Arc<AsyncMutex<HelperClient>>,
    cancel_tx: watch::Sender<Option<String>>,
    managed_pid: Arc<ManagedChildPid>,
    runtime_dir: PathBuf,
}

impl BotHelperSlot {
    fn force_cancel_and_kill(&self, reason: &str) {
        let _ = self.cancel_tx.send(Some(reason.to_string()));
        self.managed_pid.force_kill_if_live();
    }

    async fn terminate_and_cleanup(&self, reason: &str) {
        self.force_cancel_and_kill(reason);
        if let Ok(mut guard) = timeout(Duration::from_millis(500), self.client.lock()).await {
            guard.terminate().await;
        }
        let _ = fs::remove_dir_all(&self.runtime_dir);
    }
}

#[derive(Default)]
struct BackgroundQueue {
    accepted: Arc<AsyncMutex<bool>>,
    participants: usize,
}

struct BackgroundPress<'a> {
    pending: &'a StdMutex<HashMap<String, BackgroundQueue>>,
    payload: &'a str,
    accepted: Arc<AsyncMutex<bool>>,
    owner: bool,
}

impl Drop for BackgroundPress<'_> {
    fn drop(&mut self) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = pending.get_mut(self.payload)
            && Arc::ptr_eq(&queue.accepted, &self.accepted)
        {
            queue.participants -= 1;
            if self.owner || queue.participants == 0 {
                pending.remove(self.payload);
            }
        }
    }
}

struct BotActionArbiterGuard<'a> {
    manager: &'a ComputerUseManager,
    bot_id: String,
    active_app: Option<String>,
    summary: Option<String>,
    estopped: bool,
}

impl Drop for BotActionArbiterGuard<'_> {
    fn drop(&mut self) {
        {
            let mut reg = self
                .manager
                .takeover
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            reg.finish_bot_action(&self.bot_id, self.active_app.take(), self.summary.take());
        }
        let _ = self.manager.status_tx.send(ComputerStreamUpdate {
            bot_id: Some(self.bot_id.clone()),
            estopped: self.estopped,
        });
    }
}

#[derive(Default)]
struct HelperCircuitBreaker {
    crash_times: VecDeque<Instant>,
    open_until: Option<Instant>,
}

impl HelperCircuitBreaker {
    fn is_open(&mut self, now: Instant) -> bool {
        if let Some(until) = self.open_until {
            if now < until {
                return true;
            }
            self.open_until = None;
            self.crash_times.clear();
        }
        false
    }

    fn record_crash(&mut self, now: Instant) {
        while let Some(&oldest) = self.crash_times.front() {
            if now.saturating_duration_since(oldest) > CIRCUIT_CRASH_WINDOW {
                self.crash_times.pop_front();
            } else {
                break;
            }
        }
        self.crash_times.push_back(now);
        if self.crash_times.len() >= CIRCUIT_CRASH_THRESHOLD {
            self.open_until = Some(now + CIRCUIT_COOLDOWN);
        }
    }

    fn record_success(&mut self) {
        self.crash_times.clear();
        self.open_until = None;
    }
}

pub struct ComputerUseManager {
    helper_override: StdMutex<Option<PathBuf>>,
    rpc_timeout: StdMutex<Duration>,
    dry_run_os_commands: AtomicBool,
    estop_epoch: AtomicU64,
    sessions: AsyncMutex<HashMap<String, Arc<BotHelperSlot>>>,
    pending_background_presses: StdMutex<HashMap<String, BackgroundQueue>>,
    bot_exec_locks: StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    bot_cancels: StdMutex<HashMap<String, watch::Sender<Option<String>>>>,
    circuit_breaker: StdMutex<HelperCircuitBreaker>,
    takeover: StdMutex<TakeoverRegistry>,
    tree_diffs: StdMutex<TreeDiffStore>,
    status_tx: broadcast::Sender<ComputerStreamUpdate>,
}

impl Default for ComputerUseManager {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::capability::ComputerUseHelper for ComputerUseManager {
    fn helper_installed(&self) -> bool {
        self.helper_binary().is_some()
    }
}

impl ComputerUseManager {
    pub fn new() -> Self {
        let (status_tx, _) = broadcast::channel(128);
        Self {
            helper_override: StdMutex::new(None),
            rpc_timeout: StdMutex::new(DEFAULT_RPC_TIMEOUT),
            dry_run_os_commands: AtomicBool::new(false),
            estop_epoch: AtomicU64::new(0),
            sessions: AsyncMutex::new(HashMap::new()),
            pending_background_presses: StdMutex::new(HashMap::new()),
            bot_exec_locks: StdMutex::new(HashMap::new()),
            bot_cancels: StdMutex::new(HashMap::new()),
            circuit_breaker: StdMutex::new(HelperCircuitBreaker::default()),
            takeover: StdMutex::new(TakeoverRegistry::default()),
            tree_diffs: StdMutex::new(TreeDiffStore::default()),
            status_tx,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_test_helper(helper_bin: PathBuf, rpc_timeout: Duration) -> Self {
        let mgr = Self::new();
        mgr.set_test_helper(Some(helper_bin));
        mgr.set_rpc_timeout(rpc_timeout);
        mgr.set_dry_run_os_commands(true);
        mgr
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_helper(&self, helper_bin: Option<PathBuf>) {
        let mut guard = self
            .helper_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = helper_bin;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_rpc_timeout(&self, timeout: Duration) {
        let mut guard = self
            .rpc_timeout
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = timeout;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_dry_run_os_commands(&self, dry_run: bool) {
        self.dry_run_os_commands.store(dry_run, Ordering::Release);
    }

    #[cfg(test)]
    fn reset_circuit_breaker(&self) {
        let mut guard = self
            .circuit_breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.record_success();
    }

    pub fn subscribe_updates(&self) -> broadcast::Receiver<ComputerStreamUpdate> {
        self.status_tx.subscribe()
    }

    pub fn helper_binary(&self) -> Option<PathBuf> {
        let override_bin = self
            .helper_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        if let Some(path) = override_bin {
            return path.is_file().then_some(path);
        }
        discover_helper_binary()
    }

    fn current_rpc_timeout(&self) -> Duration {
        *self
            .rpc_timeout
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn bot_exec_lock(&self, bot_id: &str) -> Arc<AsyncMutex<()>> {
        let mut map = self
            .bot_exec_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            map.entry(bot_id.to_string())
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }

    fn arm_bot_cancel(&self, bot_id: &str) -> watch::Receiver<Option<String>> {
        let mut map = self
            .bot_cancels
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = map.get(bot_id)
            && existing.borrow().is_none()
        {
            return existing.subscribe();
        }
        let (tx, rx) = watch::channel(None);
        map.insert(bot_id.to_string(), tx);
        rx
    }

    fn trigger_bot_cancel(&self, bot_id: &str, reason: &str) {
        let removed = {
            let mut map = self
                .bot_cancels
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.remove(bot_id)
        };
        if let Some(tx) = removed {
            let _ = tx.send(Some(reason.to_string()));
        }
    }

    fn trigger_all_bot_cancels(&self, reason: &str) {
        let drained: Vec<watch::Sender<Option<String>>> = {
            let mut map = self
                .bot_cancels
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.drain().map(|(_, tx)| tx).collect()
        };
        for tx in drained {
            let _ = tx.send(Some(reason.to_string()));
        }
    }

    fn circuit_breaker_is_open(&self) -> bool {
        self.circuit_breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_open(Instant::now())
    }

    fn circuit_breaker_record_crash(&self) {
        self.circuit_breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .record_crash(Instant::now());
    }

    fn circuit_breaker_record_success(&self) {
        self.circuit_breaker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .record_success();
    }

    pub fn bot_session_snapshot(&self, bot_id: &str) -> BotTakeoverSession {
        self.takeover
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot(bot_id)
    }

    fn bot_stop_generation(&self, bot_id: &str) -> u64 {
        self.takeover
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stop_generation(bot_id)
    }

    pub fn bot_stream_snapshot(
        &self,
        bot_id: &str,
        estop_active: bool,
    ) -> BotComputerStreamSnapshot {
        let session = self.bot_session_snapshot(bot_id);
        let helper_available = self.helper_binary().is_some();
        if estop_active {
            return BotComputerStreamSnapshot {
                takeover_state: TakeoverState::Estopped.as_str().to_string(),
                arbiter_owner: ArbiterOwner::None.as_str().to_string(),
                active_app: None,
                helper_available,
                last_action_summary: session.last_action_summary,
                estopped: true,
            };
        }
        let takeover_state = if session.takeover_state == TakeoverState::Estopped {
            TakeoverState::Idle.as_str().to_string()
        } else {
            session.takeover_state.as_str().to_string()
        };
        BotComputerStreamSnapshot {
            takeover_state,
            arbiter_owner: session.arbiter_owner.as_str().to_string(),
            active_app: session.active_app,
            helper_available,
            last_action_summary: session.last_action_summary,
            estopped: false,
        }
    }

    pub(crate) async fn status(
        &self,
        db: &Arc<DeskDb>,
        scope: RecallProjectScope,
    ) -> Result<ComputerStatusResponse, ComputerRouteError> {
        let estop_active = run_db(db, |d| d.is_estop_active()).await?;
        let helper_bin = self.helper_binary();
        let helper_available = helper_bin.is_some();
        let helper_path = helper_bin.as_ref().map(|p| p.to_string_lossy().to_string());

        let (platform, accessibility_granted, screen_recording_granted, session_locked, signing) =
            if let Some(ref bin) = helper_bin {
                if let Some(probe) = probe_helper_permissions(bin).await {
                    (
                        probe.platform,
                        probe.accessibility,
                        probe.screen_recording,
                        probe.session_locked,
                        probe.signing,
                    )
                } else {
                    (
                        current_platform_name().to_string(),
                        false,
                        false,
                        false,
                        None,
                    )
                }
            } else {
                (
                    current_platform_name().to_string(),
                    false,
                    false,
                    false,
                    None,
                )
            };

        let mut active_sessions = self
            .takeover
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active_sessions();
        if scope.is_restricted() {
            active_sessions = run_db(db, move |d| {
                let aliases = Registry::aliases(d)?;
                let mut visible = Vec::new();
                for session in active_sessions {
                    if bot_in_scope(d, &aliases, &scope, &session.bot_id)? {
                        visible.push(session);
                    }
                }
                Ok(visible)
            })
            .await?;
        }

        Ok(ComputerStatusResponse {
            platform,
            helper_available,
            helper_path,
            accessibility_granted,
            screen_recording_granted,
            session_locked,
            signing,
            active_sessions,
            estop_active,
        })
    }

    pub async fn open_permissions(
        &self,
        pane: PermissionPane,
    ) -> Result<OpenPermissionsResponse, ComputerRouteError> {
        let helper_bin = self.helper_binary();
        let dry_run = self.dry_run_os_commands.load(Ordering::Acquire);
        open_permissions_pane(helper_bin.as_deref(), pane, dry_run)
            .await
            .map_err(|message| ComputerRouteError::Internal {
                code: "open_permissions_failed",
                message,
            })?;
        Ok(OpenPermissionsResponse {
            ok: true,
            pane: pane.as_str().to_string(),
        })
    }

    pub async fn reset_permissions(&self, scope: PermissionResetScope) -> ResetPermissionsResponse {
        let dry_run = self.dry_run_os_commands.load(Ordering::Acquire);
        let commands = reset_tcc_permissions(scope, dry_run).await;
        ResetPermissionsResponse { ok: true, commands }
    }

    pub fn clear_estop_state(&self) {
        {
            let mut reg = self
                .takeover
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            reg.clear_estop_all();
        }
        let _ = self.status_tx.send(ComputerStreamUpdate {
            bot_id: None,
            estopped: false,
        });
    }

    pub async fn handle_takeover(
        &self,
        db: &Arc<DeskDb>,
        bot_id: &str,
        mode: TakeoverMode,
    ) -> Result<ComputerTakeoverResponse, ComputerRouteError> {
        let bid = bot_id.to_string();
        let (canonical_bot_id, estop_active) = run_db(db, move |d| {
            let bot = d.get_bot(&bid)?;
            let canonical = bot
                .get("botId")
                .and_then(Value::as_str)
                .unwrap_or(&bid)
                .to_string();
            let estop = d.is_estop_active()?;
            Ok((canonical, estop))
        })
        .await?;

        if mode == TakeoverMode::Stop {
            let stopped = self.stop_bot(db, &canonical_bot_id).await?;
            return Ok(ComputerTakeoverResponse {
                bot_id: stopped.bot_id,
                takeover_state: stopped.takeover_state,
                arbiter_owner: stopped.arbiter_owner,
            });
        }

        let session = {
            let mut reg = self
                .takeover
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !estop_active {
                reg.clear_estop_for_bot(&canonical_bot_id);
            }
            reg.apply_mode(&canonical_bot_id, mode, estop_active)
                .map_err(|err| ComputerRouteError::Conflict {
                    code: err.reason_code(),
                    message: format!("Cannot change takeover mode: {}", err.reason_code()),
                })?
        };

        if mode == TakeoverMode::UserTakeover {
            self.trigger_bot_cancel(&canonical_bot_id, "user_takeover_active");
            self.terminate_bot_helper(&canonical_bot_id, "user_takeover_active")
                .await;
        }

        let _ = self.status_tx.send(ComputerStreamUpdate {
            bot_id: Some(canonical_bot_id.clone()),
            estopped: estop_active,
        });

        Ok(ComputerTakeoverResponse {
            bot_id: session.bot_id,
            takeover_state: session.takeover_state.as_str().to_string(),
            arbiter_owner: session.arbiter_owner.as_str().to_string(),
        })
    }

    pub async fn stop_bot(
        &self,
        db: &Arc<DeskDb>,
        bot_id: &str,
    ) -> Result<ComputerStopResponse, ComputerRouteError> {
        let bid = bot_id.to_string();
        let canonical_bot_id = run_db(db, move |d| {
            let bot = d.get_bot(&bid)?;
            Ok(bot
                .get("botId")
                .and_then(Value::as_str)
                .unwrap_or(&bid)
                .to_string())
        })
        .await?;

        let session = {
            let mut reg = self
                .takeover
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            reg.stop_bot(&canonical_bot_id)
        };
        self.trigger_bot_cancel(&canonical_bot_id, "stopped_by_user");
        self.terminate_bot_helper(&canonical_bot_id, "stopped_by_user")
            .await;
        {
            let mut diffs = self
                .tree_diffs
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            diffs.clear_bot(&canonical_bot_id);
        }

        let _ = self.status_tx.send(ComputerStreamUpdate {
            bot_id: Some(canonical_bot_id.clone()),
            estopped: false,
        });

        Ok(ComputerStopResponse {
            bot_id: session.bot_id,
            stopped: true,
            takeover_state: session.takeover_state.as_str().to_string(),
            arbiter_owner: session.arbiter_owner.as_str().to_string(),
        })
    }

    pub async fn terminate_all_helpers(&self) {
        self.estop_epoch.fetch_add(1, Ordering::AcqRel);
        {
            let mut reg = self
                .takeover
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            reg.apply_estop_all();
        }
        self.trigger_all_bot_cancels("estop_active");

        let drained: Vec<Arc<BotHelperSlot>> = {
            let mut map = self.sessions.lock().await;
            map.drain().map(|(_, slot)| slot).collect()
        };
        for slot in &drained {
            slot.force_cancel_and_kill("estop_active");
        }
        for slot in drained {
            slot.terminate_and_cleanup("estop_active").await;
        }
        {
            let mut diffs = self
                .tree_diffs
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            diffs.clear_all();
        }
        let _ = self.status_tx.send(ComputerStreamUpdate {
            bot_id: None,
            estopped: true,
        });
    }

    #[cfg(test)]
    async fn active_helper_count(&self) -> usize {
        self.sessions.lock().await.len()
    }

    fn join_background_queue<'a>(&'a self, payload: &'a str) -> BackgroundPress<'a> {
        let pending = &self.pending_background_presses;
        let mut presses = pending.lock().unwrap_or_else(|e| e.into_inner());
        let queue = presses.entry(payload.to_owned()).or_default();
        queue.participants += 1;
        BackgroundPress {
            pending,
            payload,
            accepted: Arc::clone(&queue.accepted),
            owner: false,
        }
    }

    pub async fn execute_action(
        &self,
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        bot_id: &str,
        req: ComputerActionRequest,
    ) -> Result<ComputerActionResponse, ComputerRouteError> {
        let method = req.method.trim().to_string();
        if !is_supported_computer_method(&method) {
            return Err(ComputerRouteError::BadRequest {
                code: "unsupported_computer_method",
                message: format!("Unsupported computer action method: {method}"),
            });
        }
        if !req.params.is_object() {
            return Err(ComputerRouteError::BadRequest {
                code: "invalid_computer_params",
                message: "params must be a JSON object".to_string(),
            });
        }

        let schema_key = format!("computer_{method}");
        if let Some(schema) = builtin_tool_input_schema(&schema_key)
            && let Err(err) = validate_args(&req.params, &schema)
        {
            return Err(ComputerRouteError::BadRequest {
                code: "invalid_computer_params",
                message: err.to_string(),
            });
        }

        if let Some(raw_bundle) = req.params.get("bundleId")
            && !raw_bundle.is_null()
        {
            let valid = raw_bundle
                .as_str()
                .is_some_and(|s| s == s.trim() && is_valid_bundle_id(s));
            if !valid {
                return Err(ComputerRouteError::BadRequest {
                    code: "invalid_computer_params",
                    message: "bundleId must be a valid bundle identifier".to_string(),
                });
            }
        }

        let background_click = method == "click" && req.params.get("backgroundButton").is_some();
        if background_click {
            let title = req.params["backgroundButton"].as_str().unwrap_or_default();
            let valid_fields = req.params.as_object().is_some_and(|fields| {
                fields.contains_key("windowId")
                    && fields
                        .keys()
                        .all(|k| matches!(k.as_str(), "bundleId" | "windowId" | "backgroundButton"))
            });
            if !valid_fields
                || title.is_empty()
                || title != title.trim()
                || title.chars().any(|ch| {
                    matches!(
                        CodePointMapData::<GeneralCategory>::new().get(ch),
                        GeneralCategory::Control | GeneralCategory::Format
                    )
                })
            {
                return Err(ComputerRouteError::BadRequest {
                    code: "invalid_computer_params",
                    message: "background clicks require only bundleId, windowId and an exact backgroundButton title".to_string(),
                });
            }
        }

        let initial_estop_epoch = self.estop_epoch.load(Ordering::Acquire);
        let bid = bot_id.to_string();
        let policy_ctx = run_db(db, move |d| load_bot_policy_context(d, &bid)).await?;
        let canonical_bot_id = policy_ctx.canonical_bot_id.clone();
        let initial_stop_gen = self.bot_stop_generation(&canonical_bot_id);

        if policy_ctx.estop || policy_ctx.bot_state == BotState::Estopped {
            self.terminate_all_helpers().await;
            return Ok(denied_response("estop_active"));
        }

        {
            let mut reg = self
                .takeover
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Err(err) = reg.ensure_bot_can_act(&canonical_bot_id) {
                return Ok(denied_response(err.reason_code()));
            }
        }

        if let Err(violation) = validate_action_safety(&method, &req.params) {
            return Ok(denied_response(&violation.reason));
        }

        let (action_class, reversible) =
            classify_computer_method(&method, &req.params, &policy_ctx.capabilities);
        let payload_sha256 = compute_action_payload_sha256(&canonical_bot_id, &method, &req.params);
        let decision = evaluate_computer_policy(
            &policy_ctx,
            &method,
            &req.params,
            action_class,
            reversible,
            &payload_sha256,
        );

        let bundle_opt = extract_bundle_id(&req.params).map(ToString::to_string);
        let approval_id = req
            .approval_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let eligible = match decision.effect {
            DecisionEffect::Allow => true,
            DecisionEffect::Ask => approval_id.is_some(),
            DecisionEffect::Deny => false,
        };
        let mut press =
            (background_click && eligible).then(|| self.join_background_queue(&payload_sha256));
        let validation = if let Some(press) = &press {
            let accepted = Arc::clone(&press.accepted).lock_owned().await;
            if *accepted {
                return Ok(denied_response("background_click_in_progress"));
            }
            Some(accepted)
        } else {
            None
        };

        let consumed_approval_id = match decision.effect {
            DecisionEffect::Deny => {
                return Ok(denied_response(&decision.reason_code));
            }
            DecisionEffect::Ask => {
                if let Some(raw_aid) = approval_id {
                    let aid = raw_aid.to_string();
                    let bid_for_cas = canonical_bot_id.clone();
                    let sha_for_cas = payload_sha256.clone();
                    let class_for_cas = decision.effective_class.as_str().to_string();
                    let expected_epoch = policy_ctx.policy_epoch;
                    let cas_res = run_db(db, move |d| {
                        d.consume_approved_bot_approval_once(
                            &bid_for_cas,
                            &aid,
                            &class_for_cas,
                            &sha_for_cas,
                            expected_epoch,
                            "local-human",
                        )
                    })
                    .await;
                    if let Err(err) = cas_res {
                        let reason = match err {
                            DbError::Conflict { code, .. }
                            | DbError::NotFound { code, .. }
                            | DbError::Forbidden { code, .. }
                            | DbError::InvalidInput { code, .. } => code.to_string(),
                            other => other.to_string(),
                        };
                        return Ok(denied_response(&reason));
                    }
                    sync_db_events_and_notify(db, realtime).await;
                    Some(raw_aid.to_string())
                } else {
                    let bid_for_create = canonical_bot_id.clone();
                    let run_id = format!("cu-run-{}", Uuid::new_v4().simple());
                    let action_id =
                        format!("{COMPUTER_USE_ACTION_ID_PREFIX}{}", Uuid::new_v4().simple());
                    let eff_class_str = decision.effective_class.as_str().to_string();
                    let sha_for_create = payload_sha256.clone();
                    let ttl_sec = decision
                        .approval_ttl_sec
                        .unwrap_or(GENERAL_APPROVAL_TTL_SEC);
                    let created = run_db(db, move |d| {
                        d.create_bot_approval_bound(CreateBotApprovalBoundInput {
                            bot_id: &bid_for_create,
                            run_id: &run_id,
                            action_id: &action_id,
                            action_class: &eff_class_str,
                            reversible,
                            tainted: false,
                            payload_sha256: &sha_for_create,
                            ttl_sec,
                            channel: Some("computer_use"),
                        })
                    })
                    .await?;
                    let approval_id = created
                        .get("approvalId")
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    {
                        let mut reg = self
                            .takeover
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        reg.mark_waiting_approval(
                            &canonical_bot_id,
                            bundle_opt,
                            Duration::from_secs(ttl_sec),
                        );
                    }
                    let _ = self.status_tx.send(ComputerStreamUpdate {
                        bot_id: Some(canonical_bot_id.clone()),
                        estopped: false,
                    });
                    sync_db_events_and_notify(db, realtime).await;
                    return Ok(ComputerActionResponse {
                        status: "approval_required".to_string(),
                        approval_id,
                        reason: Some(decision.reason_code),
                        result: None,
                        tree_diff: None,
                        untrusted: None,
                    });
                }
            }
            DecisionEffect::Allow => None,
        };

        if let (Some(mut accepted), Some(press)) = (validation, &mut press) {
            *accepted = true;
            press.owner = true;
        }
        let exec_lock = self.bot_exec_lock(&canonical_bot_id);
        let _exec_guard = exec_lock.lock().await;

        match run_db(db, |d| d.is_estop_active()).await {
            Ok(true) => {
                self.terminate_all_helpers().await;
                return Ok(denied_response("estop_active"));
            }
            Ok(false) => {}
            Err(_) => {
                return Ok(denied_response("estop_check_unavailable"));
            }
        }
        if self.circuit_breaker_is_open() {
            return Ok(denied_response("helper_circuit_open"));
        }

        let mut bot_cancel_rx = self.arm_bot_cancel(&canonical_bot_id);
        {
            let mut reg = self
                .takeover
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if self.estop_epoch.load(Ordering::Acquire) != initial_estop_epoch {
                return Ok(denied_response("estop_active"));
            }
            if let Err(err) = reg.begin_bot_action_checked(
                &canonical_bot_id,
                bundle_opt.clone(),
                initial_stop_gen,
            ) {
                return Ok(denied_response(err.reason_code()));
            }
        }
        let mut arbiter_guard = BotActionArbiterGuard {
            manager: self,
            bot_id: canonical_bot_id.clone(),
            active_app: None,
            summary: None,
            estopped: false,
        };
        let early_cancel = bot_cancel_rx.borrow().clone();
        if let Some(reason) = early_cancel {
            arbiter_guard.estopped = reason == "estop_active";
            return Ok(denied_response(&reason));
        }
        let _ = self.status_tx.send(ComputerStreamUpdate {
            bot_id: Some(canonical_bot_id.clone()),
            estopped: false,
        });

        let is_write = !is_read_computer_method(&method);
        let rpc_result = match self
            .call_bot_helper(
                &canonical_bot_id,
                &method,
                req.params.clone(),
                &mut bot_cancel_rx,
            )
            .await
        {
            Ok(val) => {
                self.circuit_breaker_record_success();
                val
            }
            Err(err) => {
                arbiter_guard.estopped =
                    self.estop_epoch.load(Ordering::Acquire) != initial_estop_epoch;
                return Ok(helper_error_to_action_response(err, is_write));
            }
        };

        let active_app_after = rpc_result
            .get("appName")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| {
                rpc_result
                    .get("bundleId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .or(bundle_opt.clone());
        let summary = build_action_summary(&method, active_app_after.as_deref(), &rpc_result);
        arbiter_guard.active_app = active_app_after;
        arbiter_guard.summary = Some(summary);

        let background_unverified = background_click
            && (rpc_result["method"] != "ax_background"
                || rpc_result["performed"] != true
                || rpc_result["verified"] != true);
        if background_unverified
            || (is_write && rpc_result.get("verified").and_then(Value::as_bool) == Some(false))
        {
            return Ok(ComputerActionResponse {
                status: "unverified".to_string(),
                approval_id: consumed_approval_id,
                reason: Some(
                    if background_click {
                        "background_press_unverified"
                    } else {
                        "value_mismatch"
                    }
                    .to_string(),
                ),
                result: Some(rpc_result),
                tree_diff: None,
                untrusted: None,
            });
        }

        let (final_result, tree_diff, untrusted) = if method == "get_app_state" {
            let diff_bundle = rpc_result
                .get("bundleId")
                .and_then(Value::as_str)
                .or(bundle_opt.as_deref())
                .unwrap_or("unknown");
            let nodes: Vec<AxNodeSnapshot> = rpc_result
                .get("nodes")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let raw_diff = {
                let mut store = self
                    .tree_diffs
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                store.record_and_diff(&canonical_bot_id, diff_bundle, nodes)
            };
            let fenced_diff = frame_untrusted_output(&raw_diff);
            let annotated_result = annotate_untrusted_result(rpc_result);
            (annotated_result, Some(fenced_diff), Some(true))
        } else {
            (rpc_result, None, None)
        };

        drop(arbiter_guard);

        Ok(ComputerActionResponse {
            status: "executed".to_string(),
            approval_id: consumed_approval_id,
            reason: None,
            result: Some(final_result),
            tree_diff,
            untrusted,
        })
    }

    async fn call_bot_helper(
        &self,
        bot_id: &str,
        method: &str,
        params: Value,
        bot_cancel: &mut watch::Receiver<Option<String>>,
    ) -> Result<Value, HelperClientError> {
        let slot = match self.get_or_spawn_bot_helper(bot_id).await {
            Ok(slot) => slot,
            Err(err) => {
                if matches!(
                    err,
                    HelperClientError::EarlyExit(_) | HelperClientError::StartupTimeout
                ) {
                    self.circuit_breaker_record_crash();
                }
                return Err(err);
            }
        };

        let mut slot_cancel = slot.cancel_tx.subscribe();
        let call_res = {
            let mut guard = slot.client.lock().await;
            guard
                .call_cancellable(method, params, &mut slot_cancel, bot_cancel)
                .await
        };
        match call_res {
            Ok(val) => Ok(val),
            Err(err) => {
                let should_drop = matches!(
                    err,
                    HelperClientError::Timeout(_)
                        | HelperClientError::Disconnected(_)
                        | HelperClientError::Protocol(_)
                        | HelperClientError::CancelledBeforeSend(_)
                        | HelperClientError::CancelledAfterSend(_)
                );
                if matches!(
                    err,
                    HelperClientError::Timeout(_)
                        | HelperClientError::Disconnected(_)
                        | HelperClientError::Protocol(_)
                ) {
                    self.circuit_breaker_record_crash();
                }
                if should_drop {
                    self.drop_if_same_slot(bot_id, &slot).await;
                }
                Err(err)
            }
        }
    }

    async fn get_or_spawn_bot_helper(
        &self,
        bot_id: &str,
    ) -> Result<Arc<BotHelperSlot>, HelperClientError> {
        let existing = {
            let map = self.sessions.lock().await;
            map.get(bot_id).cloned()
        };
        if let Some(slot) = existing {
            let cancelled = slot.cancel_tx.borrow().is_some();
            let alive = if cancelled {
                false
            } else {
                let mut guard = slot.client.lock().await;
                guard.is_alive()
            };
            if alive {
                return Ok(slot);
            }
            self.drop_if_same_slot(bot_id, &slot).await;
        }

        let helper_bin = self
            .helper_binary()
            .ok_or(HelperClientError::HelperUnavailable)?;
        let config = HelperSpawnConfig::for_binary(helper_bin, self.current_rpc_timeout());
        let client = HelperClient::spawn_and_connect(&config).await?;
        let managed_pid = client.managed_pid();
        let runtime_dir = client.runtime_dir().to_path_buf();
        let (cancel_tx, _) = watch::channel(None);
        let slot = Arc::new(BotHelperSlot {
            client: Arc::new(AsyncMutex::new(client)),
            cancel_tx,
            managed_pid,
            runtime_dir,
        });

        let replaced = {
            let mut map = self.sessions.lock().await;
            map.insert(bot_id.to_string(), Arc::clone(&slot))
        };
        if let Some(old) = replaced {
            old.terminate_and_cleanup("replaced").await;
        }
        Ok(slot)
    }

    async fn drop_if_same_slot(&self, bot_id: &str, target: &Arc<BotHelperSlot>) {
        let removed = {
            let mut map = self.sessions.lock().await;
            let matches_target = map
                .get(bot_id)
                .is_some_and(|existing| Arc::ptr_eq(existing, target));
            if matches_target {
                map.remove(bot_id)
            } else {
                None
            }
        };
        if let Some(slot) = removed {
            slot.terminate_and_cleanup("evicted").await;
        }
    }

    async fn terminate_bot_helper(&self, bot_id: &str, reason: &str) {
        let removed = {
            let mut map = self.sessions.lock().await;
            map.remove(bot_id)
        };
        if let Some(slot) = removed {
            slot.terminate_and_cleanup(reason).await;
        }
    }
}

fn frame_untrusted_output(raw: &str) -> String {
    let escaped = raw.replace(UNTRUSTED_CLOSE_TAG, "<\\/computer_use_untrusted_output>");
    format!("{UNTRUSTED_OPEN_TAG}\n{escaped}\n{UNTRUSTED_CLOSE_TAG}")
}

fn annotate_untrusted_result(mut result: Value) -> Value {
    if let Some(obj) = result.as_object_mut() {
        obj.insert("untrusted".to_string(), Value::Bool(true));
        obj.insert(
            "provenance".to_string(),
            Value::String("computer_use_untrusted_output".to_string()),
        );
    }
    result
}

fn load_bot_policy_context(db: &DeskDb, bot_id: &str) -> Result<LoadedBotPolicyContext, DbError> {
    let bot = db.get_bot(bot_id)?;
    let canonical_bot_id = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    let estop = db.is_estop_active()?;

    db.with_conn(|conn| {
        let row: Option<(String, i64, i64, i64)> = conn
            .query_row(
                "SELECT state, autonomy_level, policy_epoch, binding_generation \
                 FROM bots WHERE bot_id = ?1 LIMIT 1",
                [&canonical_bot_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((state_str, autonomy_raw, policy_epoch, binding_generation)) = row else {
            return Err(DbError::NotFound {
                code: "bot_not_found",
                message: format!("Bot {canonical_bot_id} not found"),
            });
        };
        let bot_state = match state_str.as_str() {
            "active" => BotState::Active,
            "paused" => BotState::Paused,
            "estopped" => BotState::Estopped,
            _ => BotState::Archived,
        };
        let autonomy_level =
            AutonomyLevel::from_u8(autonomy_raw.clamp(0, 3) as u8).unwrap_or(AutonomyLevel::L0);

        let mut capabilities = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?1")?;
            let rows = stmt.query_map([&canonical_bot_id], |r| {
                Ok(BotCapability {
                    bot_id: canonical_bot_id.clone(),
                    capability: r.get(0)?,
                    scope_json: r.get(1)?,
                })
            })?;
            for item in rows {
                capabilities.push(item?);
            }
        }

        let mut guards = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT guard, mode, daily_cap, per_action_cap_minor, tz \
                 FROM bot_guards WHERE bot_id = ?1",
            )?;
            let rows = stmt.query_map([&canonical_bot_id], |r| {
                let mode_str: String = r.get(1)?;
                let mode = match mode_str.as_str() {
                    "daily_allowance" => GuardMode::DailyAllowance,
                    "deny" => GuardMode::Deny,
                    _ => GuardMode::AskEveryTime,
                };
                let daily_cap = r
                    .get::<_, Option<i64>>(2)?
                    .and_then(|v| u64::try_from(v).ok());
                let per_action_cap_minor = r
                    .get::<_, Option<i64>>(3)?
                    .and_then(|v| u64::try_from(v).ok());
                Ok(BotGuard {
                    bot_id: canonical_bot_id.clone(),
                    guard: r.get(0)?,
                    mode,
                    daily_cap,
                    per_action_cap_minor,
                    tz: r.get(4)?,
                })
            })?;
            for item in rows {
                guards.push(item?);
            }
        }

        Ok(LoadedBotPolicyContext {
            canonical_bot_id,
            bot_state,
            autonomy_level,
            policy_epoch,
            binding_generation,
            estop,
            capabilities,
            guards,
        })
    })
}

pub fn classify_computer_method(
    method: &str,
    params: &Value,
    capabilities: &[BotCapability],
) -> (ActionClass, bool) {
    if is_read_computer_method(method) {
        return (ActionClass::ReadLocal, true);
    }
    if method == "press_key"
        && params
            .get("allowSystemShortcut")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return (ActionClass::Destructive, false);
    }
    if matches!(method, "activate_app" | "launch_app") {
        return (ActionClass::WriteExternal, true);
    }
    if let Some(bundle_id) = extract_bundle_id(params) {
        return (classify_computer_app_write(capabilities, bundle_id), true);
    }
    (ActionClass::WriteExternal, true)
}

fn evaluate_computer_policy(
    ctx: &LoadedBotPolicyContext,
    method: &str,
    params: &Value,
    action_class: ActionClass,
    reversible: bool,
    payload_sha256: &str,
) -> PolicyDecision {
    let tool_name = format!("computer.{method}");
    let raw_bundle = extract_bundle_id(params).unwrap_or("desktop");
    let target_kind = if extract_bundle_id(params).is_some() {
        TargetKind::App
    } else {
        TargetKind::Origin
    };
    let mut snapshot_caps = ctx.capabilities.clone();
    snapshot_caps.retain(|c| c.scope_json.len() >= 2 && c.scope_json.len() <= 16384);

    let policy_epoch_u64 = u64::try_from(ctx.policy_epoch.max(1)).unwrap_or(1);
    let binding_gen_u64 = u64::try_from(ctx.binding_generation.max(1)).unwrap_or(1);

    let snapshot = PolicySnapshot {
        bot_id: ctx.canonical_bot_id.clone(),
        bot_state: ctx.bot_state,
        autonomy_level: ctx.autonomy_level,
        policy_epoch: policy_epoch_u64,
        binding_generation: Some(binding_gen_u64),
        estop: ctx.estop,
        chain_authority_ceiling: AutonomyLevel::L3,
        capabilities: snapshot_caps,
        connections: Vec::new(),
        guards: ctx.guards.clone(),
        guard_remaining_by_key: BTreeMap::new(),
        known_recipients: Vec::new(),
        scoped_write_external_targets: Vec::new(),
        allowed_repos: Vec::new(),
        credential_grants: Vec::new(),
        registered_tools: vec![RegisteredTool {
            tool: tool_name.clone(),
            class: action_class,
            reversible,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        }],
    };

    let envelope = ToolEnvelopeV1 {
        action_id: format!("cu-{}", Uuid::new_v4().simple()),
        bot_id: ctx.canonical_bot_id.clone(),
        run_id: format!("cu-run-{}", Uuid::new_v4().simple()),
        chain_id: format!("cu-chain-{}", Uuid::new_v4().simple()),
        tool: tool_name,
        class: action_class,
        route: ToolRoute::Host,
        reversible: Some(reversible),
        target: ActionTarget {
            kind: target_kind,
            value: raw_bundle.to_string(),
            url_sha256: None,
            element_sha256: None,
        },
        amount: None,
        payload_sha256: payload_sha256.to_string(),
        taint: false,
        policy_epoch: policy_epoch_u64,
        binding_generation: Some(binding_gen_u64),
        schema_sha256: None,
        tool_manifest_sha256: None,
        credential_id: None,
        in_room_handoff: None,
    };

    decide(&envelope, &snapshot)
}

pub fn compute_action_payload_sha256(bot_id: &str, method: &str, params: &Value) -> String {
    let canonical = canonical_json_string(&json!({
        "botId": bot_id,
        "method": method,
        "params": params
    }));
    let digest = Sha256::digest(canonical.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn canonical_json_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json_string).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            let mut sorted: BTreeMap<&str, &Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.as_str(), v);
            }
            let parts: Vec<String> = sorted
                .into_iter()
                .map(|(k, v)| {
                    let key_str = serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string());
                    format!("{key_str}:{}", canonical_json_string(v))
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

fn denied_response(reason: &str) -> ComputerActionResponse {
    ComputerActionResponse {
        status: "denied".to_string(),
        approval_id: None,
        reason: Some(reason.to_string()),
        result: None,
        tree_diff: None,
        untrusted: None,
    }
}

fn outcome_unknown_response(reason: &str) -> ComputerActionResponse {
    ComputerActionResponse {
        status: "outcome_unknown".to_string(),
        approval_id: None,
        reason: Some(reason.to_string()),
        result: None,
        tree_diff: None,
        untrusted: None,
    }
}

fn helper_error_to_action_response(
    err: HelperClientError,
    is_write: bool,
) -> ComputerActionResponse {
    match err {
        HelperClientError::CancelledBeforeSend(reason) => denied_response(&reason),
        HelperClientError::CancelledAfterSend(reason) if is_write => {
            outcome_unknown_response(&reason)
        }
        HelperClientError::CancelledAfterSend(reason) => denied_response(&reason),
        HelperClientError::Timeout(_) if is_write => outcome_unknown_response("helper_timeout"),
        HelperClientError::Timeout(_) => denied_response("helper_timeout"),
        HelperClientError::Disconnected(msg) if is_write => {
            outcome_unknown_response(&format!("helper_disconnected:{msg}"))
        }
        HelperClientError::Disconnected(msg) => {
            denied_response(&format!("helper_disconnected:{msg}"))
        }
        HelperClientError::Protocol(msg) if is_write => {
            outcome_unknown_response(&format!("helper_protocol_error:{msg}"))
        }
        HelperClientError::Protocol(msg) => {
            denied_response(&format!("helper_protocol_error:{msg}"))
        }
        HelperClientError::HelperUnavailable => denied_response("helper_unavailable"),
        HelperClientError::UnsupportedPlatform => denied_response("unsupported_platform"),
        HelperClientError::RuntimeSetup(msg) => {
            denied_response(&format!("helper_runtime_setup:{msg}"))
        }
        HelperClientError::SpawnFailed(msg) => {
            denied_response(&format!("helper_spawn_failed:{msg}"))
        }
        HelperClientError::EarlyExit(msg) => denied_response(&format!("helper_early_exit:{msg}")),
        HelperClientError::StartupTimeout => denied_response("helper_startup_timeout"),
        HelperClientError::Unauthorized(msg) => {
            denied_response(&format!("helper_unauthorized:{msg}"))
        }
        HelperClientError::Rpc { code, message } => denied_response(&format!("{code}:{message}")),
    }
}

fn build_action_summary(method: &str, active_app: Option<&str>, result: &Value) -> String {
    if let Some(summary) = result
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return summary.to_string();
    }
    match active_app {
        Some(app) => format!("{method} ({app})"),
        None => method.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command as StdCommand, Stdio};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use af_desk_db::DeskDb;
    use af_desk_db::bot_policy::{ActionClass, BotCapability};
    use http::{Method, Request, StatusCode};
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::net::TcpStream;

    use crate::approved_recall::RecallProjectScope;
    use crate::computer_use::helper_client::{
        HelperClient, HelperClientError, HelperSpawnConfig, prepare_helper_runtime_files,
    };
    use crate::computer_use::protocol::{AxNodeSnapshot, ComputerActionRequest, TakeoverMode};
    use crate::computer_use::safety::{
        BLOCKED_BUNDLE_IDS, MAX_TEXT_INPUT_CHARS, is_blocked_bundle_id, is_dangerous_shortcut,
        validate_action_safety,
    };
    use crate::computer_use::takeover::{ArbiterOwner, TakeoverRegistry, TakeoverState};
    use crate::computer_use::tree_diff::{TreeDiffStore, compute_tree_diff};
    use crate::computer_use::{ComputerRouteError, ComputerUseManager, classify_computer_method};
    use crate::config::{Config, HostMode};
    use crate::event_hub::Batch4State;
    use crate::server::spawn_server;

    #[tokio::test]
    async fn background_reservation_is_scoped_and_released_on_cancellation() {
        let manager = ComputerUseManager::new();
        let pending = async {
            let invalid = manager.join_background_queue("first");
            let _checking = invalid.accepted.lock().await;
            std::future::pending::<()>().await;
        };
        let mut task = Box::pin(pending);
        tokio::select! {
            biased;
            _ = &mut task => panic!("expected pending press"),
            _ = std::future::ready(()) => {}
        }
        let mut valid = manager.join_background_queue("first");
        let same_batch = manager.join_background_queue("first");
        let other = manager.join_background_queue("other");
        assert!(valid.accepted.try_lock().is_err());
        assert!(!*other.accepted.try_lock().unwrap());
        drop(task);
        *valid.accepted.lock().await = true;
        valid.owner = true;
        drop(valid);
        let later = manager.join_background_queue("first");
        assert!(*same_batch.accepted.lock().await);
        drop(same_batch);
        assert!(!*later.accepted.lock().await);
        let retry = manager.join_background_queue("first");
        assert!(Arc::ptr_eq(&retry.accepted, &later.accepted));
        drop((retry, later, other));
        assert!(
            manager
                .pending_background_presses
                .lock()
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pending_invalid_approval_cannot_reject_an_approved_background_press() {
        let root = unique_temp_dir("approval-race");
        let helper = write_mock_helper_script(&root, "unverified_write", None);
        let mgr = ComputerUseManager::with_test_helper(helper, Duration::from_secs(5));
        let db = open_test_db(&root);
        let bot = create_test_bot(&db, "Approval Race", 3);
        let rt = Arc::new(Batch4State::default());
        let params =
            json!({"bundleId":"com.example.button","windowId":17,"backgroundButton":"유지"});
        let payload = super::compute_action_payload_sha256(&bot, "click", &params);
        let request = |approval_id| ComputerActionRequest {
            method: "click".to_owned(),
            params: params.clone(),
            approval_id,
        };
        let first = mgr
            .execute_action(&db, &rt, &bot, request(None))
            .await
            .unwrap();
        assert_eq!(first.status, "approval_required");
        let aid = first.approval_id.unwrap();
        db.approve_bot_approval_only(&bot, &aid, "local-human")
            .unwrap();
        let invalid = mgr.join_background_queue(&payload);
        let checking = invalid.accepted.lock().await;
        let valid = mgr.execute_action(&db, &rt, &bot, request(Some(aid.clone())));
        tokio::pin!(valid);
        let ready = async {
            loop {
                if mgr.pending_background_presses.lock().unwrap()[&payload].participants == 2 {
                    break;
                }
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            result = &mut valid => panic!("premature decision: {:?}", result.unwrap().reason),
            _ = ready => (),
            _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("valid click never queued"),
        }
        drop(checking);
        drop(invalid);
        let result = valid.await.unwrap();
        assert_eq!(result.status, "unverified", "{:?}", result.reason);
        assert_eq!(result.approval_id.as_deref(), Some(aid.as_str()));
        let retry = mgr
            .execute_action(&db, &rt, &bot, request(Some(aid)))
            .await
            .unwrap();
        assert_eq!(retry.status, "denied");
        mgr.terminate_all_helpers().await;
        fs::remove_dir_all(root).unwrap();
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("af-cu-test-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn migrations_dir() -> PathBuf {
        af_desk_db::test_support::migrations_dir()
    }

    fn open_test_db(dir: &Path) -> Arc<DeskDb> {
        let db =
            DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open test db");
        Arc::new(db)
    }

    fn create_test_bot(db: &DeskDb, name: &str, autonomy_level: i64) -> String {
        let created = db
            .create_bot(&json!({
                "name": name,
                "kind": "specialist",
                "autonomyLevel": autonomy_level
            }))
            .expect("create bot");
        created["botId"].as_str().expect("botId string").to_string()
    }

    fn write_mock_helper_script(dir: &Path, mode: &str, pid_file: Option<&Path>) -> PathBuf {
        let script_path = dir.join(format!("mock_helper_{mode}.py"));
        let pid_literal = pid_file
            .map(|p| {
                p.to_string_lossy()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
            })
            .unwrap_or_default();
        let script = format!(
            r#"#!/usr/bin/env python3
import json
import os
import signal
import socket
import stat
import sys
import time

MODE = "{mode}"
PID_FILE = "{pid_literal}"

def main():
    args = sys.argv[1:]
    if "--status" in args:
        print(json.dumps({{"accessibility": True, "screenRecording": True, "sessionLocked": False, "platform": "macos"}}))
        sys.exit(0)
    if "--permissions" in args:
        sys.exit(0)
    if "--version" in args:
        print("0.1.0")
        sys.exit(0)

    sock_path = None
    token_path = None
    i = 0
    while i < len(args):
        if args[i] == "--agent" and i + 1 < len(args):
            sock_path = args[i + 1]
            i += 2
        elif args[i] == "--token-file" and i + 1 < len(args):
            token_path = args[i + 1]
            i += 2
        else:
            i += 1

    if not sock_path or not token_path:
        sys.exit(2)

    if PID_FILE:
        with open(PID_FILE, "w", encoding="utf-8") as f:
            f.write(str(os.getpid()))

    dir_mode = stat.S_IMODE(os.stat(os.path.dirname(sock_path)).st_mode)
    tok_mode = stat.S_IMODE(os.stat(token_path).st_mode)
    with open(token_path, "r", encoding="utf-8") as f:
        expected_token = f.read().strip()

    if os.path.exists(sock_path):
        os.unlink(sock_path)

    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(sock_path)
    srv.listen(4)

    def handle_term(_signum, _frame):
        try:
            srv.close()
        except Exception:
            pass
        try:
            if os.path.exists(sock_path):
                os.unlink(sock_path)
        except Exception:
            pass
        sys.exit(0)

    signal.signal(signal.SIGTERM, handle_term)
    signal.signal(signal.SIGINT, handle_term)

    state_call_count = 0
    rpc_count = 0

    while True:
        conn, _ = srv.accept()
        with conn:
            rfile = conn.makefile("r", encoding="utf-8")
            wfile = conn.makefile("w", encoding="utf-8")
            auth_line = rfile.readline()
            if not auth_line:
                continue
            try:
                auth_msg = json.loads(auth_line)
            except Exception:
                wfile.write(json.dumps({{"ok": False, "error": {{"code": "unauthorized", "message": "bad auth json"}}}}) + "\n")
                wfile.flush()
                continue

            if MODE == "reject_auth" or auth_msg.get("auth") != expected_token:
                wfile.write(json.dumps({{"ok": False, "error": {{"code": "unauthorized", "message": "invalid auth token"}}}}) + "\n")
                wfile.flush()
                continue

            wfile.write(json.dumps({{"ok": True, "ready": True}}) + "\n")
            wfile.flush()

            for line in rfile:
                line = line.strip()
                if not line:
                    continue
                req = json.loads(line)
                req_id = req.get("id", "")
                method = req.get("method", "")
                params = req.get("params") or {{}}
                rpc_count += 1

                if MODE == "hang_always":
                    time.sleep(30)

                if MODE == "hang_once" and rpc_count == 1:
                    time.sleep(5)

                if MODE == "crash_always":
                    os._exit(1)

                if MODE == "crash_on_second" and rpc_count == 2:
                    os._exit(1)

                if MODE == "unverified_write" and method in ("click", "set_value", "type_text"):
                    result = {{"performed": True, "verified": False, "summary": f"{{method}} unverified"}}
                elif method == "ping":
                    result = {{"pong": True, "version": "0.1.0", "dirMode": dir_mode, "tokenMode": tok_mode, "pid": os.getpid()}}
                elif method == "list_apps":
                    result = {{"apps": [{{"bundleId": "com.apple.Safari", "name": "Safari", "pid": 4242, "active": True, "blocked": False}}]}}
                elif method == "list_windows":
                    result = {{"windows": [{{"windowId": 101, "bundleId": "com.apple.Safari", "appName": "Safari", "title": "Home", "x": 0, "y": 0, "width": 1280, "height": 800, "focused": True}}]}}
                elif method == "get_app_state":
                    state_call_count += 1
                    bundle = params.get("bundleId", "com.apple.Safari")
                    if state_call_count == 1:
                        nodes = [
                            {{"refId": "n1", "role": "AXButton", "title": "Submit", "value": "", "x": 10, "y": 20, "width": 80, "height": 30, "enabled": True, "focused": False, "redacted": False, "depth": 1}},
                            {{"refId": "n2", "role": "AXStaticText", "title": "OldNotice", "value": "v1", "x": 10, "y": 60, "width": 100, "height": 20, "enabled": True, "focused": False, "redacted": False, "depth": 1}}
                        ]
                    else:
                        nodes = [
                            {{"refId": "n1", "role": "AXButton", "title": "Submitted", "value": "done", "x": 10, "y": 20, "width": 80, "height": 30, "enabled": True, "focused": True, "redacted": False, "depth": 1}},
                            {{"refId": "n3", "role": "AXTextField", "title": "Status", "value": "ok", "x": 10, "y": 90, "width": 120, "height": 24, "enabled": True, "focused": False, "redacted": False, "depth": 1}}
                        ]
                    result = {{"bundleId": bundle, "appName": "Safari", "windowTitle": "Home", "sessionLocked": False, "nodes": nodes}}
                else:
                    result = {{"performed": True, "verified": True, "summary": f"{{method}} ok"}}

                wfile.write(json.dumps({{"id": req_id, "ok": True, "result": result}}) + "\n")
                wfile.flush()

if __name__ == "__main__":
    main()
"#
        );
        fs::write(&script_path, script).expect("write mock helper script");
        #[cfg(unix)]
        {
            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
                .expect("chmod mock helper");
        }
        script_path
    }

    #[cfg(unix)]
    fn write_status_only_helper(dir: &Path, label: &str, status_line: &str) -> PathBuf {
        let script_path = dir.join(format!("status_helper_{label}.sh"));
        fs::write(
            &script_path,
            format!("#!/bin/sh\nprintf '%s\\n' '{status_line}'\n"),
        )
        .expect("write status helper");
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
            .expect("chmod status helper");
        script_path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn status_passes_helper_signing_through_and_omits_it_when_absent() {
        use crate::computer_use::protocol::HelperSigning;

        let temp = unique_temp_dir("signing-passthrough");
        let db = open_test_db(&temp);
        let base = r#""accessibility":false,"screenRecording":true,"sessionLocked":false,"platform":"macos""#;
        for (label, extra, expected, expected_wire) in [
            (
                "adhoc",
                r#","signing":"adhoc""#,
                Some(HelperSigning::Adhoc),
                Some("adhoc"),
            ),
            (
                "developer_id",
                r#","signing":"developer_id""#,
                Some(HelperSigning::DeveloperId),
                Some("developer_id"),
            ),
            (
                "unknown",
                r#","signing":"unknown""#,
                Some(HelperSigning::Unknown),
                Some("unknown"),
            ),
            (
                "future",
                r#","signing":"notarized""#,
                Some(HelperSigning::Unknown),
                Some("unknown"),
            ),
            ("legacy", "", None, None),
        ] {
            let helper = write_status_only_helper(&temp, label, &format!("{{{base}{extra}}}"));
            let mgr = ComputerUseManager::with_test_helper(helper, Duration::from_secs(3));
            let status = mgr
                .status(&db, RecallProjectScope::Unrestricted)
                .await
                .expect("status");
            assert!(status.helper_available, "{label}");
            assert!(status.screen_recording_granted, "{label}");
            assert!(!status.accessibility_granted, "{label}");
            assert_eq!(status.signing, expected, "{label}");
            let wire = serde_json::to_value(&status).expect("encode status");
            match expected_wire {
                Some(value) => assert_eq!(wire["signing"], json!(value), "{label}"),
                None => assert!(wire.get("signing").is_none(), "{label}: {wire}"),
            }
        }
        let _ = fs::remove_dir_all(&temp);
    }

    async fn http_req(
        port: u16,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value, String) {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = body
            .map(|v| serde_json::to_vec(&v).expect("encode"))
            .unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Full::new(bytes::Bytes::from(bytes)))
            .expect("build req");
        let resp = sender.send_request(req).await.expect("send req");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let text = String::from_utf8_lossy(&raw).into_owned();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        (status, parsed, text)
    }

    #[cfg(unix)]
    fn is_process_alive(pid: i32) -> bool {
        StdCommand::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[cfg(unix)]
    #[test]
    fn runtime_files_enforce_0700_and_0600_permissions() {
        let prepared = prepare_helper_runtime_files().expect("prepare runtime files");
        let dir_mode = fs::metadata(&prepared.runtime_dir)
            .expect("dir meta")
            .permissions()
            .mode()
            & 0o777;
        let tok_mode = fs::metadata(&prepared.token_path)
            .expect("token meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(tok_mode, 0o600);
        assert!(uuid::Uuid::parse_str(&prepared.token).is_ok());
        let _ = fs::remove_dir_all(&prepared.runtime_dir);
    }

    #[test]
    fn safety_blocks_password_managers_high_risk_apps_shortcut_supersets_and_oversized_text() {
        for bundle in BLOCKED_BUNDLE_IDS {
            assert!(is_blocked_bundle_id(bundle));
            let read_err = validate_action_safety("get_app_state", &json!({ "bundleId": bundle }))
                .expect_err("read blocked app");
            assert_eq!(read_err.code, "blocked_app");
            let write_err = validate_action_safety("click", &json!({ "bundleId": bundle }))
                .expect_err("write blocked app");
            assert_eq!(write_err.code, "blocked_app");
        }
        assert!(is_blocked_bundle_id("com.apple.Terminal"));
        assert!(is_blocked_bundle_id("com.apple.systempreferences"));
        assert!(is_blocked_bundle_id("com.googlecode.iterm2"));
        assert!(is_blocked_bundle_id("com.apple.ScriptEditor2"));
        assert!(!is_blocked_bundle_id("com.apple.Safari"));

        let dangerous_cases: [(&str, Vec<String>); 10] = [
            ("q", vec!["cmd".to_string()]),
            ("q", vec!["cmd".to_string(), "shift".to_string()]),
            (
                "q",
                vec!["cmd".to_string(), "opt".to_string(), "shift".to_string()],
            ),
            ("esc", vec!["cmd".to_string(), "option".to_string()]),
            ("q", vec!["cmd".to_string(), "ctrl".to_string()]),
            ("delete", vec!["cmd".to_string()]),
            ("backspace", vec!["cmd".to_string(), "shift".to_string()]),
            ("delete", vec!["cmd".to_string(), "opt".to_string()]),
            ("eject", vec!["ctrl".to_string()]),
            ("power", vec!["cmd".to_string(), "option".to_string()]),
        ];
        for (key, mods) in dangerous_cases {
            assert!(is_dangerous_shortcut(key, &mods));
            let blocked = validate_action_safety(
                "press_key",
                &json!({ "bundleId": "com.apple.Safari", "key": key, "modifiers": mods }),
            )
            .expect_err("dangerous shortcut must be blocked");
            assert_eq!(blocked.code, "blocked_shortcut");
            validate_action_safety(
                "press_key",
                &json!({
                    "bundleId": "com.apple.Safari",
                    "key": key,
                    "modifiers": mods,
                    "allowSystemShortcut": true
                }),
            )
            .expect("explicit override passes safety so policy classifies destructive");
        }

        assert!(!is_dangerous_shortcut("c", &["cmd".to_string()]));
        let oversized = "a".repeat(MAX_TEXT_INPUT_CHARS + 1);
        let cap_err = validate_action_safety(
            "type_text",
            &json!({ "bundleId": "com.apple.Safari", "text": oversized }),
        )
        .expect_err("oversized text must fail");
        assert_eq!(cap_err.code, "text_cap_exceeded");

        let nul_err = validate_action_safety(
            "set_value",
            &json!({ "bundleId": "com.apple.Safari", "refId": "n1", "value": "abc\0def" }),
        )
        .expect_err("null byte must fail");
        assert_eq!(nul_err.code, "invalid_text_payload");
    }

    #[test]
    fn tree_diff_computes_added_changed_and_removed_nodes() {
        let first = vec![
            AxNodeSnapshot {
                ref_id: "n1".to_string(),
                role: "AXButton".to_string(),
                title: "Save".to_string(),
                value: String::new(),
                x: 10.0,
                y: 20.0,
                width: 80.0,
                height: 30.0,
                enabled: true,
                focused: false,
                redacted: false,
                depth: 1,
            },
            AxNodeSnapshot {
                ref_id: "n2".to_string(),
                role: "AXSecureTextField".to_string(),
                title: "Secret".to_string(),
                value: "ignored".to_string(),
                x: 10.0,
                y: 60.0,
                width: 120.0,
                height: 24.0,
                enabled: true,
                focused: false,
                redacted: true,
                depth: 1,
            },
        ];
        let second = vec![
            AxNodeSnapshot {
                ref_id: "n1".to_string(),
                role: "AXButton".to_string(),
                title: "Saved".to_string(),
                value: String::new(),
                x: 10.0,
                y: 20.0,
                width: 80.0,
                height: 30.0,
                enabled: true,
                focused: true,
                redacted: false,
                depth: 1,
            },
            AxNodeSnapshot {
                ref_id: "n3".to_string(),
                role: "AXStaticText".to_string(),
                title: "Done".to_string(),
                value: "ok".to_string(),
                x: 10.0,
                y: 100.0,
                width: 90.0,
                height: 20.0,
                enabled: true,
                focused: false,
                redacted: false,
                depth: 1,
            },
        ];

        let mut store = TreeDiffStore::default();
        let d1 = store.record_and_diff("bot-1", "com.apple.Safari", first.clone());
        assert!(d1.contains("+ n1 AXButton"));
        assert!(d1.contains("[redacted]"));
        assert!(!d1.contains("ignored"));

        let d2 = store.record_and_diff("bot-1", "com.apple.Safari", second.clone());
        assert!(d2.contains("~ n1 AXButton"));
        assert!(d2.contains("+ n3 AXStaticText"));
        assert!(d2.contains("- n2 AXSecureTextField"));

        let d3 = compute_tree_diff(Some(&second), &second);
        assert!(d3.is_empty());

        store.clear_bot("bot-1");
        let d4 = store.record_and_diff("bot-1", "com.apple.Safari", second);
        assert!(d4.contains("+ n1 AXButton"));
    }

    #[test]
    fn expired_waiting_approval_clears_to_idle() {
        let mut reg = TakeoverRegistry::default();
        reg.mark_waiting_approval(
            "bot-exp",
            Some("com.apple.Safari".to_string()),
            Duration::from_millis(1),
        );
        std::thread::sleep(Duration::from_millis(5));
        let snap = reg.snapshot("bot-exp");
        assert_eq!(snap.takeover_state, TakeoverState::Idle);
        assert_eq!(snap.arbiter_owner, ArbiterOwner::None);
    }

    #[test]
    fn action_class_mapping_follows_closed_12_class_contract() {
        let caps = vec![BotCapability {
            bot_id: "bot-1".to_string(),
            capability: "computer.app".to_string(),
            scope_json: json!({ "bundleIds": ["com.apple.Safari"] }).to_string(),
        }];

        assert_eq!(
            classify_computer_method("list_apps", &json!({}), &caps),
            (ActionClass::ReadLocal, true)
        );
        assert_eq!(
            classify_computer_method(
                "get_app_state",
                &json!({ "bundleId": "com.apple.Safari" }),
                &caps
            ),
            (ActionClass::ReadLocal, true)
        );
        assert_eq!(
            classify_computer_method("click", &json!({ "bundleId": "com.apple.Safari" }), &caps),
            (ActionClass::WriteScoped, true)
        );
        assert_eq!(
            classify_computer_method("click", &json!({ "bundleId": "com.apple.Notes" }), &caps),
            (ActionClass::WriteExternal, true)
        );
        assert_eq!(
            classify_computer_method(
                "activate_app",
                &json!({ "bundleId": "com.apple.Safari" }),
                &caps
            ),
            (ActionClass::WriteExternal, true)
        );
        assert_eq!(
            classify_computer_method(
                "launch_app",
                &json!({ "bundleId": "com.apple.Safari" }),
                &caps
            ),
            (ActionClass::WriteExternal, true)
        );
        assert_eq!(
            classify_computer_method(
                "press_key",
                &json!({
                    "bundleId": "com.apple.Safari",
                    "key": "q",
                    "modifiers": ["cmd"],
                    "allowSystemShortcut": true
                }),
                &caps
            ),
            (ActionClass::Destructive, false)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn helper_client_rejects_invalid_token_recovers_and_trips_circuit_breaker() {
        let temp = unique_temp_dir("client-edge");
        let reject_bin = write_mock_helper_script(&temp, "reject_auth", None);
        let cfg = HelperSpawnConfig::for_binary(reject_bin, Duration::from_secs(2));
        let err = HelperClient::spawn_and_connect(&cfg)
            .await
            .err()
            .expect("reject_auth must fail");
        assert!(matches!(err, HelperClientError::Unauthorized(_)));

        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "Helper Recovery Bot", 2);
        db.upsert_bot_capability(
            &bot_id,
            "computer.app",
            &json!({ "bundleIds": ["com.apple.Safari"] }),
        )
        .expect("grant safari");

        let hang_bin = write_mock_helper_script(&temp, "hang_once", None);
        let mgr = ComputerUseManager::with_test_helper(hang_bin, Duration::from_millis(250));
        let timed_out_write = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari", "refId": "n1" }),
                    approval_id: None,
                },
            )
            .await
            .expect("write timeout returns outcome_unknown");
        assert_eq!(timed_out_write.status, "outcome_unknown");
        assert_eq!(timed_out_write.reason.as_deref(), Some("helper_timeout"));
        assert_eq!(mgr.active_helper_count().await, 0);
        assert_eq!(
            mgr.bot_session_snapshot(&bot_id).arbiter_owner,
            ArbiterOwner::None
        );

        mgr.reset_circuit_breaker();
        let unverified_bin = write_mock_helper_script(&temp, "unverified_write", None);
        mgr.set_test_helper(Some(unverified_bin));
        mgr.set_rpc_timeout(Duration::from_secs(3));
        let unverified = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari", "refId": "n1" }),
                    approval_id: None,
                },
            )
            .await
            .expect("unverified write returns unverified");
        assert_eq!(unverified.status, "unverified");
        assert_eq!(unverified.reason.as_deref(), Some("value_mismatch"));
        assert_eq!(
            mgr.bot_session_snapshot(&bot_id).arbiter_owner,
            ArbiterOwner::None
        );

        let crash_bin = write_mock_helper_script(&temp, "crash_on_second", None);
        mgr.set_test_helper(Some(crash_bin));
        mgr.terminate_bot_helper(&bot_id, "swap").await;

        let first = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "ping".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
            .expect("first ping ok");
        assert_eq!(first.status, "executed");
        let res = first.result.expect("ping result");
        assert_eq!(res["dirMode"], 0o700);
        assert_eq!(res["tokenMode"], 0o600);

        let crashed = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "ping".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
            .expect("crash handled cleanly");
        assert_eq!(crashed.status, "denied");
        assert!(
            crashed
                .reason
                .as_deref()
                .unwrap_or_default()
                .starts_with("helper_disconnected")
        );
        assert_eq!(mgr.active_helper_count().await, 0);

        let recovered = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "ping".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
            .expect("recovery spawns fresh helper");
        assert_eq!(recovered.status, "executed");

        let crash_always = write_mock_helper_script(&temp, "crash_always", None);
        mgr.set_test_helper(Some(crash_always));
        mgr.terminate_bot_helper(&bot_id, "swap").await;
        for _ in 0..3 {
            let resp = mgr
                .execute_action(
                    &db,
                    &realtime,
                    &bot_id,
                    ComputerActionRequest {
                        method: "ping".to_string(),
                        params: json!({}),
                        approval_id: None,
                    },
                )
                .await
                .expect("crash returns denied");
            assert_eq!(resp.status, "denied");
        }
        let open_resp = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "ping".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
            .expect("circuit breaker open");
        assert_eq!(open_resp.status, "denied");
        assert_eq!(open_resp.reason.as_deref(), Some("helper_circuit_open"));

        mgr.terminate_all_helpers().await;
        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn estop_aborts_slow_rpc_and_kills_helper_under_one_second() {
        let temp = unique_temp_dir("estop-fast");
        let pid_file = temp.join("slow.pid");
        let hang_bin = write_mock_helper_script(&temp, "hang_always", Some(&pid_file));
        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "Slow Estop Bot", 2);
        let mgr = Arc::new(ComputerUseManager::with_test_helper(
            hang_bin,
            Duration::from_secs(60),
        ));

        let mgr_task = Arc::clone(&mgr);
        let db_task = Arc::clone(&db);
        let rt_task = Arc::clone(&realtime);
        let bid_task = bot_id.clone();
        let rpc_handle = tokio::spawn(async move {
            mgr_task
                .execute_action(
                    &db_task,
                    &rt_task,
                    &bid_task,
                    ComputerActionRequest {
                        method: "ping".to_string(),
                        params: json!({}),
                        approval_id: None,
                    },
                )
                .await
        });

        let mut helper_pid = None;
        for _ in 0..80 {
            if let Ok(text) = fs::read_to_string(&pid_file)
                && let Ok(parsed) = text.trim().parse::<i32>()
            {
                helper_pid = Some(parsed);
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let pid = helper_pid.expect("slow helper pid written");
        assert!(is_process_alive(pid));

        let started = Instant::now();
        db.set_estop(true).expect("enable estop");
        mgr.terminate_all_helpers().await;
        let rpc_res = rpc_handle
            .await
            .expect("join rpc")
            .expect("rpc returns structured denied");
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(1),
            "estop took {:?} (>= 1s)",
            elapsed
        );
        assert_eq!(rpc_res.status, "denied");
        assert_eq!(rpc_res.reason.as_deref(), Some("estop_active"));
        assert_eq!(mgr.active_helper_count().await, 0);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!is_process_alive(pid));

        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn user_takeover_aborts_inflight_and_blocks_queued_bot_actions() {
        let temp = unique_temp_dir("takeover-queue");
        let hang_bin = write_mock_helper_script(&temp, "hang_always", None);
        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "Queued Takeover Bot", 2);
        let mgr = Arc::new(ComputerUseManager::with_test_helper(
            hang_bin,
            Duration::from_secs(60),
        ));

        let mgr1 = Arc::clone(&mgr);
        let db1 = Arc::clone(&db);
        let rt1 = Arc::clone(&realtime);
        let bid1 = bot_id.clone();
        let inflight = tokio::spawn(async move {
            mgr1.execute_action(
                &db1,
                &rt1,
                &bid1,
                ComputerActionRequest {
                    method: "ping".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
        });

        for _ in 0..80 {
            if mgr.active_helper_count().await > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(mgr.active_helper_count().await, 1);

        let mgr2 = Arc::clone(&mgr);
        let db2 = Arc::clone(&db);
        let rt2 = Arc::clone(&realtime);
        let bid2 = bot_id.clone();
        let queued = tokio::spawn(async move {
            mgr2.execute_action(
                &db2,
                &rt2,
                &bid2,
                ComputerActionRequest {
                    method: "list_apps".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(40)).await;

        let taken = mgr
            .handle_takeover(&db, &bot_id, TakeoverMode::UserTakeover)
            .await
            .expect("user takeover succeeds");
        assert_eq!(taken.takeover_state, "user_takeover");
        assert_eq!(taken.arbiter_owner, "user");

        let r1 = inflight.await.expect("join 1").expect("resp 1");
        let r2 = queued.await.expect("join 2").expect("resp 2");
        assert_eq!(r1.status, "denied");
        assert_eq!(r1.reason.as_deref(), Some("user_takeover_active"));
        assert_eq!(r2.status, "denied");
        assert_eq!(r2.reason.as_deref(), Some("user_takeover_active"));
        assert_eq!(mgr.active_helper_count().await, 0);

        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn validate_args_rejects_malformed_computer_params_before_policy() {
        let temp = unique_temp_dir("schema-reject");
        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "Schema Bot", 2);
        let mgr = ComputerUseManager::new();

        let err = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari", "button": "middle" }),
                    approval_id: None,
                },
            )
            .await
            .expect_err("invalid enum rejected");
        match err {
            ComputerRouteError::BadRequest { code, .. } => {
                assert_eq!(code, "invalid_computer_params");
            }
            other => panic!("expected invalid_computer_params, got {other:?}"),
        }

        let err_missing = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "type_text".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari" }),
                    approval_id: None,
                },
            )
            .await
            .expect_err("missing required text rejected");
        match err_missing {
            ComputerRouteError::BadRequest { code, .. } => {
                assert_eq!(code, "invalid_computer_params");
            }
            other => panic!("expected invalid_computer_params, got {other:?}"),
        }

        for bad_bundle in [" ", "   ", "bad bundle/id", "com.apple.Safari "] {
            let err_bundle = mgr
                .execute_action(
                    &db,
                    &realtime,
                    &bot_id,
                    ComputerActionRequest {
                        method: "get_app_state".to_string(),
                        params: json!({ "bundleId": bad_bundle }),
                        approval_id: None,
                    },
                )
                .await
                .expect_err("blank or malformed bundleId must be rejected");
            match err_bundle {
                ComputerRouteError::BadRequest { code, .. } => {
                    assert_eq!(code, "invalid_computer_params");
                }
                other => panic!("expected invalid_computer_params, got {other:?}"),
            }
        }

        for bad_window_id in [json!(0), json!(-1), json!(4294967296u64), json!("42")] {
            let err_win = mgr
                .execute_action(
                    &db,
                    &realtime,
                    &bot_id,
                    ComputerActionRequest {
                        method: "get_app_state".to_string(),
                        params: json!({ "bundleId": "com.apple.Safari", "windowId": bad_window_id }),
                        approval_id: None,
                    },
                )
                .await
                .expect_err("out-of-range or non-integer windowId must be rejected");
            match err_win {
                ComputerRouteError::BadRequest { code, .. } => {
                    assert_eq!(code, "invalid_computer_params");
                }
                other => panic!("expected invalid_computer_params, got {other:?}"),
            }
        }
        for (tool, valid_args) in [
            (
                "computer_get_app_state",
                json!({ "bundleId": "com.apple.TextEdit", "windowId": 42 }),
            ),
            (
                "computer_click",
                json!({ "bundleId": "com.apple.TextEdit", "windowId": 1, "x": 10.0, "y": 20.0 }),
            ),
            (
                "computer_set_value",
                json!({ "bundleId": "com.apple.TextEdit", "windowId": u32::MAX, "refId": "n1", "value": "hi" }),
            ),
            (
                "computer_type_text",
                json!({ "bundleId": "com.apple.TextEdit", "windowId": 7, "text": "hello" }),
            ),
            (
                "computer_press_key",
                json!({ "bundleId": "com.apple.TextEdit", "windowId": 9, "key": "a" }),
            ),
            (
                "computer_scroll",
                json!({ "bundleId": "com.apple.TextEdit", "windowId": 11, "deltaX": 0.0, "deltaY": -10.0 }),
            ),
        ] {
            let schema =
                af_desk_db::tool_schema::builtin_tool_input_schema(tool).expect("tool schema");
            assert!(
                af_desk_db::tool_schema::validate_args(&valid_args, &schema).is_ok(),
                "{tool} must accept valid UInt32 windowId"
            );
            let mut zero_args = valid_args.clone();
            zero_args["windowId"] = json!(0);
            assert!(
                af_desk_db::tool_schema::validate_args(&zero_args, &schema).is_err(),
                "{tool} must reject windowId=0"
            );
            let mut overflow_args = valid_args.clone();
            overflow_args["windowId"] = json!(u64::from(u32::MAX) + 1);
            assert!(
                af_desk_db::tool_schema::validate_args(&overflow_args, &schema).is_err(),
                "{tool} must reject windowId > u32::MAX"
            );
        }

        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_bot_aborts_inflight_write_as_outcome_unknown_and_blocks_queued_action() {
        let temp = unique_temp_dir("stop-queue");
        let hang_bin = write_mock_helper_script(&temp, "hang_always", None);
        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "Stop Queue Bot", 2);
        db.upsert_bot_capability(
            &bot_id,
            "computer.app",
            &json!({ "bundleIds": ["com.apple.Safari"] }),
        )
        .expect("grant safari");
        let mgr = Arc::new(ComputerUseManager::with_test_helper(
            hang_bin,
            Duration::from_secs(60),
        ));

        let mgr1 = Arc::clone(&mgr);
        let db1 = Arc::clone(&db);
        let rt1 = Arc::clone(&realtime);
        let bid1 = bot_id.clone();
        let inflight_write = tokio::spawn(async move {
            mgr1.execute_action(
                &db1,
                &rt1,
                &bid1,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari", "refId": "n1" }),
                    approval_id: None,
                },
            )
            .await
        });

        for _ in 0..80 {
            if mgr.active_helper_count().await > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(mgr.active_helper_count().await, 1);

        let mgr2 = Arc::clone(&mgr);
        let db2 = Arc::clone(&db);
        let rt2 = Arc::clone(&realtime);
        let bid2 = bot_id.clone();
        let queued = tokio::spawn(async move {
            mgr2.execute_action(
                &db2,
                &rt2,
                &bid2,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari", "refId": "n2" }),
                    approval_id: None,
                },
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(40)).await;

        let stop_res = mgr.stop_bot(&db, &bot_id).await.expect("stop bot ok");
        assert!(stop_res.stopped);
        assert_eq!(stop_res.takeover_state, "idle");
        assert_eq!(stop_res.arbiter_owner, "none");

        let r1 = inflight_write.await.expect("join 1").expect("resp 1");
        let r2 = queued.await.expect("join 2").expect("resp 2");
        assert_eq!(r1.status, "outcome_unknown");
        assert_eq!(r1.reason.as_deref(), Some("stopped_by_user"));
        assert_eq!(r2.status, "denied");
        assert_eq!(r2.reason.as_deref(), Some("stopped_by_user"));
        assert_eq!(mgr.active_helper_count().await, 0);

        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn l3_bot_requires_approval_for_unregistered_app_writes_and_activate() {
        let temp = unique_temp_dir("l3-scope");
        let helper_bin = write_mock_helper_script(&temp, "normal", None);
        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "L3 Scope Bot", 3);
        db.upsert_bot_capability(
            &bot_id,
            "computer.app",
            &json!({ "bundleIds": ["com.apple.Safari"] }),
        )
        .expect("grant safari");
        let mgr = ComputerUseManager::with_test_helper(helper_bin, Duration::from_secs(5));

        let in_scope = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari", "refId": "n1" }),
                    approval_id: None,
                },
            )
            .await
            .expect("in-scope L3 click ok");
        assert_eq!(in_scope.status, "executed");

        for (bundle, expected) in [
            ("com.apple.Safari", "unverified"),
            ("com.apple.Notes", "approval_required"),
        ] {
            let response = mgr.execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": bundle, "windowId": 8, "backgroundButton": "Apply" }),
                    approval_id: None,
                },
            ).await.expect("background button uses the existing app policy");
            assert_eq!(response.status, expected);
        }

        let out_click = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Notes", "refId": "n1" }),
                    approval_id: None,
                },
            )
            .await
            .expect("out-of-scope L3 click requires approval");
        assert_eq!(out_click.status, "approval_required");
        assert_eq!(
            out_click.reason.as_deref(),
            Some("matrix_computer_app_out_of_scope")
        );

        let out_activate = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "activate_app".to_string(),
                    params: json!({ "bundleId": "com.apple.Notes" }),
                    approval_id: None,
                },
            )
            .await
            .expect("out-of-scope L3 activate requires approval");
        assert_eq!(out_activate.status, "approval_required");
        assert_eq!(
            out_activate.reason.as_deref(),
            Some("matrix_computer_app_out_of_scope")
        );

        mgr.terminate_all_helpers().await;
        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_inflight_action_releases_input_arbiter_to_none() {
        let temp = unique_temp_dir("raii-arbiter");
        let hang_bin = write_mock_helper_script(&temp, "hang_always", None);
        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "Drop Guard Bot", 2);
        let mgr = Arc::new(ComputerUseManager::with_test_helper(
            hang_bin,
            Duration::from_secs(60),
        ));

        let mgr_task = Arc::clone(&mgr);
        let db_task = Arc::clone(&db);
        let rt_task = Arc::clone(&realtime);
        let bid_task = bot_id.clone();
        let handle = tokio::spawn(async move {
            let _ = mgr_task
                .execute_action(
                    &db_task,
                    &rt_task,
                    &bid_task,
                    ComputerActionRequest {
                        method: "ping".to_string(),
                        params: json!({}),
                        approval_id: None,
                    },
                )
                .await;
        });

        for _ in 0..80 {
            if mgr.bot_session_snapshot(&bot_id).arbiter_owner == ArbiterOwner::Bot {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            mgr.bot_session_snapshot(&bot_id).arbiter_owner,
            ArbiterOwner::Bot
        );

        handle.abort();
        let _ = handle.await;

        assert_eq!(
            mgr.bot_session_snapshot(&bot_id).arbiter_owner,
            ArbiterOwner::None
        );
        assert_eq!(
            mgr.bot_session_snapshot(&bot_id).takeover_state,
            TakeoverState::Idle
        );

        mgr.terminate_all_helpers().await;
        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn takeover_arbiter_estop_and_approval_cas_enforce_boundaries() {
        let temp = unique_temp_dir("arbiter-cas");
        let pid_file = temp.join("helper.pid");
        let helper_bin = write_mock_helper_script(&temp, "normal", Some(&pid_file));
        let db = open_test_db(&temp);
        let realtime = Arc::new(Batch4State::default());
        let bot_id = create_test_bot(&db, "Desktop Policy Bot", 2);
        db.upsert_bot_capability(
            &bot_id,
            "computer.app",
            &json!({ "bundleIds": ["com.apple.Safari"] }),
        )
        .expect("grant safari capability");

        let mgr = ComputerUseManager::with_test_helper(helper_bin, Duration::from_secs(5));

        let initial = mgr.bot_session_snapshot(&bot_id);
        assert_eq!(initial.arbiter_owner, ArbiterOwner::None);
        assert_eq!(initial.takeover_state, TakeoverState::Idle);

        let allowed_click = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Safari", "refId": "n1" }),
                    approval_id: None,
                },
            )
            .await
            .expect("scoped click ok");
        assert_eq!(allowed_click.status, "executed");
        assert_eq!(
            mgr.bot_session_snapshot(&bot_id).arbiter_owner,
            ArbiterOwner::None
        );

        let taken = mgr
            .handle_takeover(&db, &bot_id, TakeoverMode::UserTakeover)
            .await
            .expect("user takeover ok");
        assert_eq!(taken.takeover_state, "user_takeover");
        assert_eq!(taken.arbiter_owner, "user");

        let blocked_by_user = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "list_apps".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
            .expect("blocked action returns denied");
        assert_eq!(blocked_by_user.status, "denied");
        assert_eq!(
            blocked_by_user.reason.as_deref(),
            Some("user_takeover_active")
        );

        let released = mgr
            .handle_takeover(&db, &bot_id, TakeoverMode::ReleaseToBot)
            .await
            .expect("release to bot");
        assert_eq!(released.takeover_state, "idle");
        assert_eq!(released.arbiter_owner, "none");

        let unread_out_of_scope = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "get_app_state".to_string(),
                    params: json!({ "bundleId": "com.apple.mail" }),
                    approval_id: None,
                },
            )
            .await
            .expect("unregistered app read requires approval");
        assert_eq!(unread_out_of_scope.status, "approval_required");
        assert_eq!(
            unread_out_of_scope.reason.as_deref(),
            Some("matrix_computer_app_read_out_of_scope")
        );

        let needs_approval = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Notes", "refId": "n1" }),
                    approval_id: None,
                },
            )
            .await
            .expect("unregistered app requires approval");
        assert_eq!(needs_approval.status, "approval_required");
        let approval_id = needs_approval
            .approval_id
            .clone()
            .expect("approvalId generated");

        let self_approve_attempt = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Notes", "refId": "n1" }),
                    approval_id: Some(approval_id.clone()),
                },
            )
            .await
            .expect("pending approval must be rejected");
        assert_eq!(self_approve_attempt.status, "denied");
        assert_eq!(
            self_approve_attempt.reason.as_deref(),
            Some("approval_not_approved")
        );

        db.approve_bot_approval_only(&bot_id, &approval_id, "local-human")
            .expect("human approves pending approval");

        let wrong_payload = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.TextEdit", "refId": "n1" }),
                    approval_id: Some(approval_id.clone()),
                },
            )
            .await
            .expect("mismatched payload denied");
        assert_eq!(wrong_payload.status, "denied");

        let approved_exec = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Notes", "refId": "n1" }),
                    approval_id: Some(approval_id.clone()),
                },
            )
            .await
            .expect("matching approval executes once");
        assert_eq!(approved_exec.status, "executed");

        let replay = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "click".to_string(),
                    params: json!({ "bundleId": "com.apple.Notes", "refId": "n1" }),
                    approval_id: Some(approval_id),
                },
            )
            .await
            .expect("replayed approval denied");
        assert_eq!(replay.status, "denied");

        let pid_text = fs::read_to_string(&pid_file).expect("helper pid recorded");
        let helper_pid: i32 = pid_text.trim().parse().expect("valid pid");
        assert!(is_process_alive(helper_pid));

        db.set_estop(true).expect("enable estop");
        let estopped = mgr
            .execute_action(
                &db,
                &realtime,
                &bot_id,
                ComputerActionRequest {
                    method: "list_apps".to_string(),
                    params: json!({}),
                    approval_id: None,
                },
            )
            .await
            .expect("estop denies and terminates helper");
        assert_eq!(estopped.status, "denied");
        assert_eq!(estopped.reason.as_deref(), Some("estop_active"));
        assert_eq!(mgr.active_helper_count().await, 0);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!is_process_alive(helper_pid));

        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn http_routes_sse_stream_and_mcp_tools_work_end_to_end() {
        let temp = unique_temp_dir("http-e2e");
        let lock_home = temp.join("home");
        let data_dir = temp.join("data");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");

        let pid_file = temp.join("server_helper.pid");
        let helper_bin = write_mock_helper_script(&temp, "normal", Some(&pid_file));

        let token = "cu-e2e-test-token-0123456789abcdef";
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: token.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.2.0-cu".to_string(),
            instance_id: "cu-e2e".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };

        let srv = spawn_server(cfg, None).await.expect("spawn server");
        srv.computer_use().set_test_helper(Some(helper_bin));
        srv.computer_use().set_dry_run_os_commands(true);
        let port = srv.port();

        let (st, created_bot, _) = http_req(
            port,
            token,
            Method::POST,
            "/api/bots",
            Some(json!({ "name": "CU Route Bot", "kind": "specialist", "autonomyLevel": 2 })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let bot_id = created_bot
            .get("botId")
            .or_else(|| created_bot.get("bot").and_then(|b| b.get("botId")))
            .and_then(Value::as_str)
            .expect("botId")
            .to_string();

        let (st, _, _) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/bots/{bot_id}/capabilities"),
            Some(json!({
                "capability": "computer.app",
                "scope": { "bundleIds": ["com.apple.Safari"] }
            })),
        )
        .await;
        assert!(st.is_success());

        let (st, status_json, _) =
            http_req(port, token, Method::GET, "/api/computer/status", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(status_json["platform"], "macos");
        assert_eq!(status_json["helperAvailable"], true);
        assert_eq!(status_json["accessibilityGranted"], true);
        assert_eq!(status_json["screenRecordingGranted"], true);
        assert_eq!(status_json["sessionLocked"], false);
        assert_eq!(status_json["estopActive"], false);
        assert_eq!(status_json["activeSessions"], json!([]));

        let (st, open_ok, _) = http_req(
            port,
            token,
            Method::POST,
            "/api/computer/permissions/open",
            Some(json!({ "pane": "accessibility" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(open_ok, json!({ "ok": true, "pane": "accessibility" }));

        let (st, bad_open, _) = http_req(
            port,
            token,
            Method::POST,
            "/api/computer/permissions/open",
            Some(json!({ "pane": "accessibility", "extraField": true })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_open["error"]["code"], "invalid_request_body");

        let (st, bad_reset, _) = http_req(
            port,
            token,
            Method::POST,
            "/api/computer/permissions/reset",
            Some(json!({ "scope": "invalid_scope" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_reset["error"]["code"], "invalid_request_body");

        let (st, bad_action, _) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/bots/{bot_id}/computer/action"),
            Some(json!({ "method": "ping", "unknown": 1 })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_action["error"]["code"], "invalid_request_body");

        let (st, bad_takeover, _) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/bots/{bot_id}/computer/takeover"),
            Some(json!({ "mode": "bogus" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_takeover["error"]["code"], "invalid_request_body");

        let (st, reset_ok, _) = http_req(
            port,
            token,
            Method::POST,
            "/api/computer/permissions/reset",
            Some(json!({ "scope": "all" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(reset_ok["ok"], true);
        assert_eq!(
            reset_ok["commands"],
            json!([
                "tccutil reset Accessibility com.agentflow.desk.computer-use",
                "tccutil reset ScreenCapture com.agentflow.desk.computer-use"
            ])
        );

        let (st, state1, _) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/bots/{bot_id}/computer/action"),
            Some(json!({
                "method": "get_app_state",
                "params": { "bundleId": "com.apple.Safari" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(state1["status"], "executed");
        assert_eq!(state1["untrusted"], true);
        assert_eq!(state1["result"]["untrusted"], true);
        let diff1 = state1["treeDiff"].as_str().unwrap_or_default();
        assert!(diff1.contains("<computer_use_untrusted_output>"));
        assert!(diff1.contains("+ n1 AXButton"));

        let (st, state2, _) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/bots/{bot_id}/computer/action"),
            Some(json!({
                "method": "get_app_state",
                "params": { "bundleId": "com.apple.Safari" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let diff2 = state2["treeDiff"].as_str().unwrap_or_default();
        assert!(diff2.contains("~ n1 AXButton"));
        assert!(diff2.contains("+ n3 AXTextField"));
        assert!(diff2.contains("- n2 AXStaticText"));

        let (st, _, sse_body) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/bots/{bot_id}/computer/stream?once=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let data_line = sse_body
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .expect("sse status data line");
        let sse_json: Value = serde_json::from_str(data_line).expect("parse sse json");
        assert_eq!(sse_json["takeoverState"], "idle");
        assert_eq!(sse_json["arbiterOwner"], "none");
        assert_eq!(sse_json["activeApp"], "Safari");
        assert_eq!(sse_json["helperAvailable"], true);
        assert_eq!(sse_json["estopped"], false);
        assert!(sse_json["lastActionSummary"].as_str().is_some());

        let (st, tools_resp, _) = http_req(
            port,
            token,
            Method::POST,
            "/mcp",
            Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let tool_names: Vec<&str> = tools_resp["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for expected in [
            "computer_list_apps",
            "computer_list_windows",
            "computer_get_app_state",
            "computer_click",
            "computer_set_value",
            "computer_type_text",
            "computer_press_key",
            "computer_scroll",
            "computer_activate_app",
        ] {
            assert!(
                tool_names.contains(&expected),
                "missing MCP tool {expected}"
            );
        }

        let (st, mcp_list, _) = http_req(
            port,
            token,
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "computer_list_apps",
                    "arguments": { "botId": bot_id }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(mcp_list["result"]["isError"], false);
        assert_eq!(
            mcp_list["result"]["structuredContent"]["status"],
            "executed"
        );

        let (st, mcp_blocked, _) = http_req(
            port,
            token,
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "computer_click",
                    "arguments": {
                        "botId": bot_id,
                        "bundleId": "com.1password.1password",
                        "refId": "pw1"
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(mcp_blocked["result"]["isError"], true);
        assert_eq!(
            mcp_blocked["result"]["structuredContent"]["status"],
            "denied"
        );

        let (st, mcp_estop, _) = http_req(
            port,
            token,
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "desk.bots.estop",
                    "arguments": { "enabled": true }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(mcp_estop["result"]["structuredContent"]["estop"], true);
        assert_eq!(srv.computer_use().active_helper_count().await, 0);

        let (st, clear_estop, _) = http_req(
            port,
            token,
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "desk.bots.estop",
                    "arguments": { "enabled": false }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(clear_estop["result"]["structuredContent"]["estop"], false);

        let (st, respawn_act, _) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/bots/{bot_id}/computer/action"),
            Some(json!({ "method": "ping", "params": {} })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(respawn_act["status"], "executed");
        assert_eq!(srv.computer_use().active_helper_count().await, 1);

        let (st, http_estop, _) = http_req(
            port,
            token,
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "enabled": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(http_estop["estop"], true);
        assert_eq!(srv.computer_use().active_helper_count().await, 0);

        let (st, stop_resp, _) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/bots/{bot_id}/computer/stop"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            stop_resp,
            json!({
                "botId": bot_id,
                "stopped": true,
                "takeoverState": "idle",
                "arbiterOwner": "none"
            })
        );

        srv.shutdown().await;
        let _ = fs::remove_dir_all(&temp);
    }
}
