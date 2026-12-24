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
    ) -> crate::work_items::ReportServerFuture;
}

pub struct SessionRuntimeState {
    pub env: Arc<ExecEnvState>,
    pub bot: Arc<BotRuntimeState>,
    pub automation_admission: Mutex<()>,
    pub active_turns: Mutex<HashMap<String, ActiveTurnHandle>>,
    pub session_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub session_limit_retry_epochs: Mutex<HashMap<String, u64>>,
    pub shutdown_rx: Mutex<Option<tokio::sync::watch::Receiver<bool>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub session_auto_retry_delays: Mutex<Option<Vec<Duration>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_utility_executor: Mutex<Option<Arc<dyn crate::utility_model::UtilityModelExecutor>>>,
    pub report_mcp_host: Option<Arc<dyn ReportServerStarter>>,
    pub pm_turn_starter: std::sync::OnceLock<crate::session_runner::PmTurnStarter>,
    pub local_mcp_endpoint: Mutex<Option<String>>,
    pub tool_approvals: Arc<crate::tool_approvals::ToolApprovalBroker>,
    pub subagent_control: Arc<crate::subagent_control::SubagentControlCoordinator>,
    pub active_account_turns: Arc<Mutex<HashMap<String, HashMap<String, String>>>>,
    pub logging_out_accounts: Arc<Mutex<HashSet<String>>>,
    pub session_switch_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub queued_turn_wakes: Mutex<HashMap<String, HashMap<String, crate::turn_wake::TurnWake>>>,
    pub orchestration: crate::session_extensions::OrchestrationRuntime,
    pub af_attach: Mutex<Option<Arc<dyn crate::session_extensions::AfAttachNotifier>>>,
}

impl SessionRuntimeState {
    pub fn new(bot: Arc<BotRuntimeState>) -> Self {
        Self {
            env: Arc::clone(&bot.env),
            bot,
            automation_admission: Mutex::default(),
            active_turns: Mutex::default(),
            session_locks: Mutex::default(),
            session_limit_retry_epochs: Mutex::default(),
            shutdown_rx: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            session_auto_retry_delays: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_utility_executor: Mutex::default(),
            report_mcp_host: None,
            pm_turn_starter: Default::default(),
            local_mcp_endpoint: Mutex::default(),
            tool_approvals: Arc::default(),
            subagent_control: Arc::default(),
            active_account_turns: Arc::default(),
            logging_out_accounts: Arc::default(),
            session_switch_locks: Mutex::default(),
            queued_turn_wakes: Mutex::default(),
            orchestration: Default::default(),
            af_attach: Mutex::default(),
        }
    }

    pub fn current_host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.env.current_host_mode()
    }

    pub fn progress_heartbeat_interval(&self) -> Duration {
        self.env.progress_heartbeat_interval()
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

    pub fn parked_turn_wake_count(&self, session_id: &str) -> usize {
        self.queued_turn_wakes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(session_id)
            .map_or(0, HashMap::len)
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

    pub fn bump_session_limit_retry_epoch(&self, session_id: &str) -> u64 {
        let mut guard = self
            .session_limit_retry_epochs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard.entry(session_id.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    pub fn current_session_limit_retry_epoch(&self, session_id: &str) -> u64 {
        let guard = self
            .session_limit_retry_epochs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(session_id).copied().unwrap_or(0)
    }

    pub fn register_session_limit_retry_epoch(&self, session_id: &str) -> u64 {
        let mut guard = self
            .session_limit_retry_epochs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard.entry(session_id.to_string()).or_insert(0)
    }

    pub fn bump_non_af_limit_retry_epochs(&self, af_bound_ids: &HashSet<String>) {
        let mut guard = self
            .session_limit_retry_epochs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (sid, epoch) in guard.iter_mut() {
            if !af_bound_ids.contains(sid) {
                *epoch = epoch.saturating_add(1);
            }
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

    pub fn local_mcp_endpoint(&self) -> Option<String> {
        self.local_mcp_endpoint
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
}
