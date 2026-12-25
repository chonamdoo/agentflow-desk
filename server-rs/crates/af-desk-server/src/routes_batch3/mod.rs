pub mod bot_approvals;
pub mod bot_backups_onboarding;
mod bot_binding;
pub mod bot_dashboard;
pub mod bot_genui_skills;
pub(crate) mod bot_local_import;
pub mod bot_result_checklists;
pub mod bot_skills_tone;
pub mod bot_templates;
pub mod bot_workflows;
pub mod bots_platform;
pub mod channels_connectors;
pub mod channels_ops;
pub mod connectors_runtime;
pub mod derived_sessions;
mod messenger_rejection;
pub mod mobile_crypto;
pub mod mobile_parity;
mod mobile_push_events;
mod outbound_delivery;
pub(crate) mod personal_management;
pub(crate) mod personal_oauth;
pub(crate) mod prior_work_attempt;
pub(crate) mod qa_evidence_contract;
pub mod qa_summary_turn;
mod queued_turns;
pub mod room_summary;
pub(crate) mod session_delete;
pub mod sessions_inbox_orch;
mod skill_script_approvals;
pub mod studios_smalls;
pub mod studios_workbench_factory;
pub(crate) mod subagent_stop;
pub mod voice;
pub(crate) mod work_tasks;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use af_desk_db::write_sessions::{ChatTurnModel, TurnEffortPatch};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::event_hub::Batch4State;
use crate::routes_batch1::{Batch1Context, run_db};
use crate::routes_batch2::{
    Batch2Context, Batch2State, parse_json_body, parse_json_body_or_empty_obj,
};
use crate::routes_wave0::{HostRuntimeState, json_error_opts, json_response_opts};

/// Cancellation handle for an active background turn process tied to its `turn_id`.
pub struct ActiveTurnHandle {
    pub turn_id: String,
    pub cancel_tx: tokio::sync::oneshot::Sender<()>,
    pub done_rx: Option<tokio::sync::oneshot::Receiver<()>>,
    pub af_bound: bool,
}

pub struct EstopSweepSignal {
    tx: tokio::sync::watch::Sender<u64>,
}

impl Default for EstopSweepSignal {
    fn default() -> Self {
        let (tx, _rx) = tokio::sync::watch::channel(0u64);
        Self { tx }
    }
}

impl EstopSweepSignal {
    pub fn notify(&self) {
        let next = self.tx.borrow().saturating_add(1);
        let _ = self.tx.send(next);
    }

    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.tx.subscribe()
    }
}

/// Cancellation handle for an active background multi-bot room run tied to its `run_id`.
pub struct ActiveRoomRunHandle {
    pub run_id: String,
    pub cancel_tx: tokio::sync::oneshot::Sender<()>,
    pub activity_rx: tokio::sync::watch::Receiver<u64>,
}

pub type ActiveBotTurnMap = HashMap<String, Vec<(u64, tokio::sync::oneshot::Sender<()>)>>;

#[derive(Default)]
pub struct Batch3State {
    pub(crate) personal_workflow_server:
        Option<af_desk_db::bot_workflows::personal::WorkflowServer>,
    pub(crate) personal_oauth: personal_oauth::State,
    pub(crate) personal_reads: crate::personal_connections::ReadService,
    pub(crate) personal_action_leases: Arc<Mutex<std::collections::HashSet<String>>>,
    pub(crate) personal_host: crate::personal_host::PersonalHostRuntime,
    pub(crate) configured_bind_host: Mutex<String>,
    pub studios: Mutex<BTreeMap<String, Value>>,
    pub recipes: Mutex<BTreeMap<String, Value>>,
    pub qa_evidence: Mutex<BTreeMap<String, Value>>,
    pub bot_routines: Mutex<BTreeMap<String, Value>>,
    pub bot_backups: Mutex<Vec<Value>>,
    pub studios_loaded: AtomicBool,
    pub automation_admission: Mutex<()>,
    pub active_turns: Mutex<HashMap<String, ActiveTurnHandle>>,
    pub session_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub queued_turn_wakes:
        Mutex<HashMap<String, HashMap<String, crate::orchestration::role_wake::TurnWake>>>,
    pub active_room_runs: Mutex<HashMap<String, ActiveRoomRunHandle>>,
    pub active_bot_turns: Mutex<ActiveBotTurnMap>,
    pub(crate) room_devices: Weak<Batch2State>,
    pub(crate) room_attach: std::sync::OnceLock<Weak<crate::ssh_attach::SshAttachManager>>,
    pub room_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub card_commit_locks: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    pub shutdown_rx: Mutex<Option<tokio::sync::watch::Receiver<bool>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub workspace_write_lease_timeout: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub session_auto_retry_delays: Mutex<Option<Vec<Duration>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub pm_work_busy_interval: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub outbound_prepare_limit: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub outbound_container_check_pause: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub running_output_interval: Mutex<Option<Duration>>,
    pub test_provider_bin: Mutex<Option<PathBuf>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_provider_exec_env: Mutex<Option<crate::providers::drivers::TestProviderExecEnv>>,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) test_utility_executor:
        Mutex<Option<Arc<dyn crate::utility_model::UtilityModelExecutor>>>,
    pub progress_heartbeat_interval: Mutex<Option<Duration>>,
    pub(crate) report_mcp_host: Option<Arc<crate::self_improvement::report_mcp::ReportMcpHost>>,
    pub(crate) server_token: Option<String>,
    pub local_mcp_endpoint: Mutex<Option<String>>,
    pub sandbox_host: Mutex<crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext>,
    pub model_discovery: Mutex<Option<Arc<crate::model_discovery::ModelDiscoveryCache>>>,
    pub af_attach: Mutex<Option<Arc<crate::features::af_cli::attach::AfAttachSupervisor>>>,
    pub factory_supervisor: Mutex<Option<Arc<crate::factory::loop_task::FactorySupervisor>>>,
    pub host_mode: Mutex<Option<crate::routes_wave0::HostModeHandle>>,
    pub power_gate: Mutex<Option<Arc<crate::power_gate::PowerGate>>>,
    pub vault: Mutex<Option<Arc<crate::vault::ServerVault>>>,
    pub oauth_sessions:
        Mutex<HashMap<String, crate::routes_batch3::connectors_runtime::PendingOAuthSession>>,
    pub ticket_hmac_key: std::sync::OnceLock<[u8; 32]>,
    #[cfg(any(test, feature = "test-support"))]
    pub connector_egress_overrides: Mutex<HashMap<String, std::net::SocketAddr>>,
    #[cfg(any(test, feature = "test-support"))]
    pub imap_test_ca_files: Mutex<HashMap<String, std::path::PathBuf>>,
    pub live_browser: Mutex<Option<Arc<crate::features::browser_live::LiveBrowserManager>>>,
    pub lsp_manager: Mutex<Option<Arc<crate::lsp_manager::LspManager>>>,
    pub storage_gate: Arc<crate::disk_guard::StorageGate>,
    pub disk_guard: Arc<crate::disk_guard::DiskGuard>,
    pub tool_approvals: Arc<crate::tool_approvals::ToolApprovalBroker>,
    pub subagent_control: Arc<crate::subagent_control::SubagentControlCoordinator>,
    pub voice_state: Arc<crate::routes_batch3::voice::VoiceEngineState>,
    pub mobile_parity: Arc<crate::routes_batch3::mobile_parity::MobileParityState>,
    pub orchestration: crate::orchestration::fleet_runtime::OrchestrationRuntime,
    pub(crate) work_tasks: Arc<crate::orchestration::pm_work::WorkTasks>,
    pub estop_sweep: EstopSweepSignal,
    pub provider_update: Arc<crate::provider_update::ProviderUpdateManager>,
    pub auth_checks: Arc<crate::account_auth_runtime::AuthCheckCoordinator>,
    pub usage_cache: Arc<crate::account_auth_runtime::UsageQueryCache>,
    pub active_account_turns: Arc<Mutex<HashMap<String, HashMap<String, String>>>>,
    pub logging_out_accounts: Arc<Mutex<std::collections::HashSet<String>>>,
    pub session_switch_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub page_expiry_anchors: Mutex<HashMap<String, (i64, i64, std::time::Instant)>>,
    pub active_routine_run_ids: Mutex<std::collections::HashSet<String>>,
    pub workflow_notify: Arc<tokio::sync::Notify>,
    pub limit_resume_notify: Arc<tokio::sync::Notify>,
    pub webhook_wake_notify: Arc<tokio::sync::Notify>,
    pub telegram_receive_notify: Arc<tokio::sync::Notify>,
    pub webhook_rate_limiter: Arc<crate::workflow_runtime::WebhookRateLimiter>,
    pub completion_checks: crate::completion_checks::CompletionCheckRuntime,
    #[cfg(any(test, feature = "test-support"))]
    pub test_workflow_step_runner:
        Mutex<Option<Arc<dyn crate::workflow_runtime::WorkflowStepRunner>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_webhook_wake_runner:
        Mutex<Option<Arc<dyn crate::workflow_runtime::WebhookWakeRunner>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_telegram_receive_interval: Mutex<Option<Duration>>,
    pub(crate) direct_api: Arc<crate::direct_api::DirectApiRuntimeState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveAccountTurnReservation {
    pub provider: String,
    pub session_id: String,
    pub prev_account_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountTurnReserveError {
    ConcurrentUnsupported,
    LogoutInProgress,
}

impl Batch3State {
    /// Returns the process-wide orchestration runtime (fair scheduler, wake coalescer, fleet projector).
    pub fn orchestration(&self) -> &crate::orchestration::fleet_runtime::OrchestrationRuntime {
        &self.orchestration
    }

    pub(crate) fn work_tasks(&self) -> &Arc<crate::orchestration::pm_work::WorkTasks> {
        &self.work_tasks
    }

    /// Returns the per-session async mutex used to serialize turn state transitions and CLI spawn/cancel.
    pub fn session_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .session_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            guard
                .entry(session_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub fn session_switch_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .session_switch_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            guard
                .entry(session_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub fn active_turn_count_for_account(&self, account_id: &str) -> u64 {
        self.active_account_turns
            .lock()
            .ok()
            .map(|guard| {
                guard
                    .values()
                    .flat_map(|sessions| sessions.values())
                    .filter(|aid| aid.as_str() == account_id)
                    .count() as u64
            })
            .unwrap_or(0)
    }

    pub fn has_conflicting_provider_account_turn(
        &self,
        provider: &str,
        session_id: &str,
        account_id: &str,
    ) -> bool {
        let lower = provider.trim().to_ascii_lowercase();
        let norm = af_desk_db::normalize_provider_id(&lower);
        self.active_account_turns
            .lock()
            .ok()
            .and_then(|guard| {
                guard.get(norm).map(|sessions| {
                    sessions
                        .iter()
                        .any(|(sid, aid)| sid != session_id && aid != account_id)
                })
            })
            .unwrap_or(false)
    }

    pub fn try_reserve_active_account_turn(
        &self,
        provider: &str,
        session_id: &str,
        account_id: &str,
        allow_concurrent_different_accounts: bool,
    ) -> Result<ActiveAccountTurnReservation, AccountTurnReserveError> {
        let lower = provider.trim().to_ascii_lowercase();
        let norm = af_desk_db::normalize_provider_id(&lower);
        let logout_guard = self
            .logging_out_accounts
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if logout_guard.contains(account_id) {
            return Err(AccountTurnReserveError::LogoutInProgress);
        }
        let mut guard = self
            .active_account_turns
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let sessions = guard.entry(norm.to_string()).or_default();
        if !allow_concurrent_different_accounts
            && sessions
                .iter()
                .any(|(sid, aid)| sid != session_id && aid != account_id)
        {
            return Err(AccountTurnReserveError::ConcurrentUnsupported);
        }
        let prev_account_id = sessions.insert(session_id.to_string(), account_id.to_string());
        Ok(ActiveAccountTurnReservation {
            provider: norm.to_string(),
            session_id: session_id.to_string(),
            prev_account_id,
        })
    }

    pub fn rollback_active_account_turn_reservation(
        &self,
        reservation: ActiveAccountTurnReservation,
    ) {
        if let Ok(mut guard) = self.active_account_turns.lock() {
            if let Some(prev) = reservation.prev_account_id {
                guard
                    .entry(reservation.provider)
                    .or_default()
                    .insert(reservation.session_id, prev);
            } else if let Some(sessions) = guard.get_mut(&reservation.provider) {
                sessions.remove(&reservation.session_id);
            }
        }
    }

    pub fn register_active_account_turn(&self, provider: &str, session_id: &str, account_id: &str) {
        let lower = provider.trim().to_ascii_lowercase();
        let norm = af_desk_db::normalize_provider_id(&lower);
        if let Ok(mut guard) = self.active_account_turns.lock() {
            guard
                .entry(norm.to_string())
                .or_default()
                .insert(session_id.to_string(), account_id.to_string());
        }
    }

    pub fn unregister_active_account_turn(&self, session_id: &str) {
        if let Ok(mut guard) = self.active_account_turns.lock() {
            for sessions in guard.values_mut() {
                sessions.remove(session_id);
            }
        }
    }

    pub fn rebind_active_account_turn(
        &self,
        provider: &str,
        session_id: &str,
        turn_id: &str,
        account_id: Option<&str>,
    ) {
        let turns = self
            .active_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if turns
            .get(session_id)
            .is_none_or(|handle| handle.turn_id != turn_id)
        {
            return;
        }
        self.unregister_active_account_turn(session_id);
        if let Some(account_id) = account_id {
            self.register_active_account_turn(provider, session_id, account_id);
        }
    }

    pub fn unregister_active_account_turn_if_idle(&self, session_id: &str) {
        let has_active = self
            .active_turns
            .lock()
            .map(|guard| guard.contains_key(session_id))
            .unwrap_or(true);
        if !has_active {
            self.unregister_active_account_turn(session_id);
        }
    }

    pub fn notify_estop_sweep(&self) {
        self.estop_sweep.notify();
    }

    pub fn subscribe_estop_sweep(&self) -> tokio::sync::watch::Receiver<u64> {
        self.estop_sweep.subscribe()
    }

    pub fn record_page_expiry_anchor(
        &self,
        page_id: &str,
        recorded_wall_ms: i64,
        expires_at_ms: i64,
    ) {
        let mut guard = self
            .page_expiry_anchors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(
            page_id.to_string(),
            (recorded_wall_ms, expires_at_ms, std::time::Instant::now()),
        );
    }

    pub fn is_page_expired_with_monotonic(
        &self,
        page_id: &str,
        expires_at_ms: i64,
        now_wall_ms: i64,
    ) -> bool {
        if now_wall_ms >= expires_at_ms {
            return true;
        }
        let guard = self
            .page_expiry_anchors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(&(anchor_wall_ms, anchor_expires_ms, anchor_instant)) = guard.get(page_id)
            && anchor_expires_ms == expires_at_ms
        {
            let wall_elapsed = now_wall_ms.saturating_sub(anchor_wall_ms).max(0);
            let mono_elapsed =
                i64::try_from(anchor_instant.elapsed().as_millis()).unwrap_or(i64::MAX);
            let effective_elapsed = wall_elapsed.max(mono_elapsed);
            let ttl_ms = expires_at_ms.saturating_sub(anchor_wall_ms);
            return effective_elapsed >= ttl_ms;
        }
        false
    }

    /// Keeps the wake of a turn queued behind a running turn in memory so a later queue pick-up can restore it; a restart drops it (fail-closed).
    pub fn park_queued_turn_wake(
        &self,
        session_id: &str,
        turn_id: String,
        wake: crate::orchestration::role_wake::TurnWake,
    ) {
        self.queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(session_id.to_string())
            .or_default()
            .insert(turn_id, wake);
    }

    /// Removes and returns the wake parked for queued turn `turn_id` of `session_id`.
    pub fn take_queued_turn_wake(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Option<crate::orchestration::role_wake::TurnWake> {
        let mut guard = self
            .queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let parked = guard.get_mut(session_id)?;
        let wake = parked.remove(turn_id);
        if parked.is_empty() {
            guard.remove(session_id);
        }
        wake
    }

    /// Atomically parks `wake` under `own_turn_id` and returns the wake parked for `picked_turn_id` when a queue pick-up runs a different turn; returns `wake` unchanged when both are the same turn.
    pub fn exchange_queued_turn_wake(
        &self,
        session_id: &str,
        own_turn_id: String,
        wake: Option<crate::orchestration::role_wake::TurnWake>,
        picked_turn_id: &str,
    ) -> Option<crate::orchestration::role_wake::TurnWake> {
        if own_turn_id == picked_turn_id {
            return wake;
        }
        let mut guard = self
            .queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(wake) = wake {
            guard
                .entry(session_id.to_string())
                .or_default()
                .insert(own_turn_id, wake);
        }
        let parked = guard.get_mut(session_id)?;
        let taken = parked.remove(picked_turn_id);
        if parked.is_empty() {
            guard.remove(session_id);
        }
        taken
    }

    /// Drops every wake parked for `session_id`, used when its queued turns are interrupted, stopped, halted, or archived.
    pub fn clear_queued_turn_wakes(&self, session_id: &str) {
        self.queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(session_id);
    }

    /// Returns how many wakes are parked for `session_id`.
    pub fn parked_turn_wake_count(&self, session_id: &str) -> usize {
        self.queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(session_id)
            .map_or(0, HashMap::len)
    }

    /// Returns the per-room async mutex used to serialize multi-bot chain execution and cancellation.
    pub fn room_lock(&self, room_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .room_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            guard
                .entry(room_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub fn card_commit_lock(&self, room_id: &str, card_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .card_commit_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|_, weak| weak.strong_count() > 0);
        let key = format!("{room_id}:{card_id}");
        if let Some(existing) = guard.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        let created = Arc::new(tokio::sync::Mutex::new(()));
        guard.insert(key, Arc::downgrade(&created));
        created
    }

    pub fn set_shutdown_rx(&self, rx: Option<tokio::sync::watch::Receiver<bool>>) {
        if let Ok(mut guard) = self.shutdown_rx.lock() {
            *guard = rx;
        }
    }

    pub fn subscribe_shutdown(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.shutdown_rx.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn workspace_write_lease_timeout(&self) -> Duration {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(override_timeout) = self
            .workspace_write_lease_timeout
            .lock()
            .ok()
            .and_then(|guard| *guard)
        {
            return override_timeout;
        }
        crate::workspace_isolation::DEFAULT_WORKSPACE_WRITE_LEASE_TIMEOUT
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_workspace_write_lease_timeout(&self, timeout: Option<Duration>) {
        if let Ok(mut guard) = self.workspace_write_lease_timeout.lock() {
            *guard = timeout;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn pm_work_busy_interval(&self) -> Option<Duration> {
        self.pm_work_busy_interval
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn outbound_prepare_limit(&self) -> Option<Duration> {
        self.outbound_prepare_limit
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn outbound_container_check_pause(&self) -> Option<Duration> {
        self.outbound_container_check_pause
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn running_output_interval(&self) -> Option<Duration> {
        self.running_output_interval
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    /// Returns the active progress heartbeat interval, falling back to the 5-second default.
    pub fn progress_heartbeat_interval(&self) -> Duration {
        self.progress_heartbeat_interval
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .unwrap_or(crate::session_runner::DEFAULT_PROGRESS_HEARTBEAT_INTERVAL)
            .max(crate::session_runner::MIN_PROGRESS_HEARTBEAT_INTERVAL)
    }

    /// Configures the local loopback `/mcp` endpoint URL served by this host instance.
    pub fn set_local_mcp_endpoint(&self, endpoint: Option<String>) {
        if let Ok(mut guard) = self.local_mcp_endpoint.lock() {
            *guard = endpoint;
        }
    }

    /// Returns the local loopback `/mcp` endpoint URL when this host instance is actively listening.
    pub fn local_mcp_endpoint(&self) -> Option<String> {
        self.local_mcp_endpoint
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn set_sandbox_host(
        &self,
        host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext,
    ) {
        if let Ok(mut guard) = self.sandbox_host.lock() {
            *guard = host;
        }
    }

    pub fn set_sandbox_attach_port(&self, port: u16) {
        if port == 0 {
            return;
        }
        if let Ok(mut guard) = self.sandbox_host.lock() {
            guard.attach_port = Some(port);
        }
    }

    pub fn sandbox_host(&self) -> crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
        self.sandbox_host
            .lock()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn set_model_discovery(
        &self,
        cache: Option<Arc<crate::model_discovery::ModelDiscoveryCache>>,
    ) {
        if let Ok(mut guard) = self.model_discovery.lock() {
            *guard = cache;
        }
    }

    pub fn model_discovery(&self) -> Option<Arc<crate::model_discovery::ModelDiscoveryCache>> {
        self.model_discovery
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn set_af_attach(
        &self,
        attach: Option<Arc<crate::features::af_cli::attach::AfAttachSupervisor>>,
    ) {
        if let Ok(mut guard) = self.af_attach.lock() {
            *guard = attach;
        }
    }

    pub fn notify_af_start(&self, cwd: Option<&Path>, host_id: Option<&str>) {
        if let Some(attach) = self.af_attach.lock().ok().and_then(|guard| guard.clone()) {
            attach.notify_start(cwd, host_id);
        }
    }

    pub fn set_factory_supervisor(
        &self,
        supervisor: Option<Arc<crate::factory::loop_task::FactorySupervisor>>,
    ) {
        if let Ok(mut guard) = self.factory_supervisor.lock() {
            *guard = supervisor;
        }
    }

    pub fn set_host_mode(&self, handle: Option<crate::routes_wave0::HostModeHandle>) {
        if let Ok(mut guard) = self.host_mode.lock() {
            *guard = handle;
        }
    }

    pub fn current_host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.host_mode
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(crate::routes_wave0::HostModeHandle::current_mode)
            })
            .unwrap_or(af_protocol::host_mode::HostMode::Normal)
    }

    pub fn factory_supervisor(&self) -> Option<Arc<crate::factory::loop_task::FactorySupervisor>> {
        self.factory_supervisor
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn set_power_gate(&self, power_gate: Option<Arc<crate::power_gate::PowerGate>>) {
        if let Ok(mut guard) = self.power_gate.lock() {
            *guard = power_gate;
        }
    }

    pub fn power_gate(&self) -> Option<Arc<crate::power_gate::PowerGate>> {
        self.power_gate.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn set_vault(&self, vault: Option<Arc<crate::vault::ServerVault>>) {
        if let Ok(mut guard) = self.vault.lock() {
            *guard = vault;
        }
    }

    pub fn vault(&self) -> Option<Arc<crate::vault::ServerVault>> {
        self.vault.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn ticket_hmac_key(&self) -> [u8; 32] {
        *self.ticket_hmac_key.get_or_init(|| {
            let mut key = [0u8; 32];
            if getrandom::fill(&mut key).is_err() {
                let mut h = sha2::Sha256::new();
                use sha2::Digest as _;
                h.update(af_desk_db::write::now_millis().to_le_bytes());
                h.update(std::process::id().to_le_bytes());
                let digest = h.finalize();
                key.copy_from_slice(&digest[..32]);
            }
            key
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_connector_egress_override(
        &self,
        host_port: impl Into<String>,
        addr: std::net::SocketAddr,
    ) {
        if let Ok(mut guard) = self.connector_egress_overrides.lock() {
            guard.insert(host_port.into(), addr);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn connector_egress_override(&self, host_port: &str) -> Option<std::net::SocketAddr> {
        self.connector_egress_overrides
            .lock()
            .ok()
            .and_then(|guard| guard.get(host_port).copied())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_imap_test_ca_file(&self, host_port: impl Into<String>, ca_file: std::path::PathBuf) {
        if let Ok(mut guard) = self.imap_test_ca_files.lock() {
            guard.insert(host_port.into(), ca_file);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn imap_test_ca_file(&self, host_port: &str) -> Option<std::path::PathBuf> {
        self.imap_test_ca_files
            .lock()
            .ok()
            .and_then(|guard| guard.get(host_port).cloned())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn expire_oauth_sessions(&self) {
        self.personal_oauth.expire();
        if let Ok(mut guard) = self.oauth_sessions.lock() {
            for session in guard.values_mut() {
                session.expires_at_ms = 0;
            }
        }
    }

    pub fn set_live_browser(
        &self,
        manager: Option<Arc<crate::features::browser_live::LiveBrowserManager>>,
    ) {
        if let Ok(mut guard) = self.live_browser.lock() {
            *guard = manager;
        }
    }

    pub fn live_browser(&self) -> Option<Arc<crate::features::browser_live::LiveBrowserManager>> {
        self.live_browser
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn set_configured_bind_host(&self, host: String) {
        let mut guard = self
            .configured_bind_host
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = host;
    }

    pub fn configured_bind_host(&self) -> String {
        let guard = self
            .configured_bind_host
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_empty() {
            "127.0.0.1".to_string()
        } else {
            guard.clone()
        }
    }

    pub fn host_mode(&self) -> crate::config::HostMode {
        self.host_mode
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map_or(crate::config::HostMode::Normal, |handle| {
                handle.current_mode()
            })
    }

    pub fn set_lsp_manager(&self, manager: Option<Arc<crate::lsp_manager::LspManager>>) {
        if let Ok(mut guard) = self.lsp_manager.lock() {
            *guard = manager;
        }
    }

    pub fn lsp_manager(&self) -> Option<Arc<crate::lsp_manager::LspManager>> {
        self.lsp_manager.lock().ok().and_then(|guard| guard.clone())
    }
}

pub struct Batch3Context<'a> {
    pub model_discovery: &'a crate::model_discovery::ModelDiscoveryCache,
    pub db: &'a Arc<DeskDb>,
    pub b2: &'a Arc<Batch2State>,
    pub state: &'a Arc<Batch3State>,
    pub realtime: &'a Arc<Batch4State>,
    pub data_dir: &'a Path,
    pub host_state: &'a HostRuntimeState,
    pub ingress_mode: &'a crate::auth::IngressMode,
    pub actor: &'a str,
    pub install_token: &'a str,
    pub version: &'a str,
    pub port: u16,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub bearer_token: Option<&'a str>,
    pub raw_query: Option<&'a str>,
    pub body: &'a [u8],
}

impl<'a> Batch3Context<'a> {
    pub fn as_batch2(&self) -> Batch2Context<'a> {
        Batch2Context {
            db: self.db,
            state: self.b2,
            server_state: None,
            tailscale_serve: None,
            ssh_attach: None,
            ingress_mode: self.ingress_mode,
            attach_session: None,
            actor: self.actor,
            origin: None,
            peer_ip: None,
            bearer_token: self.bearer_token,
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: self.data_dir,
            host_state: self.host_state,
            model_discovery: None,
            install_token: self.install_token,
            version: self.version,
            port: self.port,
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
            raw_query: self.raw_query,
            content_type: None,
            body: self.body,
        }
    }

    pub fn as_batch1(&self) -> Batch1Context<'a> {
        self.as_batch2().as_batch1()
    }

    pub(crate) fn as_material_guard(&self) -> crate::project_materials::MaterialGuardContext<'_> {
        crate::project_materials::MaterialGuardContext {
            db: self.db,
            b2: self.b2,
            data_dir: self.data_dir,
            actor: self.actor,
            bearer_token: self.bearer_token,
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
        }
    }

    pub(crate) async fn chat_models(&self, accounts: &[Value]) -> Response<Full<Bytes>> {
        let models = self
            .model_discovery
            .subscription_models(self.data_dir, accounts, None)
            .await;
        json_response_opts(
            StatusCode::OK,
            &json!({ "models": models }),
            self.csp_host,
            self.skip_csp,
        )
    }

    pub(crate) fn validate_session_create_effort(
        &self,
        body: &Value,
    ) -> Result<TurnEffortPatch, DbError> {
        validate_and_normalize_session_create_effort(self.model_discovery, body)
    }

    pub(crate) fn validate_default_turn_effort(
        &self,
        body: &Value,
        provider_id: &str,
        model_id: Option<&str>,
    ) -> Result<TurnEffortPatch, DbError> {
        let raw = body
            .get("effort")
            .or_else(|| body.get("input").and_then(|v| v.get("effort")));
        if raw.is_none() {
            return Ok(TurnEffortPatch::Unchanged);
        }
        if matches!(raw, Some(Value::Null)) {
            return Ok(TurnEffortPatch::Clear);
        }
        let Ok(provider) = crate::providers::SupportedProvider::from_id(provider_id) else {
            return parse_turn_effort_patch(raw, EffortValidationPolicy::Unsupported);
        };
        validate_provider_effort_patch(self.model_discovery, provider, model_id, raw, false)
    }

    pub(crate) async fn chat_model_selection(
        &self,
        body: &Value,
    ) -> Result<Option<ChatTurnModel>, DbError> {
        let Some(request) = body.get("modelSelection").filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        let explicit_account = request
            .get("accountId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let explicit_provider = request
            .get("provider")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let requested_model = request
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let raw_effort = request
            .get("effort")
            .or_else(|| body.get("effort"))
            .or_else(|| body.get("input").and_then(|v| v.get("effort")));

        if let Some(account) = explicit_account {
            let Some(model) = requested_model else {
                return Err(DbError::InvalidInput {
                    code: "invalid_model_selection",
                    message: "accountId and model are required".into(),
                });
            };
            let expected_provider = match explicit_provider {
                Some(raw) => match crate::providers::SupportedProvider::from_id(raw) {
                    Ok(p) => Some(p.id()),
                    Err(_) => {
                        return Err(DbError::InvalidInput {
                            code: "unknown_provider",
                            message: format!("Unknown provider: {raw}"),
                        });
                    }
                },
                None => None,
            };
            let accounts = run_db(self.db, |db| db.list_provider_accounts()).await?;
            let options = if expected_provider.is_some() {
                self.model_discovery
                    .subscription_models_cached(self.data_dir, &accounts, Some(account))
                    .await
            } else {
                self.model_discovery
                    .subscription_models(self.data_dir, &accounts, Some(account))
                    .await
            };
            let provider_options: Vec<_> = options
                .into_iter()
                .filter(|option| expected_provider.is_none_or(|p| option.provider == p))
                .collect();
            let matched = if model.eq_ignore_ascii_case("default") && expected_provider.is_some() {
                provider_options
                    .iter()
                    .find(|option| option.is_default)
                    .cloned()
                    .or_else(|| provider_options.into_iter().next())
            } else {
                provider_options.into_iter().find(|option| {
                    option.model == model || option.model_alias.as_deref() == Some(model)
                })
            };
            let Some(selected) = matched else {
                return Err(DbError::InvalidInput {
                    code: "model_unavailable",
                    message: "This subscription model is unavailable".into(),
                });
            };
            let agy_class_b_disabled = selected.provider
                == crate::providers::SupportedProvider::Agy.id()
                && crate::providers::agy_model_discovery::is_class_b_off();
            let policy = if selected.efforts.is_empty() || agy_class_b_disabled {
                EffortValidationPolicy::Unsupported
            } else {
                EffortValidationPolicy::AllowedList(&selected.efforts)
            };
            let effort_patch = parse_turn_effort_patch(raw_effort, policy)?;
            let (effort, clear_effort) = match effort_patch {
                TurnEffortPatch::Set(val) => (Some(val), false),
                TurnEffortPatch::Clear => (None, true),
                TurnEffortPatch::Unchanged => (None, false),
            };
            return Ok(Some(ChatTurnModel {
                account_id: (!selected.host_default).then_some(selected.account_id),
                provider: selected.provider,
                model: selected.model,
                effort,
                clear_effort,
                subscription_only: true,
                preserve_account_if_same_provider: false,
            }));
        }

        let Some(raw_provider) = explicit_provider else {
            return Err(DbError::InvalidInput {
                code: "invalid_model_selection",
                message: "accountId and model are required".into(),
            });
        };
        let Ok(provider) = crate::providers::SupportedProvider::from_id(raw_provider) else {
            return Err(DbError::InvalidInput {
                code: "unknown_provider",
                message: format!("Unknown provider: {raw_provider}"),
            });
        };
        let provider_id = provider.id();
        let disabled = af_desk_db::settings::read_disabled_providers(self.data_dir);
        af_protocol::policy::provider_decision(provider_id, &disabled)
            .map_err(crate::policy_shadow::stop_deny_db_error)?;
        let sanitized_model = requested_model.unwrap_or("default").to_string();
        let effort_patch = if raw_effort.is_none() {
            TurnEffortPatch::Unchanged
        } else if matches!(raw_effort, Some(Value::Null)) {
            TurnEffortPatch::Clear
        } else {
            reject_agy_suffixed_model_with_effort(
                self.model_discovery,
                provider,
                requested_model,
                raw_effort,
                provider.descriptor().models.reasoning_effort,
                crate::providers::agy_model_discovery::is_class_b_off(),
            )?;
            let lookup_model = (!sanitized_model.eq_ignore_ascii_case("default"))
                .then_some(sanitized_model.as_str());
            validate_provider_effort_patch(
                self.model_discovery,
                provider,
                lookup_model,
                raw_effort,
                false,
            )?
        };
        let (effort, clear_effort) = match effort_patch {
            TurnEffortPatch::Set(val) => (Some(val), false),
            TurnEffortPatch::Clear => (None, true),
            TurnEffortPatch::Unchanged => (None, false),
        };
        Ok(Some(ChatTurnModel {
            account_id: None,
            provider: provider_id.to_string(),
            model: sanitized_model,
            effort,
            clear_effort,
            subscription_only: false,
            preserve_account_if_same_provider: true,
        }))
    }

    pub fn parse_json(&self) -> Result<Value, Box<Response<Full<Bytes>>>> {
        parse_json_body(self.body, &self.as_batch2())
    }

    pub fn parse_json_or_empty(&self) -> Result<Value, Box<Response<Full<Bytes>>>> {
        parse_json_body_or_empty_obj(self.body, &self.as_batch2())
    }

    pub fn err(&self, status: StatusCode, code: &str, msg: &str) -> Response<Full<Bytes>> {
        json_error_opts(status, code, msg, self.csp_host, self.skip_csp)
    }
}

pub(crate) fn validate_and_normalize_session_create_effort(
    model_discovery: &crate::model_discovery::ModelDiscoveryCache,
    body: &Value,
) -> Result<TurnEffortPatch, DbError> {
    let raw = body
        .get("effort")
        .or_else(|| body.get("input").and_then(|v| v.get("effort")));
    if raw.is_none() {
        return Ok(TurnEffortPatch::Unchanged);
    }
    if matches!(raw, Some(Value::Null)) {
        return Ok(TurnEffortPatch::Clear);
    }
    let provider_id = body
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let model_id = body
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(raw_provider) = provider_id
        && let Ok(provider) = crate::providers::SupportedProvider::from_id(raw_provider)
    {
        validate_provider_effort_patch(model_discovery, provider, model_id, raw, true)
    } else {
        parse_turn_effort_patch(raw, EffortValidationPolicy::CanonicalFallback)
    }
}

fn reject_agy_suffixed_model_with_effort(
    model_discovery: &crate::model_discovery::ModelDiscoveryCache,
    provider: crate::providers::SupportedProvider,
    model_id: Option<&str>,
    raw: Option<&Value>,
    descriptor_reasoning_effort: bool,
    class_b_off: bool,
) -> Result<(), DbError> {
    if provider != crate::providers::SupportedProvider::Agy {
        return Ok(());
    }
    let Some(mid) = model_id.map(str::trim).filter(|m| !m.is_empty()) else {
        return Ok(());
    };
    let Some(eff) = raw
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let has_cached_live_agy = model_discovery
        .cached_model_efforts(provider, None)
        .is_some();
    if !has_cached_live_agy && (class_b_off || !descriptor_reasoning_effort) {
        return Ok(());
    }
    let cached_for_model = model_discovery.cached_model_efforts(provider, Some(mid));
    let is_known_base_with_efforts = cached_for_model
        .as_ref()
        .is_some_and(|effs| !effs.is_empty());
    let base_models: Vec<String> = if is_known_base_with_efforts {
        vec![mid.to_string()]
    } else {
        Vec::new()
    };
    let levels: Vec<String> = if let Some(effs) = cached_for_model.filter(|e| !e.is_empty()) {
        effs
    } else if let Some(base_effs) = mid
        .rsplit_once('-')
        .and_then(|(base, _)| model_discovery.cached_model_efforts(provider, Some(base)))
        .filter(|e| !e.is_empty())
    {
        base_effs
    } else {
        CANONICAL_REASONING_EFFORTS
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    };
    if let Err(message) = crate::providers::agy_model_discovery::validate_agy_model_effort_pair(
        mid,
        Some(eff),
        &base_models,
        &levels,
    ) {
        return Err(DbError::InvalidInput {
            code: "invalid_effort",
            message,
        });
    }
    Ok(())
}

fn validate_provider_effort_patch(
    model_discovery: &crate::model_discovery::ModelDiscoveryCache,
    provider: crate::providers::SupportedProvider,
    model_id: Option<&str>,
    raw: Option<&Value>,
    allow_legacy_cold_create: bool,
) -> Result<TurnEffortPatch, DbError> {
    validate_provider_effort_patch_with_options(
        model_discovery,
        provider,
        model_id,
        raw,
        allow_legacy_cold_create,
        provider.descriptor().models.reasoning_effort,
        crate::providers::agy_model_discovery::is_class_b_off(),
    )
}

fn validate_provider_effort_patch_with_options(
    model_discovery: &crate::model_discovery::ModelDiscoveryCache,
    provider: crate::providers::SupportedProvider,
    model_id: Option<&str>,
    raw: Option<&Value>,
    allow_legacy_cold_create: bool,
    descriptor_reasoning_effort: bool,
    class_b_off: bool,
) -> Result<TurnEffortPatch, DbError> {
    reject_agy_suffixed_model_with_effort(
        model_discovery,
        provider,
        model_id,
        raw,
        descriptor_reasoning_effort,
        class_b_off,
    )?;
    let cached = model_discovery.cached_model_efforts(provider, model_id);
    if provider == crate::providers::SupportedProvider::Agy {
        let has_cached_live_agy = model_discovery
            .cached_model_efforts(provider, None)
            .is_some();
        if class_b_off {
            return if !has_cached_live_agy && allow_legacy_cold_create {
                parse_turn_effort_patch(raw, EffortValidationPolicy::CanonicalFallback)
            } else {
                parse_turn_effort_patch(raw, EffortValidationPolicy::Unsupported)
            };
        }
        if has_cached_live_agy {
            return match cached {
                Some(efforts) if !efforts.is_empty() => {
                    parse_turn_effort_patch(raw, EffortValidationPolicy::AllowedList(&efforts))
                }
                _ => parse_turn_effort_patch(raw, EffortValidationPolicy::Unsupported),
            };
        }
        return if descriptor_reasoning_effort || allow_legacy_cold_create {
            parse_turn_effort_patch(raw, EffortValidationPolicy::CanonicalFallback)
        } else {
            parse_turn_effort_patch(raw, EffortValidationPolicy::Unsupported)
        };
    }
    if !descriptor_reasoning_effort {
        if allow_legacy_cold_create {
            return parse_turn_effort_patch(raw, EffortValidationPolicy::CanonicalFallback);
        }
        return parse_turn_effort_patch(raw, EffortValidationPolicy::Unsupported);
    }
    match cached {
        Some(efforts) if efforts.is_empty() => {
            parse_turn_effort_patch(raw, EffortValidationPolicy::Unsupported)
        }
        Some(efforts) => {
            parse_turn_effort_patch(raw, EffortValidationPolicy::AllowedList(&efforts))
        }
        None => parse_turn_effort_patch(raw, EffortValidationPolicy::CanonicalFallback),
    }
}

const CANONICAL_REASONING_EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];

pub(crate) enum EffortValidationPolicy<'a> {
    Unsupported,
    AllowedList(&'a [String]),
    CanonicalFallback,
}

pub(crate) fn parse_turn_effort_patch(
    raw: Option<&Value>,
    policy: EffortValidationPolicy<'_>,
) -> Result<TurnEffortPatch, DbError> {
    let Some(value) = raw else {
        return Ok(TurnEffortPatch::Unchanged);
    };
    if value.is_null() {
        return Ok(TurnEffortPatch::Clear);
    }
    let Some(text) = value.as_str() else {
        return Err(DbError::InvalidInput {
            code: "invalid_effort",
            message: "effort must be a string or null".into(),
        });
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(TurnEffortPatch::Clear);
    }
    let normalized = trimmed.to_ascii_lowercase();
    if !crate::providers::drivers::is_safe_effort_token(&normalized) {
        return Err(DbError::InvalidInput {
            code: "invalid_effort",
            message: "effort contains unsupported characters".into(),
        });
    }
    match policy {
        EffortValidationPolicy::Unsupported => Err(DbError::InvalidInput {
            code: "invalid_effort",
            message: "This model does not support reasoning effort selection".into(),
        }),
        EffortValidationPolicy::AllowedList(allowed) => {
            if allowed
                .iter()
                .any(|entry| entry.eq_ignore_ascii_case(&normalized))
            {
                Ok(TurnEffortPatch::Set(normalized))
            } else {
                Err(DbError::InvalidInput {
                    code: "invalid_effort",
                    message: format!("Effort '{normalized}' is not supported by this model"),
                })
            }
        }
        EffortValidationPolicy::CanonicalFallback => {
            if CANONICAL_REASONING_EFFORTS.contains(&normalized.as_str()) {
                Ok(TurnEffortPatch::Set(normalized))
            } else {
                Err(DbError::InvalidInput {
                    code: "invalid_effort",
                    message: format!("Effort '{normalized}' is not a valid reasoning effort"),
                })
            }
        }
    }
}

pub async fn try_handle_batch3(
    method: &Method,
    decoded_path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    try_handle_batch3_with_headers(method, decoded_path, None, ctx).await
}

pub async fn try_handle_batch3_with_headers(
    method: &Method,
    decoded_path: &str,
    headers: Option<&http::HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let trimmed = decoded_path.strip_prefix("/api")?;

    if personal_management::matches(method, decoded_path) {
        return Some(personal_management::handle(ctx, decoded_path).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::slack::LINK {
        return Some(crate::personal_connections::slack::link_connector(ctx).await);
    }
    if *method == Method::PUT
        && decoded_path == crate::personal_connections::actions::ACTION_PERMISSION
    {
        return Some(crate::personal_connections::actions::handle_action_permission(ctx).await);
    }
    if crate::personal_connections::actions::parse_action_route(method, decoded_path).is_some() {
        return Some(
            crate::personal_connections::actions::handle_actions_route(method, decoded_path, ctx)
                .await,
        );
    }
    if crate::personal_connections::reply_drafts::parse_route(method, decoded_path).is_some() {
        return Some(
            crate::personal_connections::reply_drafts::handle_route(method, decoded_path, ctx)
                .await,
        );
    }
    if *method == Method::PUT && decoded_path == crate::personal_connections::chat::GRANT {
        return Some(crate::personal_connections::chat::permission(ctx).await);
    }
    if *method == Method::PUT && decoded_path == crate::personal_connections::WORKFLOW_PERMISSION {
        return Some(bot_workflows::personal::permission(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::READ {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "personal_read_denied",
            "Start an approved workflow.",
        ));
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::WEB_READ {
        return Some(crate::features::browser_live::public_read::handle_public_web_read(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_START {
        return Some(crate::features::browser_live::handoff::handle_handoff_start(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_CLAIM {
        return Some(crate::features::browser_live::handoff::handle_handoff_claim(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_INPUT {
        return Some(crate::features::browser_live::handoff::handle_handoff_input(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_COMPLETE {
        return Some(crate::features::browser_live::handoff::handle_handoff_complete(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_CANCEL {
        return Some(crate::features::browser_live::handoff::handle_handoff_cancel(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_READ {
        return Some(crate::features::browser_live::handoff::handle_handoff_read(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_END_TASK {
        return Some(crate::features::browser_live::handoff::handle_handoff_end_task(ctx).await);
    }
    if *method == Method::POST && decoded_path == crate::personal_connections::HANDOFF_LOGOUT {
        return Some(crate::features::browser_live::handoff::handle_handoff_logout(ctx).await);
    }
    if let Some(session_id) = crate::personal_connections::handoff_session_id(method, decoded_path)
    {
        return Some(
            crate::features::browser_live::handoff::handle_handoff_session_status(session_id, ctx)
                .await,
        );
    }
    if let Some(resp) =
        crate::personal_connections::device::try_handle(method, decoded_path, ctx).await
    {
        return Some(resp);
    }
    if let Some(resp) = crate::personal_host::try_handle(method, decoded_path, ctx).await {
        return Some(resp);
    }
    if let Some(id) = crate::personal_connections::revoke_id(method, decoded_path) {
        return Some(crate::personal_connections::revoke(id, ctx).await);
    }

    if let Some(parent) = subagent_stop::parent_id(method, decoded_path) {
        return Some(subagent_stop::handle(parent, ctx).await);
    }

    if trimmed == "/recall/memories" || trimmed.starts_with("/recall/memories/") {
        return crate::approved_recall::handle_recall_memories(method, trimmed, ctx).await;
    }
    if crate::routes_personal_assist::is_personal_assist_path(trimmed) {
        if let Some(response) = crate::personal_access::handle(method, trimmed, ctx) {
            return Some(response);
        }
        return crate::routes_personal_assist::handle_batch3(method, trimmed, ctx).await;
    }
    if trimmed == "/schedules/calendar" {
        return crate::schedule::handle_calendar_route(method, ctx).await;
    }
    if trimmed == "/schedules/parse" {
        return crate::schedule::handle_parse_schedule_route(method, ctx).await;
    }
    if (trimmed == "/tool-approvals"
        || trimmed.starts_with("/tool-approvals/")
        || (trimmed.starts_with("/sessions/") && trimmed.contains("/tool-approvals")))
        && let Some(resp) = crate::tool_approvals::handle_route(method, trimmed, ctx).await
    {
        return Some(resp);
    }
    if (trimmed == "/browser/dev-servers"
        || (trimmed.starts_with("/sessions/") && trimmed.contains("/browser")))
        && let Some(resp) =
            crate::features::browser_live::workbench_routes::handle(method, trimmed, ctx).await
    {
        return Some(resp);
    }
    if trimmed.starts_with("/sessions/")
        && let Some(resp) = derived_sessions::handle(method, trimmed, ctx).await
    {
        return Some(resp);
    }
    if let Some(resp) = skill_script_approvals::refuse_out_of_scope(method, trimmed, ctx).await {
        return Some(resp);
    }
    if let Some(resp) = bot_approvals::try_handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if (trimmed == "/sessions"
        || trimmed.starts_with("/sessions/")
        || trimmed == "/inbox"
        || trimmed.starts_with("/inbox/")
        || (trimmed.starts_with("/projects/") && trimmed.contains("/swarm/batches"))
        || trimmed.starts_with("/orchestration")
        || trimmed == "/conflicts"
        || trimmed.starts_with("/conflicts/"))
        && let Some(resp) = sessions_inbox_orch::handle(method, trimmed, ctx).await
    {
        return Some(resp);
    }
    if (trimmed == "/mobile/devices"
        || trimmed == "/mobile/push-token"
        || trimmed == "/bots/estop"
        || trimmed == "/bots/estop/release-challenge"
        || trimmed == "/bots/tickets/biometric-challenge"
        || trimmed == "/bots/tickets/issue"
        || trimmed == "/bots/tickets/dispatch")
        && let Some(resp) = mobile_parity::handle(method, trimmed, ctx).await
    {
        return Some(resp);
    }
    if trimmed.starts_with("/bots/")
        && let Some(resp) = bot_skills_tone::handle(method, trimmed, ctx).await
    {
        return Some(resp);
    }
    if trimmed == "/bots"
        || trimmed.starts_with("/bots/")
        || trimmed == "/rooms"
        || trimmed.starts_with("/rooms/")
    {
        return bots_platform::handle(method, trimmed, ctx).await;
    }
    if trimmed.starts_with("/channels")
        || trimmed == "/webhooks"
        || trimmed.starts_with("/webhooks/")
        || trimmed == "/connectors"
        || trimmed.starts_with("/connectors/")
    {
        return channels_connectors::handle_with_headers(method, trimmed, headers, ctx).await;
    }
    if let Some(project) = trimmed
        .strip_prefix("/projects/")
        .and_then(|tail| tail.strip_suffix("/skill-evaluation"))
        && !project.is_empty()
        && !project.contains('/')
    {
        return Some(crate::skill_evaluation::handle(ctx, method, project).await);
    }
    if trimmed.starts_with("/projects/")
        && trimmed.contains("/self-improvement")
        && let Some(resp) =
            crate::self_improvement::handle_project_route(method, trimmed, ctx).await
    {
        return Some(resp);
    }
    if (trimmed == "/stt"
        || trimmed == "/tts"
        || trimmed == "/voice"
        || trimmed.starts_with("/voice/")
        || trimmed == "/utility/speech-summary")
        && let Some(resp) = voice::handle(method, trimmed, headers, ctx).await
    {
        return Some(resp);
    }
    if let Some(resp) = studios_smalls::handle(method, trimmed, ctx) {
        return Some(resp);
    }
    studios_workbench_factory::handle_with_headers(method, trimmed, headers, ctx).await
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::{TurnEffortPatch, validate_provider_effort_patch_with_options};
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::providers::SupportedProvider;

    fn cache_with_agy_models(
        models: serde_json::Value,
    ) -> (std::path::PathBuf, ModelDiscoveryCache) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-routes-batch3-effort-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let payload = json!({
            "version": 2,
            "providers": {
                "agy": {
                    "provider": "agy",
                    "fingerprint": {
                        "binaryPath": "/bin/agy",
                        "fileSizeBytes": 128,
                        "mtimeUnixSecs": 1,
                    },
                    "status": "live",
                    "fetchedAt": "2026-12-06T00:00:00Z",
                    "models": models,
                }
            }
        });
        fs::write(
            dir.join("provider-models-cache.json"),
            serde_json::to_string_pretty(&payload).expect("encode cache"),
        )
        .expect("write cache");
        let cache = ModelDiscoveryCache::new_with_env(Some(&dir), Some(dir.clone()), None);
        (dir, cache)
    }

    #[test]
    fn agy_effort_validation_enforces_unlisted_class_b_off_base_suffix_and_cold_create() {
        let (dir, live_cache) = cache_with_agy_models(json!([
            {
                "id": "gemini-4-neon",
                "label": "Gemini 4 Neon",
                "efforts": ["low", "high"],
                "defaultEffort": "high",
                "isDefault": true,
                "reasoningEffort": true
            },
            {
                "id": "gemini-5-max",
                "label": "Gemini 5 Max",
                "efforts": ["low", "high"],
                "defaultEffort": "high",
                "isDefault": false,
                "reasoningEffort": true
            },
            {
                "id": "gemini-pro-orchestrator",
                "label": "Gemini Pro Orchestrator",
                "efforts": [],
                "defaultEffort": null,
                "isDefault": false,
                "reasoningEffort": false
            }
        ]));

        assert_eq!(
            validate_provider_effort_patch_with_options(
                &live_cache,
                SupportedProvider::Agy,
                Some("gemini-5-max"),
                Some(&json!("low")),
                true,
                true,
                false,
            )
            .expect("discovered base model ending in -max must be allowed"),
            TurnEffortPatch::Set("low".to_string())
        );

        let suffixed_err = validate_provider_effort_patch_with_options(
            &live_cache,
            SupportedProvider::Agy,
            Some("gemini-4-neon-high"),
            Some(&json!("low")),
            true,
            true,
            false,
        )
        .expect_err("suffixed model with separate effort must be rejected");
        assert!(
            format!("{suffixed_err:?}").contains("Effort-suffixed"),
            "err={suffixed_err:?}"
        );

        assert!(
            validate_provider_effort_patch_with_options(
                &live_cache,
                SupportedProvider::Agy,
                Some("gemini-unlisted-model"),
                Some(&json!("low")),
                true,
                true,
                false,
            )
            .is_err(),
            "unlisted agy model must be rejected even when descriptor reasoning_effort is true"
        );

        assert!(
            validate_provider_effort_patch_with_options(
                &live_cache,
                SupportedProvider::Agy,
                Some("gemini-4-neon"),
                Some(&json!("low")),
                true,
                true,
                true,
            )
            .is_err(),
            "class_b_off=true must fail closed and reject cached ACP efforts"
        );

        let cold_cache = ModelDiscoveryCache::new_with_env(None, None, None);
        assert_eq!(
            validate_provider_effort_patch_with_options(
                &cold_cache,
                SupportedProvider::Agy,
                Some("gemini-4-neon-high"),
                Some(&json!("medium")),
                true,
                false,
                false,
            )
            .expect("default-OFF legacy cold create preserves canonical fallback"),
            TurnEffortPatch::Set("medium".to_string())
        );
        assert!(
            validate_provider_effort_patch_with_options(
                &cold_cache,
                SupportedProvider::Agy,
                Some("gemini-4-neon-high"),
                Some(&json!("medium")),
                false,
                false,
                false,
            )
            .is_err(),
            "default-OFF cold PATCH/messages must reject effort"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    fn turn_wake(
        db: &af_desk_db::DeskDb,
        user_turn_id: &str,
    ) -> crate::orchestration::role_wake::TurnWake {
        use crate::orchestration::role_wake::{
            RoleTarget, TurnWake, WakeOrigin, WakeProvenance, authorize_role_wake,
        };
        TurnWake {
            grant: authorize_role_wake(
                db,
                RoleTarget::Orchestrator,
                WakeProvenance::User,
                WakeOrigin::Direct,
            )
            .expect("grant"),
            user_turn_id: user_turn_id.to_string(),
        }
    }

    #[test]
    fn queue_pick_up_parks_its_own_wake_and_restores_the_picked_turn_wake() {
        let db =
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("db");
        let state = super::Batch3State::default();
        let older = turn_wake(&db, "t-older");
        let newer = turn_wake(&db, "t-newer");
        state.park_queued_turn_wake("s1", "t-older".to_string(), older.clone());
        let restored = state.exchange_queued_turn_wake(
            "s1",
            "t-newer".to_string(),
            Some(newer.clone()),
            "t-older",
        );
        assert_eq!(restored, Some(older));
        assert_eq!(
            state.take_queued_turn_wake("s1", "t-newer"),
            Some(newer.clone())
        );
        assert_eq!(state.parked_turn_wake_count("s1"), 0);
        assert_eq!(
            state.exchange_queued_turn_wake(
                "s1",
                "t-same".to_string(),
                Some(newer.clone()),
                "t-same"
            ),
            Some(newer)
        );
        assert_eq!(state.parked_turn_wake_count("s1"), 0);
    }

    #[test]
    fn clearing_a_session_drops_only_its_parked_wakes() {
        let db =
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("db");
        let state = super::Batch3State::default();
        state.park_queued_turn_wake("s1", "a".to_string(), turn_wake(&db, "a"));
        state.park_queued_turn_wake("s1", "b".to_string(), turn_wake(&db, "b"));
        state.park_queued_turn_wake("s2", "c".to_string(), turn_wake(&db, "c"));
        state.clear_queued_turn_wakes("s1");
        assert_eq!(state.parked_turn_wake_count("s1"), 0);
        assert_eq!(state.parked_turn_wake_count("s2"), 1);
        assert!(state.take_queued_turn_wake("s1", "a").is_none());
        assert!(state.take_queued_turn_wake("s2", "c").is_some());
    }

    #[test]
    fn account_turn_reservation_rollback_preserves_running_turn_and_blocks_during_logout() {
        let state = super::Batch3State::default();
        let first = state
            .try_reserve_active_account_turn("claude", "s1", "acc-a", false)
            .expect("first turn reserves acc-a");
        assert!(first.prev_account_id.is_none());

        let dup = state
            .try_reserve_active_account_turn("claude", "s1", "acc-a", false)
            .expect("duplicate dispatch on same session re-reserves acc-a");
        assert_eq!(dup.prev_account_id.as_deref(), Some("acc-a"));

        state.rollback_active_account_turn_reservation(dup);
        assert_eq!(
            state.try_reserve_active_account_turn("claude", "s2", "acc-b", false),
            Err(super::AccountTurnReserveError::ConcurrentUnsupported)
        );

        state.rollback_active_account_turn_reservation(first);
        let second = state
            .try_reserve_active_account_turn("claude", "s2", "acc-b", false)
            .expect("s2 succeeds after s1 released");
        state.rollback_active_account_turn_reservation(second);

        state
            .logging_out_accounts
            .lock()
            .unwrap()
            .insert("acc-a".to_string());
        assert_eq!(
            state.try_reserve_active_account_turn("claude", "s1", "acc-a", false),
            Err(super::AccountTurnReserveError::LogoutInProgress)
        );
        state.logging_out_accounts.lock().unwrap().remove("acc-a");
        assert!(
            state
                .try_reserve_active_account_turn("claude", "s1", "acc-a", false)
                .is_ok()
        );
    }
}
