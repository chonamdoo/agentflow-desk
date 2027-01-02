use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::DeskDb;

use crate::runtime_state::{ActiveTurnHandle, BotRuntimeState, ExecEnvState};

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

pub trait ReportServerStarter: Send + Sync {
    fn start_report_server(
        self: Arc<Self>,
        db: Arc<DeskDb>,
        token: String,
        scope: crate::work_items::SessionMcpScope,
    ) -> crate::work_items::ReportServerFuture;
}

pub type WorkTasksViewFuture<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<Option<(String, serde_json::Value)>, af_desk_db::DbError>,
            > + Send
            + 'a,
    >,
>;

pub type WorkDigestFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>> + Send + 'a>>;

pub type SideChatDeliverFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<serde_json::Value, (String, String)>> + Send + 'a>,
>;

pub type SideChatParentDeliverer = for<'a> fn(
    &'a Arc<DeskDb>,
    &'a Arc<SessionRuntimeState>,
    &'a Arc<crate::event_hub::Batch4State>,
    &'a Path,
    &'a str,
    &'a str,
    Option<&'a str>,
) -> SideChatDeliverFuture<'a>;

pub trait WorkTasksHost: Send + Sync {
    fn nudge(&self);
    fn load_session_view<'a>(
        &'a self,
        db: &'a Arc<DeskDb>,
        data_dir: &'a Path,
        session_id: &'a str,
        host_hold: bool,
    ) -> WorkTasksViewFuture<'a>;
    fn work_digest<'a>(
        &'a self,
        db: &'a Arc<DeskDb>,
        data_dir: &'a Path,
        session_id: &'a str,
        turn_id: &'a str,
        host_hold: bool,
    ) -> WorkDigestFuture<'a>;
}

#[derive(Clone)]
pub struct TurnSteering {
    pub provenance: crate::policy_shadow::TurnProvenance,
    pub sender: tokio::sync::mpsc::Sender<crate::providers::drivers::Steer>,
}

pub struct SessionRuntimeState {
    pub steering: Mutex<HashMap<String, TurnSteering>>,
    pub env: Arc<ExecEnvState>,
    pub bot: Arc<BotRuntimeState>,
    pub automation_admission: Mutex<()>,
    pub deliveries: Mutex<HashMap<(String, String), crate::turn_control_wire::DeliverySender>>,
    pub in_flight_deliveries: Mutex<HashSet<(String, String)>>,
    pub active_turns: Mutex<HashMap<String, ActiveTurnHandle>>,
    pub(crate) team_turns: Mutex<HashMap<String, HashSet<String>>>,
    pub pm_turn_closers: Mutex<HashMap<String, (String, Arc<std::sync::atomic::AtomicBool>)>>,
    pub session_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub team_record_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub cli_clear_drain_waiters: Mutex<HashSet<String>>,
    pub shutdown_rx: Mutex<Option<tokio::sync::watch::Receiver<bool>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub session_auto_retry_delays: Mutex<Option<Vec<Duration>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub pm_work_busy_interval: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub running_output_interval: Mutex<Option<Duration>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_utility_executor: Mutex<Option<Arc<dyn crate::utility_model::UtilityModelExecutor>>>,
    pub report_mcp_host: Option<Arc<dyn ReportServerStarter>>,
    pub server_token: Option<String>,
    pub pm_turn_starter: std::sync::OnceLock<crate::session_runner::PmTurnStarter>,
    pub side_chat_parent_deliverer: std::sync::OnceLock<SideChatParentDeliverer>,
    pub local_mcp_endpoint: Mutex<Option<String>>,
    pub tool_approvals: Arc<crate::tool_approvals::ToolApprovalBroker>,
    pub secret_requests: Arc<crate::secret_requests::SecretRequestBroker>,
    pub subagent_control: Arc<crate::subagent_control::SubagentControlCoordinator>,
    pub active_account_turns: Arc<Mutex<HashMap<String, HashMap<String, String>>>>,
    pub logging_out_accounts: Arc<Mutex<HashSet<String>>>,
    pub session_switch_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub queued_turn_wakes: Mutex<HashMap<String, HashMap<String, crate::turn_wake::TurnWake>>>,
    pub orchestration: crate::session_extensions::OrchestrationRuntime,
    pub af_attach: Mutex<Option<Arc<dyn crate::session_extensions::AfAttachNotifier>>>,
    pub limit_resume_notify: Arc<tokio::sync::Notify>,
    pub completion_checks: Arc<crate::completion_checks::CompletionCheckRuntime>,
    pub disk_guard: Arc<crate::disk_guard::DiskGuard>,
    pub work_tasks_host: std::sync::OnceLock<Arc<dyn WorkTasksHost>>,
}

impl SessionRuntimeState {
    pub fn new(bot: Arc<BotRuntimeState>) -> Self {
        Self {
            env: Arc::clone(&bot.env),
            bot,
            automation_admission: Mutex::default(),
            deliveries: Mutex::default(),
            in_flight_deliveries: Mutex::default(),
            active_turns: Mutex::default(),
            team_turns: Mutex::default(),
            steering: Mutex::default(),
            pm_turn_closers: Mutex::default(),
            session_locks: Mutex::default(),
            team_record_locks: Mutex::default(),
            cli_clear_drain_waiters: Mutex::default(),
            shutdown_rx: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            session_auto_retry_delays: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            pm_work_busy_interval: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            running_output_interval: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_utility_executor: Mutex::default(),
            report_mcp_host: None,
            server_token: None,
            pm_turn_starter: Default::default(),
            side_chat_parent_deliverer: Default::default(),
            local_mcp_endpoint: Mutex::default(),
            tool_approvals: Arc::default(),
            secret_requests: Arc::default(),
            subagent_control: Arc::default(),
            active_account_turns: Arc::default(),
            logging_out_accounts: Arc::default(),
            session_switch_locks: Mutex::default(),
            queued_turn_wakes: Mutex::default(),
            orchestration: Default::default(),
            af_attach: Mutex::default(),
            limit_resume_notify: Arc::default(),
            completion_checks: Arc::default(),
            disk_guard: Arc::default(),
            work_tasks_host: Default::default(),
        }
    }

    pub fn nudge_work_tasks(&self) {
        if let Some(host) = self.work_tasks_host.get() {
            host.nudge();
        }
    }

    pub fn current_host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.env.current_host_mode()
    }

    pub fn progress_heartbeat_interval(&self) -> Duration {
        self.env.progress_heartbeat_interval()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn pm_work_busy_interval(&self) -> Option<Duration> {
        self.pm_work_busy_interval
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

    pub fn notify_estop_sweep(&self) {
        self.env.notify_estop_sweep();
    }

    pub fn subscribe_estop_sweep(&self) -> tokio::sync::watch::Receiver<u64> {
        self.env.subscribe_estop_sweep()
    }

    pub fn vault(&self) -> Option<Arc<crate::vault::ServerVault>> {
        self.env.vault()
    }

    pub fn lsp_manager(&self) -> Option<Arc<crate::lsp_manager::LspManager>> {
        self.env.lsp_manager()
    }

    pub fn orchestration(&self) -> &crate::session_extensions::OrchestrationRuntime {
        &self.orchestration
    }

    pub fn park_queued_turn_wake(
        &self,
        session_id: &str,
        turn_id: String,
        wake: crate::turn_wake::TurnWake,
    ) {
        self.queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(session_id.to_string())
            .or_default()
            .insert(turn_id, wake);
    }

    pub fn take_queued_turn_wake(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Option<crate::turn_wake::TurnWake> {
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

    pub fn exchange_queued_turn_wake(
        &self,
        session_id: &str,
        own_turn_id: String,
        wake: Option<crate::turn_wake::TurnWake>,
        picked_turn_id: &str,
    ) -> Option<crate::turn_wake::TurnWake> {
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

    pub fn clear_queued_turn_wakes(&self, session_id: &str) {
        self.queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(session_id);
    }

    pub fn set_af_attach(
        &self,
        attach: Option<Arc<dyn crate::session_extensions::AfAttachNotifier>>,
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

    pub fn team_record_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .team_record_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(guard.entry(session_id.to_string()).or_default())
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

    pub fn set_shutdown_rx(&self, rx: Option<tokio::sync::watch::Receiver<bool>>) {
        if let Ok(mut guard) = self.shutdown_rx.lock() {
            *guard = rx;
        }
    }

    pub fn subscribe_shutdown(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.shutdown_rx.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn set_local_mcp_endpoint(&self, endpoint: Option<String>) {
        if let Ok(mut guard) = self.local_mcp_endpoint.lock() {
            *guard = endpoint;
        }
    }

    pub fn register_pm_turn_close_flag(
        &self,
        session_id: &str,
        turn_id: &str,
        flag: Arc<std::sync::atomic::AtomicBool>,
    ) -> bool {
        let active = self
            .active_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if active
            .get(session_id)
            .is_none_or(|handle| handle.turn_id != turn_id)
        {
            drop(active);
            flag.store(true, std::sync::atomic::Ordering::Release);
            return false;
        }
        self.pm_turn_closers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(session_id.to_owned(), (turn_id.to_owned(), flag));
        true
    }

    pub fn take_pm_turn_close_flag(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Option<Arc<std::sync::atomic::AtomicBool>> {
        let mut closers = self
            .pm_turn_closers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if closers
            .get(session_id)
            .is_some_and(|(stored_turn_id, _)| stored_turn_id == turn_id)
        {
            closers.remove(session_id).map(|(_, flag)| flag)
        } else {
            None
        }
    }

    pub fn local_mcp_endpoint(&self) -> Option<String> {
        self.local_mcp_endpoint
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
}
