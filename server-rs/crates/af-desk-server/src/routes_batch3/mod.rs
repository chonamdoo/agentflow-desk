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
pub mod bots_document_drafts;
pub mod bots_platform;
pub mod channels_connectors;
pub mod channels_ops;
pub mod connections_capabilities;
pub mod connectors_runtime;
pub mod derived_sessions;
pub mod limit_resume_routes;
pub mod live_surface;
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
pub mod session_agents;
pub mod session_delete;
mod session_flow;
pub mod session_schedule_routes;
pub mod sessions_inbox_orch;
mod skill_script_approvals;
pub mod studios_smalls;
pub mod studios_workbench_factory;
pub mod subagent_stop;
pub mod voice;
pub mod work_tasks;
pub mod workflow_trials;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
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

use crate::batch1_context::Batch1Context;
use crate::batch2_state::{Batch2RequestContext, Batch2State};
use crate::event_hub::Batch4State;
use crate::http_primitives::{parse_json_body_opts, parse_json_body_or_empty_obj_opts, run_db};
use crate::routes_wave0::{HostRuntimeState, json_error_opts, json_response_opts};

pub use crate::runtime_state::{
    ActiveBotTurnMap, ActiveRoomRunHandle, ActiveTurnHandle, BotRuntimeState, EstopSweepSignal,
    ExecEnvState,
};
pub use crate::session_state::{
    AccountTurnReserveError, ActiveAccountTurnReservation, SessionRuntimeState,
};

pub struct Batch3State {
    pub env: Arc<ExecEnvState>,
    pub bot: Arc<BotRuntimeState>,
    pub session: Arc<SessionRuntimeState>,
    pub personal_workflow_server: Option<af_desk_db::bot_workflows::personal::WorkflowServer>,
    pub personal_oauth: personal_oauth::State,
    pub personal_reads: crate::personal_connections::ReadService,
    pub personal_action_leases: Arc<Mutex<std::collections::HashSet<String>>>,
    pub personal_host: crate::personal_host::PersonalHostRuntime,
    pub configured_bind_host: Mutex<String>,
    pub studios: Mutex<BTreeMap<String, Value>>,
    pub recipes: Mutex<BTreeMap<String, Value>>,
    pub qa_evidence: Mutex<BTreeMap<String, Value>>,
    pub bot_routines: Mutex<BTreeMap<String, Value>>,
    pub bot_backups: Mutex<Vec<Value>>,
    pub studios_loaded: AtomicBool,
    pub card_commit_locks: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub workspace_write_lease_timeout: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub outbound_prepare_limit: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub outbound_container_check_pause: Mutex<Option<Duration>>,
    pub model_discovery: Mutex<Option<Arc<crate::model_discovery::ModelDiscoveryCache>>>,
    pub factory_supervisor: Mutex<Option<Arc<crate::factory::loop_task::FactorySupervisor>>>,
    pub oauth_sessions:
        Mutex<HashMap<String, crate::routes_batch3::connectors_runtime::PendingOAuthSession>>,
    pub ticket_hmac_key: std::sync::OnceLock<[u8; 32]>,
    #[cfg(any(test, feature = "test-support"))]
    pub connector_egress_overrides: Mutex<HashMap<String, std::net::SocketAddr>>,
    #[cfg(any(test, feature = "test-support"))]
    pub imap_test_ca_files: Mutex<HashMap<String, std::path::PathBuf>>,
    pub live_browser: Mutex<Option<Arc<crate::features::browser_live::LiveBrowserManager>>>,
    pub live_surfaces: Arc<crate::live_surface_sessions::LiveSurfaceSessionManager>,
    pub live_surface_bridges: Arc<crate::features::live_surface_bridges::LiveSurfaceBridgeManager>,
    pub storage_gate: Arc<crate::disk_guard::StorageGate>,
    pub disk_guard: Arc<crate::disk_guard::DiskGuard>,
    pub voice_state: Arc<crate::routes_batch3::voice::VoiceEngineState>,
    pub mobile_parity: Arc<crate::routes_batch3::mobile_parity::MobileParityState>,
    pub fork_previews: Arc<crate::routes_batch3::derived_sessions::ForkPreviewStore>,
    pub work_tasks: Arc<crate::orchestration::pm_work::WorkTasks>,
    pub work_board_epoch: i64,
    pub work_board_seq: std::sync::atomic::AtomicI64,
    pub auth_checks: Arc<crate::account_auth_runtime::AuthCheckCoordinator>,
    pub usage_cache: Arc<crate::account_auth_runtime::UsageQueryCache>,
    pub page_expiry_anchors: Mutex<HashMap<String, (i64, i64, std::time::Instant)>>,
    pub limit_resume_notify: Arc<tokio::sync::Notify>,
    pub telegram_receive_notify: Arc<tokio::sync::Notify>,
    pub webhook_rate_limiter: Arc<crate::workflow_runtime::WebhookRateLimiter>,
    pub completion_checks: Arc<crate::completion_checks::CompletionCheckRuntime>,
    pub human_checks_enabled: AtomicBool,
    pub external_paired_bots: Arc<crate::external_paired_bot::ExternalPairedBotRuntime>,
    pub remote_relay_status: crate::encrypted_remote_ingress::RemoteRelayStatusHandle,
    #[cfg(any(test, feature = "test-support"))]
    pub test_workflow_step_runner:
        Mutex<Option<Arc<dyn crate::workflow_runtime::WorkflowStepRunner>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_webhook_wake_runner:
        Mutex<Option<Arc<dyn crate::workflow_runtime::WebhookWakeRunner>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_improvement_reviewer_runner: Mutex<
        Option<Arc<dyn crate::self_improvement::project_improvement::ImprovementReviewerRunner>>,
    >,
    #[cfg(any(test, feature = "test-support"))]
    pub test_improvement_proposal_runner: Mutex<
        Option<Arc<dyn crate::self_improvement::project_improvement::ImprovementProposalRunner>>,
    >,
    #[cfg(any(test, feature = "test-support"))]
    pub test_project_improvement_handoff_state: Mutex<Option<crate::capability::State>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_telegram_receive_interval: Mutex<Option<Duration>>,
}

impl Default for Batch3State {
    fn default() -> Self {
        let env = Arc::new(ExecEnvState::default());
        let bot = Arc::new(BotRuntimeState::new(env));
        Self::assemble(Arc::new(SessionRuntimeState::new(bot)))
    }
}

impl Batch3State {
    pub fn assemble(session: Arc<SessionRuntimeState>) -> Self {
        session
            .pm_turn_starter
            .get_or_init(|| crate::routes_batch3::sessions_inbox_orch::start_boxed_pm_turn);
        session.side_chat_parent_deliverer.get_or_init(|| {
            crate::routes_batch3::sessions_inbox_orch::deliver_boxed_side_chat_message_to_parent
        });
        let work_tasks: Arc<crate::orchestration::pm_work::WorkTasks> = Default::default();
        let _ = session
            .work_tasks_host
            .set(Arc::clone(&work_tasks) as Arc<dyn crate::session_state::WorkTasksHost>);
        let limit_resume_notify = Arc::clone(&session.limit_resume_notify);
        let completion_checks = Arc::clone(&session.completion_checks);
        let disk_guard = Arc::clone(&session.disk_guard);
        let live_surfaces: Arc<crate::live_surface_sessions::LiveSurfaceSessionManager> =
            Default::default();
        let live_surface_bridges: Arc<
            crate::features::live_surface_bridges::LiveSurfaceBridgeManager,
        > = Default::default();
        live_surfaces.set_input_sink(Some(Arc::clone(&live_surface_bridges)
            as Arc<dyn crate::live_surface_sessions::LiveSurfaceInputSink>));
        Self {
            env: Arc::clone(&session.env),
            bot: Arc::clone(&session.bot),
            session,
            personal_workflow_server: Default::default(),
            personal_oauth: Default::default(),
            personal_reads: Default::default(),
            personal_action_leases: Default::default(),
            personal_host: Default::default(),
            configured_bind_host: Default::default(),
            studios: Default::default(),
            recipes: Default::default(),
            qa_evidence: Default::default(),
            bot_routines: Default::default(),
            bot_backups: Default::default(),
            studios_loaded: Default::default(),
            card_commit_locks: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            workspace_write_lease_timeout: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            outbound_prepare_limit: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            outbound_container_check_pause: Default::default(),
            model_discovery: Default::default(),
            factory_supervisor: Default::default(),
            oauth_sessions: Default::default(),
            ticket_hmac_key: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            connector_egress_overrides: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            imap_test_ca_files: Default::default(),
            live_browser: Default::default(),
            live_surfaces,
            live_surface_bridges,
            storage_gate: Default::default(),
            disk_guard,
            voice_state: Default::default(),
            mobile_parity: Default::default(),
            fork_previews: Default::default(),
            work_tasks,
            work_board_epoch: 0,
            work_board_seq: std::sync::atomic::AtomicI64::new(0),
            auth_checks: Default::default(),
            usage_cache: Default::default(),
            page_expiry_anchors: Default::default(),
            limit_resume_notify,
            telegram_receive_notify: Default::default(),
            webhook_rate_limiter: Default::default(),
            completion_checks,
            human_checks_enabled: AtomicBool::new(false),
            external_paired_bots: Arc::new(
                crate::external_paired_bot::ExternalPairedBotRuntime::disabled(),
            ),
            remote_relay_status: crate::encrypted_remote_ingress::RemoteRelayStatusHandle::disabled(
            ),
            #[cfg(any(test, feature = "test-support"))]
            test_workflow_step_runner: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_webhook_wake_runner: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_improvement_reviewer_runner: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_improvement_proposal_runner: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_project_improvement_handoff_state: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_telegram_receive_interval: Default::default(),
        }
    }

    /// Returns the process-wide orchestration runtime (fair scheduler, wake coalescer, fleet projector).
    pub fn orchestration(&self) -> &crate::orchestration::fleet_runtime::OrchestrationRuntime {
        self.session.orchestration()
    }

    pub fn work_tasks(&self) -> &Arc<crate::orchestration::pm_work::WorkTasks> {
        &self.work_tasks
    }

    pub fn external_paired_bots(
        &self,
    ) -> &Arc<crate::external_paired_bot::ExternalPairedBotRuntime> {
        &self.external_paired_bots
    }

    pub fn paired_bot_turn_bridge<'a>(
        &'a self,
        db: Option<&'a DeskDb>,
    ) -> crate::external_paired_bot::PairedBotTurnBridge<'a> {
        crate::external_paired_bot::PairedBotTurnBridge::new(&self.external_paired_bots, db)
    }

    /// Returns the per-session async mutex used to serialize turn state transitions and CLI spawn/cancel.
    pub fn session_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.session.session_lock(session_id)
    }

    pub fn session_switch_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.session.session_switch_lock(session_id)
    }

    pub fn try_reserve_active_account_turn(
        &self,
        provider: &str,
        session_id: &str,
        account_id: &str,
        allow_concurrent_different_accounts: bool,
    ) -> Result<ActiveAccountTurnReservation, AccountTurnReserveError> {
        self.session.try_reserve_active_account_turn(
            provider,
            session_id,
            account_id,
            allow_concurrent_different_accounts,
        )
    }

    pub fn rollback_active_account_turn_reservation(
        &self,
        reservation: ActiveAccountTurnReservation,
    ) {
        self.session
            .rollback_active_account_turn_reservation(reservation)
    }

    pub fn register_active_account_turn(&self, provider: &str, session_id: &str, account_id: &str) {
        self.session
            .register_active_account_turn(provider, session_id, account_id)
    }

    pub fn unregister_active_account_turn(&self, session_id: &str) {
        self.session.unregister_active_account_turn(session_id)
    }

    pub fn rebind_active_account_turn(
        &self,
        provider: &str,
        session_id: &str,
        turn_id: &str,
        account_id: Option<&str>,
    ) {
        self.session
            .rebind_active_account_turn(provider, session_id, turn_id, account_id)
    }

    pub fn unregister_active_account_turn_if_idle(&self, session_id: &str) {
        self.session
            .unregister_active_account_turn_if_idle(session_id)
    }

    pub fn notify_estop_sweep(&self) {
        self.env.notify_estop_sweep()
    }

    pub fn subscribe_estop_sweep(&self) -> tokio::sync::watch::Receiver<u64> {
        self.env.subscribe_estop_sweep()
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
        self.session
            .park_queued_turn_wake(session_id, turn_id, wake)
    }

    /// Removes and returns the wake parked for queued turn `turn_id` of `session_id`.
    pub fn take_queued_turn_wake(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Option<crate::orchestration::role_wake::TurnWake> {
        self.session.take_queued_turn_wake(session_id, turn_id)
    }

    /// Atomically parks `wake` under `own_turn_id` and returns the wake parked for `picked_turn_id` when a queue pick-up runs a different turn; returns `wake` unchanged when both are the same turn.
    pub fn exchange_queued_turn_wake(
        &self,
        session_id: &str,
        own_turn_id: String,
        wake: Option<crate::orchestration::role_wake::TurnWake>,
        picked_turn_id: &str,
    ) -> Option<crate::orchestration::role_wake::TurnWake> {
        self.session
            .exchange_queued_turn_wake(session_id, own_turn_id, wake, picked_turn_id)
    }

    /// Drops every wake parked for `session_id`, used when its queued turns are interrupted, stopped, halted, or archived.
    pub fn clear_queued_turn_wakes(&self, session_id: &str) {
        self.session.clear_queued_turn_wakes(session_id)
    }

    /// Returns how many wakes are parked for `session_id`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn parked_turn_wake_count(&self, session_id: &str) -> usize {
        self.session
            .queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(session_id)
            .map_or(0, HashMap::len)
    }

    /// Returns the per-room async mutex used to serialize multi-bot chain execution and cancellation.
    pub fn room_lock(&self, room_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.bot.room_lock(room_id)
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
        self.session.set_shutdown_rx(rx)
    }

    pub fn subscribe_shutdown(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.session.subscribe_shutdown()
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

    /// Returns the active progress heartbeat interval, falling back to the 5-second default.
    pub fn progress_heartbeat_interval(&self) -> Duration {
        self.env.progress_heartbeat_interval()
    }

    /// Configures the local loopback `/mcp` endpoint URL served by this host instance.
    pub fn set_local_mcp_endpoint(&self, endpoint: Option<String>) {
        self.session.set_local_mcp_endpoint(endpoint)
    }

    /// Returns the local loopback `/mcp` endpoint URL when this host instance is actively listening.
    pub fn local_mcp_endpoint(&self) -> Option<String> {
        self.session.local_mcp_endpoint()
    }

    pub fn set_sandbox_host(
        &self,
        host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext,
    ) {
        self.env.set_sandbox_host(host)
    }

    pub fn set_sandbox_attach_port(&self, port: u16) {
        self.env.set_sandbox_attach_port(port)
    }

    pub fn sandbox_host(&self) -> crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext {
        self.env.sandbox_host()
    }

    pub fn set_model_discovery(
        &self,
        cache: Option<Arc<crate::model_discovery::ModelDiscoveryCache>>,
    ) {
        if let Ok(mut guard) = self.env.model_discovery.lock() {
            *guard = cache.clone();
        }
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
        attach: Option<Arc<dyn crate::session_extensions::AfAttachNotifier>>,
    ) {
        self.work_tasks.follow_attach(attach.clone());
        self.session.set_af_attach(attach)
    }

    pub fn notify_af_start(&self, cwd: Option<&Path>, host_id: Option<&str>) {
        self.session.notify_af_start(cwd, host_id)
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
        self.env.set_host_mode(handle)
    }

    pub fn current_host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.env.current_host_mode()
    }

    pub fn factory_supervisor(&self) -> Option<Arc<crate::factory::loop_task::FactorySupervisor>> {
        self.factory_supervisor
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn set_power_gate(&self, power_gate: Option<Arc<crate::power_gate::PowerGate>>) {
        self.bot.set_power_gate(power_gate)
    }

    pub fn power_gate(&self) -> Option<Arc<crate::power_gate::PowerGate>> {
        self.bot.power_gate()
    }

    pub fn set_vault(&self, vault: Option<Arc<crate::vault::ServerVault>>) {
        self.env.set_vault(vault)
    }

    pub fn vault(&self) -> Option<Arc<crate::vault::ServerVault>> {
        self.env.vault()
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
        self.env.host_mode()
    }

    pub fn set_lsp_manager(&self, manager: Option<Arc<crate::lsp_manager::LspManager>>) {
        self.env.set_lsp_manager(manager)
    }

    pub fn lsp_manager(&self) -> Option<Arc<crate::lsp_manager::LspManager>> {
        self.env.lsp_manager()
    }
}

impl crate::factory::FactoryHost for Batch3State {
    fn factory_supervisor(&self) -> Option<Arc<crate::factory::loop_task::FactorySupervisor>> {
        Batch3State::factory_supervisor(self)
    }

    fn card_commit_lock(&self, room_id: &str, card_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Batch3State::card_commit_lock(self, room_id, card_id)
    }

    fn session_state(&self) -> &Arc<SessionRuntimeState> {
        &self.session
    }
}

pub struct RouteWorkTaskActions(pub Arc<Batch3State>);

impl crate::orchestration::pm_work::WorkTaskActions for RouteWorkTaskActions {
    fn inbox(&self) -> &'static dyn crate::orchestration::role_wake::SessionInboxHost {
        &sessions_inbox_orch::RouteSessionInbox
    }

    fn deliver_work_message<'a>(
        &'a self,
        db: &'a Arc<DeskDb>,
        realtime: &'a Arc<Batch4State>,
        data_dir: &'a Path,
        session_id: &'a str,
        message: &'a af_desk_db::WorkMessage,
    ) -> crate::orchestration::role_wake::InboxDeliveryFuture<'a> {
        Box::pin(sessions_inbox_orch::deliver_work_message_to_session(
            db, &self.0, realtime, data_dir, session_id, message,
        ))
    }

    fn interrupt_work_session<'a>(
        &'a self,
        db: &'a Arc<DeskDb>,
        realtime: &'a Arc<Batch4State>,
        data_dir: &'a Path,
        session_id: &'a str,
    ) -> crate::orchestration::role_wake::InboxDeliveryFuture<'a> {
        Box::pin(async move {
            let stop = sessions_inbox_orch::interrupt_work_session(
                db, &self.0, realtime, data_dir, session_id,
            )
            .await?;
            let mut reply = json!({ "stopping": stop.is_stopping() });
            stop.describe(&mut reply);
            Ok(reply)
        })
    }

    fn start_waiting_line<'a>(
        &'a self,
        db: &'a Arc<DeskDb>,
        realtime: &'a Arc<Batch4State>,
        data_dir: &'a Path,
        session_id: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(crate::session_runner::drain_next_queued_turn(
            db,
            &self.0.session,
            realtime,
            data_dir,
            session_id,
        ))
    }

    fn wake_pm<'a>(
        &'a self,
        db: &'a Arc<DeskDb>,
        realtime: &'a Arc<Batch4State>,
        data_dir: &'a Path,
        project_id: &'a str,
        session_id: &'a str,
        text: String,
        only_failures: bool,
    ) -> crate::orchestration::role_wake::InboxDeliveryFuture<'a> {
        Box::pin(async move {
            let port = sessions_inbox_orch::EnvRoleWakePort {
                db: Arc::clone(db),
                state: Arc::clone(&self.0.session),
                realtime: Arc::clone(realtime),
                data_dir: data_dir.to_owned(),
            };
            let request = crate::orchestration::role_wake::WakeRequest {
                target: crate::turn_wake::RoleTarget::Pm(project_id.to_string()),
                session_id: Some(session_id.to_string()),
                provenance: crate::turn_wake::WakeProvenance::TaskChange,
                binding_id: None,
                raw_sha256: None,
                shared_turn: false,
                pm_wake_only_failures: only_failures,
                body: json!({ "input": { "text": text } }),
            };
            crate::orchestration::role_wake::wake_role(&port, db, request)
                .await
                .map(|outcome| outcome.delivery)
                .map_err(sessions_inbox_orch::dispatch_error_pair)
        })
    }

    fn send_approved_work_message<'a>(
        &'a self,
        db: &'a Arc<DeskDb>,
        data_dir: &'a Path,
        request: &'a af_desk_db::WorkRequest,
    ) -> crate::orchestration::pm_work::WorkSendFuture<'a> {
        Box::pin(connectors_runtime::send_approved_work_message(
            db, &self.0, data_dir, request,
        ))
    }
}

pub(crate) fn recall_scope_for_request(
    ctx: &Batch3Context<'_>,
) -> crate::approved_recall::RecallScope {
    crate::mobile_project_guard::ingress_session_scope(
        ctx.ingress_mode,
        ctx.actor,
        ctx.bearer_token,
        |tok| ctx.b2.verify_cds_token(tok),
    )
}

pub(crate) fn request_read_scope(
    ctx: &Batch3Context<'_>,
) -> crate::approved_recall::RecallProjectScope {
    crate::mobile_project_guard::read_scope(&recall_scope_for_request(ctx))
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
    pub(crate) fn route_request(&self) -> crate::http_primitives::RouteRequest<'a> {
        crate::http_primitives::RouteRequest {
            db: self.db,
            realtime: self.realtime,
            data_dir: self.data_dir,
            host_state: self.host_state,
            actor: self.actor,
            body: self.body,
            raw_query: self.raw_query,
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
        }
    }

    pub fn as_batch2(&self) -> Batch2RequestContext<'a> {
        Batch2RequestContext {
            db: self.db,
            state: self.b2,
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

    pub fn as_triangulation(&self) -> crate::triangulation::TriangulationContext<'_> {
        crate::triangulation::TriangulationContext {
            request: self.route_request(),
            env: &self.state.env,
        }
    }

    pub(crate) fn as_material_guard(&self) -> crate::project_materials::MaterialGuardContext<'_> {
        crate::project_materials::MaterialGuardContext {
            db: self.db,
            b2: self.b2.as_ref(),
            data_dir: self.data_dir,
            actor: self.actor,
            bearer_token: self.bearer_token,
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
        }
    }

    pub(crate) async fn chat_models(&self, accounts: &[Value]) -> Response<Full<Bytes>> {
        let mut models = self
            .model_discovery
            .subscription_models(self.data_dir, accounts, None)
            .await;
        models.extend(allowed_custom_models(
            self.data_dir,
            accounts,
            &models,
            None,
        ));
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
        crate::session_runner::validate_default_turn_effort_with_cache(
            self.model_discovery,
            body,
            provider_id,
            model_id,
        )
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
        let raw_service_tier = request
            .get("serviceTier")
            .or_else(|| request.get("service_tier"))
            .or_else(|| body.get("serviceTier"))
            .or_else(|| body.get("service_tier"))
            .or_else(|| {
                body.get("input")
                    .and_then(|v| v.get("serviceTier").or_else(|| v.get("service_tier")))
            });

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
            let (matched, is_custom) = if model.eq_ignore_ascii_case("default")
                && expected_provider.is_some()
            {
                let found = provider_options
                    .iter()
                    .find(|option| option.is_default)
                    .cloned()
                    .or_else(|| provider_options.into_iter().next());
                (found, false)
            } else if let Some(found) = provider_options.iter().find(|option| {
                option.model == model || option.model_alias.as_deref() == Some(model)
            }) {
                (Some(found.clone()), false)
            } else {
                let found =
                    allowed_custom_models(self.data_dir, &accounts, &provider_options, Some(model))
                        .into_iter()
                        .next();
                (found, true)
            };
            let Some(selected) = matched else {
                return Err(DbError::InvalidInput {
                    code: "model_unavailable",
                    message: "This subscription model is unavailable".into(),
                });
            };
            if is_custom
                && body.get("visualDecision").is_some()
                && crate::http_primitives::is_owner_approval_actor(self.actor)
            {
                let mode_for_msg = body
                    .get("visualDecision")
                    .and_then(Value::as_str)
                    .and_then(crate::bot_chat_runner::visual_decision::VisualDecisionMode::parse)
                    .unwrap_or(
                        crate::bot_chat_runner::visual_decision::VisualDecisionMode::Horizontal,
                    );
                let excluded =
                    crate::providers::SupportedProvider::from_id(&selected.provider).ok();
                return Err(DbError::InvalidInput {
                    code: "invalid_visual_decision",
                    message: crate::bot_chat_runner::visual_decision::unsupported_model_message_for(
                        Some(self.data_dir),
                        mode_for_msg,
                        excluded,
                    ),
                });
            }
            let agy_class_b_disabled =
                crate::providers::SupportedProvider::from_id(&selected.provider)
                    .is_ok_and(crate::providers::SupportedProvider::effort_gated_by_class_b)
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
            let (service_tier, clear_service_tier) =
                match crate::session_runner::validate_service_tier_against_tiers(
                    raw_service_tier,
                    Some(&selected.service_tiers),
                )? {
                    Some(Some(val)) => (Some(val), false),
                    Some(None) => (None, true),
                    None => (None, false),
                };
            return Ok(Some(ChatTurnModel {
                account_id: (!selected.host_default).then_some(selected.account_id),
                provider: selected.provider,
                model: selected.model,
                effort,
                clear_effort,
                service_tier,
                clear_service_tier,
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
        let (service_tier, clear_service_tier) =
            match crate::session_runner::validate_provider_service_tier_patch(
                self.model_discovery,
                provider_id,
                Some(&sanitized_model),
                raw_service_tier,
            )? {
                Some(Some(val)) => (Some(val), false),
                Some(None) => (None, true),
                None => (None, false),
            };
        Ok(Some(ChatTurnModel {
            account_id: None,
            provider: provider_id.to_string(),
            model: sanitized_model,
            effort,
            clear_effort,
            service_tier,
            clear_service_tier,
            subscription_only: false,
            preserve_account_if_same_provider: true,
        }))
    }

    pub fn parse_json(&self) -> Result<Value, Box<Response<Full<Bytes>>>> {
        parse_json_body_opts(self.body, self.csp_host, self.skip_csp)
    }

    pub fn parse_json_or_empty(&self) -> Result<Value, Box<Response<Full<Bytes>>>> {
        parse_json_body_or_empty_obj_opts(self.body, self.csp_host, self.skip_csp)
    }

    pub fn err(&self, status: StatusCode, code: &str, msg: &str) -> Response<Full<Bytes>> {
        json_error_opts(status, code, msg, self.csp_host, self.skip_csp)
    }
}

fn allowed_custom_models(
    data_dir: &Path,
    accounts: &[Value],
    discovered: &[crate::model_discovery::SubscriptionModel],
    only_model: Option<&str>,
) -> Vec<crate::model_discovery::SubscriptionModel> {
    if discovered.is_empty()
        || only_model.is_some_and(|m| !af_desk_db::settings::is_valid_fallback_model_id(m))
    {
        return Vec::new();
    }
    let Ok(settings) = af_desk_db::settings::try_read_settings_json(data_dir) else {
        return Vec::new();
    };
    let Some(custom_map) = settings
        .pointer("/models/custom")
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let disabled = af_desk_db::settings::disabled_providers_from_settings(&settings);
    let mut seen_profiles: HashSet<(&str, &str)> = HashSet::new();
    let mut out = Vec::new();
    for first in discovered {
        if !seen_profiles.insert((first.provider.as_str(), first.account_id.as_str())) {
            continue;
        }
        let Ok(provider) = crate::providers::SupportedProvider::from_id(&first.provider) else {
            continue;
        };
        let canonical = provider.id();
        if canonical != first.provider
            || crate::capability::Capability::for_direct_api_runtime(canonical).is_some()
            || af_desk_db::settings::is_provider_disabled(canonical, &disabled)
        {
            continue;
        }
        let Some(entries) = custom_map.get(canonical).and_then(Value::as_array) else {
            continue;
        };
        let account_label = match (
            first.host_default,
            accounts
                .iter()
                .find(|a| a["id"].as_str() == Some(first.account_id.as_str())),
        ) {
            (true, None) => provider.descriptor().display_name,
            (false, Some(row))
                if row["authMode"] == "subscription_cli"
                    && row["enabled"] == true
                    && row["archivedAt"].is_null()
                    && row["providerKind"]
                        .as_str()
                        .and_then(|p| crate::providers::SupportedProvider::from_id(p).ok())
                        == Some(provider) =>
            {
                row["label"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(provider.descriptor().display_name)
            }
            _ => continue,
        };
        let mut input = crate::policy_shadow::build_model_resolution_input(
            &settings,
            canonical,
            None,
            (!first.host_default).then_some(first.account_id.as_str()),
            true,
            Vec::new(),
        );
        if input.allowlist.is_empty() {
            continue;
        }
        let mut seen_models: HashSet<&str> = HashSet::new();
        for entry in entries {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(model_id) = obj.get("id").and_then(Value::as_str).map(str::trim) else {
                continue;
            };
            if only_model.is_some_and(|wanted| wanted != model_id)
                || !af_desk_db::settings::is_valid_fallback_model_id(model_id)
                || !seen_models.insert(model_id)
                || discovered.iter().any(|opt| {
                    opt.provider == first.provider
                        && opt.account_id == first.account_id
                        && (opt.model == model_id || opt.model_alias.as_deref() == Some(model_id))
                })
            {
                continue;
            }
            let Some(requested) = crate::policy_shadow::normalize_requested_model(Some(model_id))
            else {
                continue;
            };
            input.requested_model = Some(requested);
            if af_protocol::policy::resolve_model(&input).is_err() {
                continue;
            }
            let display = obj
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(model_id);
            out.push(crate::model_discovery::SubscriptionModel {
                host_default: first.host_default,
                model_alias: None,
                is_default: false,
                account_id: first.account_id.clone(),
                provider: canonical.to_string(),
                provider_label: first.provider_label.clone(),
                model: model_id.to_string(),
                label: format!("{account_label} · {display}"),
                efforts: Vec::new(),
                default_effort: None,
                service_tiers: Vec::new(),
                supports_boxing: false,
                supports_horizontal: false,
            });
            if only_model.is_some() {
                break;
            }
        }
    }
    out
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

#[cfg(test)]
pub(crate) use crate::session_runner::validate_provider_effort_patch_with_options;
pub(crate) use crate::session_runner::{
    EffortValidationPolicy, parse_turn_effort_patch, reject_agy_suffixed_model_with_effort,
    validate_provider_effort_patch,
};

#[cfg(any(test, feature = "test-support"))]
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
    Box::pin(try_handle_batch3_with_headers_inner(
        method,
        decoded_path,
        headers,
        ctx,
    ))
    .await
}

async fn try_handle_batch3_with_headers_inner(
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
    if *method == Method::POST && decoded_path == crate::personal_connections::imap::LINK {
        return Some(crate::personal_connections::imap::link_connector(ctx).await);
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
        return crate::approved_recall::handle_recall_memories(
            method,
            trimmed,
            &ctx.route_request(),
            &|| recall_scope_for_request(ctx),
        )
        .await;
    }
    if crate::routes_personal_assist::is_personal_assist_path(trimmed) {
        if let Some(response) = crate::personal_access::handle(method, trimmed, ctx) {
            return Some(response);
        }
        return crate::routes_personal_assist::handle_batch3(method, trimmed, ctx).await;
    }
    if trimmed == "/schedules/calendar" {
        return crate::schedule::handle_calendar_route(method, &ctx.route_request(), &|| {
            request_read_scope(ctx)
        })
        .await;
    }
    if trimmed == "/session-schedules" {
        return session_schedule_routes::handle_all_schedules_route(method, ctx).await;
    }
    if trimmed == "/schedules/preview" {
        return crate::schedule::handle_preview_schedule_route(method, &ctx.route_request());
    }
    if trimmed == "/schedules/parse" {
        return crate::schedule::handle_parse_schedule_route(method, &ctx.route_request()).await;
    }
    if (trimmed == "/tool-approvals"
        || trimmed.starts_with("/tool-approvals/")
        || (trimmed.starts_with("/sessions/") && trimmed.contains("/tool-approvals")))
        && let Some(resp) = crate::tool_approvals::handle_route(
            method,
            trimmed,
            &ctx.route_request(),
            &ctx.state.session.tool_approvals,
            &|| request_read_scope(ctx),
        )
        .await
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
    if ((trimmed.starts_with("/sessions/") && trimmed.ends_with("/live-surfaces"))
        || trimmed.starts_with("/live-surfaces/"))
        && let Some(resp) = live_surface::handle(method, trimmed, headers, ctx).await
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
    if let Some(resp) = crate::external_paired_bot::try_handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if (trimmed == "/bots/knowledge-folders" || trimmed.starts_with("/bots/knowledge-folders/"))
        && let Some(resp) = crate::bot_knowledge_folder::handle_registry_route(
            method,
            trimmed.strip_prefix("/bots").unwrap_or(trimmed),
            ctx,
        )
        .await
    {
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
    if trimmed == "/connections/capabilities" {
        return Some(connections_capabilities::handle(method, ctx).await);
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
            .session
            .logging_out_accounts
            .lock()
            .unwrap()
            .insert("acc-a".to_string());
        assert_eq!(
            state.try_reserve_active_account_turn("claude", "s1", "acc-a", false),
            Err(super::AccountTurnReserveError::LogoutInProgress)
        );
        state
            .session
            .logging_out_accounts
            .lock()
            .unwrap()
            .remove("acc-a");
        assert!(
            state
                .try_reserve_active_account_turn("claude", "s1", "acc-a", false)
                .is_ok()
        );
    }
}
