use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use crate::cli_output::MIN_PROGRESS_HEARTBEAT_INTERVAL;

pub(crate) const DEFAULT_PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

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

pub struct ActiveRoomRunHandle {
    pub run_id: String,
    pub cancel_tx: tokio::sync::oneshot::Sender<()>,
    pub activity_rx: tokio::sync::watch::Receiver<u64>,
}

pub type ActiveBotTurnMap = HashMap<String, Vec<(u64, tokio::sync::oneshot::Sender<()>)>>;

#[derive(Default)]
pub struct ExecEnvState {
    pub test_provider_bin: Mutex<Option<PathBuf>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_provider_exec_env: Mutex<Option<crate::providers::drivers::TestProviderExecEnv>>,
    pub progress_heartbeat_interval: Mutex<Option<Duration>>,
    pub sandbox_host: Mutex<crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext>,
    pub host_mode: Mutex<Option<crate::routes_wave0::HostModeHandle>>,
    pub vault: Mutex<Option<Arc<crate::vault::ServerVault>>>,
    pub estop_sweep: EstopSweepSignal,
    pub provider_update: Arc<crate::provider_update::ProviderUpdateManager>,
    pub lsp_manager: Mutex<Option<Arc<crate::lsp_manager::LspManager>>>,
}

impl ExecEnvState {
    pub fn notify_estop_sweep(&self) {
        self.estop_sweep.notify();
    }

    pub fn subscribe_estop_sweep(&self) -> tokio::sync::watch::Receiver<u64> {
        self.estop_sweep.subscribe()
    }

    pub fn progress_heartbeat_interval(&self) -> Duration {
        self.progress_heartbeat_interval
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .unwrap_or(DEFAULT_PROGRESS_HEARTBEAT_INTERVAL)
            .max(MIN_PROGRESS_HEARTBEAT_INTERVAL)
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

    pub fn host_mode(&self) -> crate::config::HostMode {
        self.host_mode
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map_or(crate::config::HostMode::Normal, |handle| {
                handle.current_mode()
            })
    }

    pub fn set_vault(&self, vault: Option<Arc<crate::vault::ServerVault>>) {
        if let Ok(mut guard) = self.vault.lock() {
            *guard = vault;
        }
    }

    pub fn vault(&self) -> Option<Arc<crate::vault::ServerVault>> {
        self.vault.lock().ok().and_then(|guard| guard.clone())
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

pub trait RoomDeviceRoster: Send + Sync {
    fn has_room_mobile_sender(&self, valid: &dyn Fn(&str) -> bool) -> bool;
}

struct NoRoomDevices;

impl RoomDeviceRoster for NoRoomDevices {
    fn has_room_mobile_sender(&self, _valid: &dyn Fn(&str) -> bool) -> bool {
        false
    }
}

pub struct BotRuntimeState {
    pub env: Arc<ExecEnvState>,
    pub active_room_runs: Mutex<HashMap<String, ActiveRoomRunHandle>>,
    pub active_bot_turns: Mutex<ActiveBotTurnMap>,
    pub(crate) room_devices: Weak<dyn RoomDeviceRoster>,
    pub(crate) room_attach: OnceLock<Weak<crate::ssh_attach::SshAttachManager>>,
    pub room_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub power_gate: Mutex<Option<Arc<crate::power_gate::PowerGate>>>,
    pub active_routine_run_ids: Mutex<HashSet<String>>,
    pub workflow_notify: Arc<tokio::sync::Notify>,
    pub webhook_wake_notify: Arc<tokio::sync::Notify>,
    pub(crate) direct_api: Arc<crate::direct_api::DirectApiRuntimeState>,
}

impl BotRuntimeState {
    pub fn cancel_all_active_room_runs(&self) -> usize {
        let handles: Vec<ActiveRoomRunHandle> = {
            let mut guard = self
                .active_room_runs
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.drain().map(|(_, handle)| handle).collect()
        };
        let count = handles.len();
        for handle in handles {
            let _ = handle.cancel_tx.send(());
        }
        count
    }

    pub(crate) fn new(env: Arc<ExecEnvState>) -> Self {
        let room_devices: Weak<dyn RoomDeviceRoster> = Weak::<NoRoomDevices>::new();
        Self {
            env,
            active_room_runs: Mutex::default(),
            active_bot_turns: Mutex::default(),
            room_devices,
            room_attach: OnceLock::new(),
            room_locks: Mutex::default(),
            power_gate: Mutex::default(),
            active_routine_run_ids: Mutex::default(),
            workflow_notify: Arc::default(),
            webhook_wake_notify: Arc::default(),
            direct_api: Arc::default(),
        }
    }

    pub fn current_host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.env.current_host_mode()
    }

    pub fn progress_heartbeat_interval(&self) -> Duration {
        self.env.progress_heartbeat_interval()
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

    pub fn set_power_gate(&self, power_gate: Option<Arc<crate::power_gate::PowerGate>>) {
        if let Ok(mut guard) = self.power_gate.lock() {
            *guard = power_gate;
        }
    }

    pub fn power_gate(&self) -> Option<Arc<crate::power_gate::PowerGate>> {
        self.power_gate.lock().ok().and_then(|guard| guard.clone())
    }
}

pub(crate) fn current_room_owner(state: &BotRuntimeState, room: &str, principal: &str) -> bool {
    let matches = |actor: &str, session: Option<&str>| {
        serde_json::to_vec(&("room-send-v1", actor, session, room))
            .is_ok_and(|b| af_desk_db::write::sha256_lower_hex(&b) == principal)
    };
    matches("desktop_owner:local-human", None)
        || state
            .room_devices
            .upgrade()
            .is_some_and(|b2| b2.has_room_mobile_sender(&|id| matches("mobile:standard", Some(id))))
        || state
            .room_attach
            .get()
            .and_then(|weak| weak.upgrade())
            .is_some_and(|manager| {
                manager.list_active_device_records(None).iter().any(|d| {
                    d["id"]
                        .as_str()
                        .is_some_and(|id| matches(&format!("ssh_attach:{id}"), None))
                })
            })
}
