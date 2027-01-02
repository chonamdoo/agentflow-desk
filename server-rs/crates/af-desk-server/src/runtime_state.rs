use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::cli_output::MIN_PROGRESS_HEARTBEAT_INTERVAL;

pub(crate) const DEFAULT_PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

pub struct ActiveTurnHandle {
    pub turn_id: String,
    pub cancel_tx: tokio::sync::oneshot::Sender<()>,
    pub done_rx: Option<tokio::sync::oneshot::Receiver<()>>,
    pub cli_settled_rx: Option<tokio::sync::oneshot::Receiver<bool>>,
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
    pub isolated_home: Mutex<Option<PathBuf>>,
    #[cfg(any(test, feature = "test-support"))]
    pub test_provider_exec_env: Mutex<Option<crate::providers::drivers::TestProviderExecEnv>>,
    pub progress_heartbeat_interval: Mutex<Option<Duration>>,
    pub sandbox_host: Mutex<crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext>,
    pub host_mode: Mutex<Option<crate::routes_wave0::HostModeHandle>>,
    pub vault: Mutex<Option<Arc<crate::vault::ServerVault>>>,
    pub runtime_secrets: Arc<Mutex<Vec<af_vault::Zeroizing<String>>>>,
    pub estop_sweep: EstopSweepSignal,
    pub provider_update: Arc<crate::provider_update::ProviderUpdateManager>,
    pub lsp_manager: Mutex<Option<Arc<crate::lsp_manager::LspManager>>>,
    pub model_discovery: Mutex<Option<Arc<crate::model_discovery::ModelDiscoveryCache>>>,
    pub limit_resume_policy_lock: Arc<tokio::sync::Mutex<()>>,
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

    pub fn register_runtime_secret(&self, value: &str) {
        let trimmed = value.trim();
        if trimmed.len() < 8 {
            return;
        }
        let mut guard = self
            .runtime_secrets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.len() >= 1024 {
            guard.remove(0);
        }
        if !guard.iter().any(|existing| existing.as_str() == trimmed) {
            guard.push(af_vault::Zeroizing::new(trimmed.to_string()));
        }
    }

    pub fn runtime_secrets_handle(&self) -> Arc<Mutex<Vec<af_vault::Zeroizing<String>>>> {
        Arc::clone(&self.runtime_secrets)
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
