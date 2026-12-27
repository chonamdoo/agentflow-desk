use std::collections::BTreeMap;
use std::fmt;

use desk_protocol::{
    Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason, DeskClient, HostMode,
};
use serde::{Deserialize, Serialize};

pub use crate::backend::ConnectionMode;
use crate::cloud_targets::LOCAL_TARGET_ID;
pub use crate::remote_attach::ManagedSshTunnel;

pub type HostModeSnapshot = HostMode;

pub const REMOTE_DISCONNECT_EXIT_CODE: i32 = 75;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum HostId {
    Local,
    Remote(String),
}

impl HostId {
    pub fn local() -> Self {
        Self::Local
    }

    pub fn remote(id: impl AsRef<str>) -> Option<Self> {
        let trimmed = id.as_ref().trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(Self::Remote(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Local => LOCAL_TARGET_ID,
            Self::Remote(id) => id.as_str(),
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }
}

impl fmt::Display for HostId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local => f.write_str(LOCAL_TARGET_ID),
            Self::Remote(id) => write!(f, "remote:{id}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPoolEntrySnapshot {
    pub host_id: HostId,
    pub status: HostConnectionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_mode: Option<ConnectionMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_mode: Option<HostModeSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostCapabilityAction {
    InteractiveSession,
    ManagedCodingWorker,
    MobileQa,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ActionEligibility {
    Allowed,
    Unavailable {
        reason_code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostDispatchError {
    HostDisconnected {
        host_id: HostId,
        exit_code: Option<i32>,
        reason: String,
    },
    HostCapabilityUnavailable {
        host_id: HostId,
        action: HostCapabilityAction,
        reason_code: String,
        message: String,
    },
}

impl fmt::Display for HostDispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HostDisconnected {
                host_id,
                exit_code,
                reason,
            } => match exit_code {
                Some(code) => write!(
                    f,
                    "host '{host_id}' is disconnected (exit {code}): {reason}"
                ),
                None => write!(f, "host '{host_id}' is disconnected: {reason}"),
            },
            Self::HostCapabilityUnavailable {
                host_id,
                action,
                reason_code,
                message,
            } => write!(
                f,
                "action {action:?} is unavailable on host '{host_id}' ({reason_code}): {message}"
            ),
        }
    }
}

impl std::error::Error for HostDispatchError {}

struct PoolEntry {
    status: HostConnectionStatus,
    client: Option<DeskClient>,
    connection_mode: Option<ConnectionMode>,
    capabilities: Option<Capabilities>,
    host_mode: Option<HostModeSnapshot>,
    tunnel: Option<ManagedSshTunnel>,
}

impl PoolEntry {
    fn has_revoked_tunnel(&self) -> bool {
        self.tunnel
            .as_ref()
            .is_some_and(|tunnel| tunnel.gate().is_revoked())
    }

    fn is_live_connected(&self) -> bool {
        self.status == HostConnectionStatus::Connected
            && self.client.is_some()
            && !self.has_revoked_tunnel()
    }
}

#[derive(Default)]
pub struct MultiHostPool {
    entries: BTreeMap<HostId, PoolEntry>,
}

impl MultiHostPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_connecting(&mut self, host_id: HostId) -> Option<ManagedSshTunnel> {
        if let Some(entry) = self.entries.get_mut(&host_id) {
            entry.status = HostConnectionStatus::Connecting;
            entry.client = None;
            return entry.tunnel.take();
        }
        self.entries.insert(
            host_id,
            PoolEntry {
                status: HostConnectionStatus::Connecting,
                client: None,
                connection_mode: None,
                capabilities: None,
                host_mode: None,
                tunnel: None,
            },
        );
        None
    }

    pub fn register_connected(
        &mut self,
        host_id: HostId,
        client: DeskClient,
        mode: ConnectionMode,
        capabilities: Option<Capabilities>,
        host_mode: Option<HostModeSnapshot>,
        tunnel: Option<ManagedSshTunnel>,
    ) -> Option<ManagedSshTunnel> {
        let prev = self.entries.remove(&host_id);
        let entry = PoolEntry {
            status: HostConnectionStatus::Connected,
            client: Some(client),
            connection_mode: Some(mode),
            capabilities,
            host_mode,
            tunnel,
        };
        self.entries.insert(host_id, entry);
        prev.and_then(|existing| existing.tunnel)
    }

    pub fn update_host_capabilities(
        &mut self,
        host_id: &HostId,
        capabilities: Option<Capabilities>,
    ) {
        if let Some(entry) = self.entries.get_mut(host_id) {
            entry.capabilities = capabilities;
        }
    }

    pub fn update_host_mode(&mut self, host_id: &HostId, host_mode: HostModeSnapshot) {
        if let Some(entry) = self.entries.get_mut(host_id) {
            entry.host_mode = Some(host_mode);
        }
    }

    pub fn mark_disconnected(
        &mut self,
        host_id: &HostId,
        reason: Option<String>,
    ) -> Option<ManagedSshTunnel> {
        let next_status = disconnect_status(reason);
        if let Some(entry) = self.entries.get_mut(host_id) {
            if let Some(prev_client) = entry.client.take() {
                prev_client.clear_ws_connection_id();
            }
            entry.status = next_status;
            return entry.tunnel.take();
        }
        self.entries.insert(
            host_id.clone(),
            PoolEntry {
                status: next_status,
                client: None,
                connection_mode: None,
                capabilities: None,
                host_mode: None,
                tunnel: None,
            },
        );
        None
    }

    pub fn disconnect_all_remote(&mut self, reason: Option<String>) -> Vec<ManagedSshTunnel> {
        let mut tunnels = Vec::new();
        let remote_ids: Vec<HostId> = self
            .entries
            .keys()
            .filter(|id| !id.is_local())
            .cloned()
            .collect();
        for id in remote_ids {
            if let Some(tunnel) = self.mark_disconnected(&id, reason.clone()) {
                tunnels.push(tunnel);
            }
        }
        tunnels
    }

    pub fn reap_revoked_remote_tunnels(&mut self, reason: Option<String>) -> Vec<ManagedSshTunnel> {
        let mut tunnels = Vec::new();
        let revoked_ids: Vec<HostId> = self
            .entries
            .iter()
            .filter(|(id, entry)| !id.is_local() && entry.has_revoked_tunnel())
            .map(|(id, _)| id.clone())
            .collect();
        for id in revoked_ids {
            if let Some(tunnel) = self.mark_disconnected(&id, reason.clone()) {
                tunnels.push(tunnel);
            }
        }
        tunnels
    }

    pub fn has_live_remote_tunnel_for(&self, host_id: &HostId) -> bool {
        if host_id.is_local() {
            return false;
        }
        self.entries.get(host_id).is_some_and(|entry| {
            entry.status == HostConnectionStatus::Connected
                && entry
                    .tunnel
                    .as_ref()
                    .is_some_and(|tunnel| !tunnel.gate().is_revoked())
        })
    }

    pub fn resolve_client_for_host(
        &self,
        host_id: &HostId,
    ) -> Result<DeskClient, HostDispatchError> {
        if let Some(entry) = self.entries.get(host_id)
            && entry.is_live_connected()
            && let Some(client) = entry.client.as_ref()
        {
            return Ok(client.clone());
        }
        let reason = match self.entries.get(host_id) {
            Some(entry) if entry.has_revoked_tunnel() => {
                format!("host '{host_id}' SSH tunnel exited")
            }
            Some(entry) => match &entry.status {
                HostConnectionStatus::Failed(msg) => msg.clone(),
                HostConnectionStatus::Connecting => format!("host '{host_id}' is connecting"),
                HostConnectionStatus::Disconnected => format!("host '{host_id}' is disconnected"),
                HostConnectionStatus::Connected => {
                    format!("host '{host_id}' has no active client")
                }
            },
            None => format!("host '{host_id}' is not registered"),
        };
        Err(HostDispatchError::HostDisconnected {
            host_id: host_id.clone(),
            exit_code: (!host_id.is_local()).then_some(REMOTE_DISCONNECT_EXIT_CODE),
            reason,
        })
    }

    pub fn check_action(
        &self,
        host_id: &HostId,
        action: HostCapabilityAction,
    ) -> ActionEligibility {
        let Some(entry) = self.entries.get(host_id) else {
            return ActionEligibility::Unavailable {
                reason_code: "host_disconnected".to_string(),
                message: format!("host '{host_id}' is not connected"),
            };
        };
        if !entry.is_live_connected() {
            return ActionEligibility::Unavailable {
                reason_code: "host_disconnected".to_string(),
                message: format!("host '{host_id}' is not connected"),
            };
        }
        match entry.host_mode {
            Some(HostMode::Normal) => {}
            Some(HostMode::BootHold) => {
                return ActionEligibility::Unavailable {
                    reason_code: "host_boot_hold".to_string(),
                    message: format!("host '{host_id}' is in boot hold mode"),
                };
            }
            Some(HostMode::Quarantine) => {
                return ActionEligibility::Unavailable {
                    reason_code: "host_quarantine".to_string(),
                    message: format!("host '{host_id}' is in quarantine mode"),
                };
            }
            Some(HostMode::Adopting) => {
                return ActionEligibility::Unavailable {
                    reason_code: "host_adopting".to_string(),
                    message: format!("host '{host_id}' is adopting state"),
                };
            }
            None => {
                return ActionEligibility::Unavailable {
                    reason_code: "host_mode_unknown".to_string(),
                    message: format!("host '{host_id}' mode has not been confirmed"),
                };
            }
        }

        match action {
            HostCapabilityAction::InteractiveSession => ActionEligibility::Allowed,
            HostCapabilityAction::ManagedCodingWorker => {
                evaluate_managed_coding_worker(host_id, entry.capabilities.as_ref())
            }
            HostCapabilityAction::MobileQa => {
                evaluate_mobile_qa(host_id, entry.capabilities.as_ref())
            }
        }
    }

    pub fn prepare_dispatch(
        &self,
        host_id: &HostId,
        action: HostCapabilityAction,
    ) -> Result<DeskClient, HostDispatchError> {
        let client = self.resolve_client_for_host(host_id)?;
        if let ActionEligibility::Unavailable {
            reason_code,
            message,
        } = self.check_action(host_id, action)
        {
            return Err(HostDispatchError::HostCapabilityUnavailable {
                host_id: host_id.clone(),
                action,
                reason_code,
                message,
            });
        }
        Ok(client)
    }

    pub fn snapshot_hosts(&self) -> Vec<HostPoolEntrySnapshot> {
        self.entries
            .iter()
            .map(|(host_id, entry)| HostPoolEntrySnapshot {
                host_id: host_id.clone(),
                status: entry.status.clone(),
                connection_mode: entry.connection_mode.clone(),
                capabilities: entry.capabilities.clone(),
                host_mode: entry.host_mode,
            })
            .collect()
    }

    pub fn drain_all_tunnels(&mut self) -> Vec<ManagedSshTunnel> {
        let mut tunnels = Vec::new();
        for (id, entry) in &mut self.entries {
            if !id.is_local() {
                if let Some(prev_client) = entry.client.take() {
                    prev_client.clear_ws_connection_id();
                }
                entry.status = HostConnectionStatus::Disconnected;
            }
            if let Some(tunnel) = entry.tunnel.take() {
                tunnels.push(tunnel);
            }
        }
        tunnels
    }
}

fn disconnect_status(reason: Option<String>) -> HostConnectionStatus {
    match reason
        .as_deref()
        .map(str::trim)
        .filter(|msg| !msg.is_empty())
    {
        Some(msg) => HostConnectionStatus::Failed(msg.to_string()),
        None => HostConnectionStatus::Disconnected,
    }
}

fn evaluate_managed_coding_worker(
    host_id: &HostId,
    capabilities: Option<&Capabilities>,
) -> ActionEligibility {
    let Some(caps) = capabilities else {
        return ActionEligibility::Unavailable {
            reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
            message: format!("host '{host_id}' has not reported capabilities yet"),
        };
    };
    if let Some(state) = caps.items.get(CapabilityId::HostManagedCodingWorker.id()) {
        return capability_state_to_eligibility(host_id, "managed coding worker", *state);
    }
    if let Some(os) = caps.os.as_deref()
        && !os.eq_ignore_ascii_case("linux")
    {
        return ActionEligibility::Unavailable {
            reason_code: CapabilityUnavailableReason::UnsupportedPlatform
                .as_str()
                .to_string(),
            message: format!("host '{host_id}' ({os}) does not support managed coding workers"),
        };
    }
    ActionEligibility::Unavailable {
        reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
        message: format!("host '{host_id}' does not report managed coding worker support"),
    }
}

fn evaluate_mobile_qa(host_id: &HostId, capabilities: Option<&Capabilities>) -> ActionEligibility {
    let Some(caps) = capabilities else {
        return ActionEligibility::Unavailable {
            reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
            message: format!("host '{host_id}' has not reported capabilities yet"),
        };
    };
    if let Some(state) = caps.items.get(CapabilityId::HostMobileQa.id()) {
        return capability_state_to_eligibility(host_id, "mobile QA", *state);
    }
    ActionEligibility::Unavailable {
        reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
        message: format!("host '{host_id}' does not report mobile QA support"),
    }
}

fn capability_state_to_eligibility(
    host_id: &HostId,
    label: &str,
    state: CapabilityState,
) -> ActionEligibility {
    match state {
        CapabilityState::Available => ActionEligibility::Allowed,
        CapabilityState::Unavailable { reason } => ActionEligibility::Unavailable {
            reason_code: reason.as_str().to_string(),
            message: format!(
                "{label} is unavailable on host '{host_id}': {}",
                reason.as_str()
            ),
        },
    }
}

#[cfg(test)]
pub(crate) fn capabilities_for_test(
    os: Option<&str>,
    arch: Option<&str>,
    ssh_attach_enabled: Option<bool>,
    items: impl IntoIterator<Item = (CapabilityId, CapabilityState)>,
) -> Capabilities {
    Capabilities {
        schema: desk_protocol::CAPABILITIES_SCHEMA,
        items: items
            .into_iter()
            .map(|(id, state)| (id.id().to_string(), state))
            .collect(),
        os: os.map(ToString::to_string),
        arch: arch.map(ToString::to_string),
        ssh_attach_enabled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::DeskConfig;

    fn dummy_client(port: u16) -> DeskClient {
        DeskClient::new(
            DeskConfig::new(format!("http://127.0.0.1:{port}"), "t".repeat(32)).unwrap(),
        )
        .unwrap()
    }

    fn local_mode() -> ConnectionMode {
        ConnectionMode::Local {
            is_standalone: false,
            identity: None,
        }
    }

    fn remote_mode(dest: &str, port: u16) -> ConnectionMode {
        ConnectionMode::Remote {
            destination: dest.to_string(),
            instance_id: format!("inst-{port}"),
            local_port: port,
        }
    }

    #[test]
    fn host_id_separates_local_from_remote_alias_and_rejects_empty() {
        assert!(HostId::remote("").is_none());
        assert!(HostId::remote("   \t ").is_none());
        let remote_local_alias = HostId::remote(" local ").expect("remote alias named local");
        assert_ne!(remote_local_alias, HostId::local());
        assert!(!remote_local_alias.is_local());
        assert!(HostId::local().is_local());
        assert_eq!(remote_local_alias.as_str(), "local");
        assert_eq!(remote_local_alias.to_string(), "remote:local");

        let mut pool = MultiHostPool::new();
        pool.register_connected(
            HostId::local(),
            dummy_client(4317),
            local_mode(),
            None,
            Some(HostMode::Normal),
            None,
        );
        pool.register_connected(
            remote_local_alias.clone(),
            dummy_client(4327),
            remote_mode("local", 4327),
            None,
            Some(HostMode::Normal),
            None,
        );
        assert_eq!(pool.snapshot_hosts().len(), 2);
        pool.mark_disconnected(&remote_local_alias, Some("ssh down".to_string()));
        assert!(pool.resolve_client_for_host(&HostId::local()).is_ok());
        assert!(matches!(
            pool.resolve_client_for_host(&remote_local_alias),
            Err(HostDispatchError::HostDisconnected {
                exit_code: Some(REMOTE_DISCONNECT_EXIT_CODE),
                ..
            })
        ));
    }

    #[test]
    fn disconnected_or_connecting_remote_fails_closed_with_exit_75_without_local_fallback() {
        let mut pool = MultiHostPool::new();
        let local_id = HostId::local();
        let remote_id = HostId::remote("afdesk@100.64.10.2").unwrap();

        pool.register_connected(
            local_id.clone(),
            dummy_client(4317),
            local_mode(),
            None,
            Some(HostMode::Normal),
            None,
        );
        pool.mark_connecting(remote_id.clone());
        assert!(matches!(
            pool.prepare_dispatch(&remote_id, HostCapabilityAction::InteractiveSession),
            Err(HostDispatchError::HostDisconnected {
                host_id,
                exit_code: Some(REMOTE_DISCONNECT_EXIT_CODE),
                ..
            }) if host_id == remote_id
        ));

        pool.register_connected(
            remote_id.clone(),
            dummy_client(4327),
            remote_mode("afdesk@100.64.10.2", 4327),
            None,
            Some(HostMode::Normal),
            None,
        );
        assert!(pool.resolve_client_for_host(&remote_id).is_ok());

        pool.mark_disconnected(&remote_id, Some("ssh tunnel exited (75)".to_string()));
        let err = pool
            .prepare_dispatch(&remote_id, HostCapabilityAction::InteractiveSession)
            .expect_err("disconnected remote host must never fall back to local");
        assert!(matches!(
            err,
            HostDispatchError::HostDisconnected {
                host_id,
                exit_code: Some(REMOTE_DISCONNECT_EXIT_CODE),
                reason,
            } if host_id == remote_id && reason.contains("75")
        ));
        assert!(pool.resolve_client_for_host(&local_id).is_ok());
    }

    #[test]
    fn protected_and_unknown_host_modes_fail_closed_and_capabilities_gate_actions() {
        let mut pool = MultiHostPool::new();
        let linux_host = HostId::remote("afdesk@100.64.10.3").unwrap();
        let mac_host = HostId::remote("mac@100.64.10.4").unwrap();

        let linux_caps = capabilities_for_test(
            Some("linux"),
            Some("x86_64"),
            Some(true),
            [
                (
                    CapabilityId::HostManagedCodingWorker,
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::HostMobileQa,
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::UnsupportedPlatform,
                    },
                ),
            ],
        );
        let mac_caps = capabilities_for_test(
            Some("macos"),
            Some("aarch64"),
            Some(true),
            [
                (
                    CapabilityId::HostManagedCodingWorker,
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::UnsupportedPlatform,
                    },
                ),
                (CapabilityId::HostMobileQa, CapabilityState::Available),
            ],
        );

        pool.register_connected(
            linux_host.clone(),
            dummy_client(4328),
            remote_mode("afdesk@100.64.10.3", 4328),
            Some(linux_caps),
            None,
            None,
        );
        assert!(matches!(
            pool.check_action(&linux_host, HostCapabilityAction::InteractiveSession),
            ActionEligibility::Unavailable { reason_code, .. } if reason_code == "host_mode_unknown"
        ));

        for (mode, expected) in [
            (HostMode::BootHold, "host_boot_hold"),
            (HostMode::Quarantine, "host_quarantine"),
            (HostMode::Adopting, "host_adopting"),
        ] {
            pool.update_host_mode(&linux_host, mode);
            assert!(matches!(
                pool.check_action(&linux_host, HostCapabilityAction::InteractiveSession),
                ActionEligibility::Unavailable { reason_code, .. } if reason_code == expected
            ));
            assert!(matches!(
                pool.prepare_dispatch(&linux_host, HostCapabilityAction::ManagedCodingWorker),
                Err(HostDispatchError::HostCapabilityUnavailable { reason_code, .. })
                    if reason_code == expected
            ));
        }

        pool.update_host_mode(&linux_host, HostMode::Normal);
        assert_eq!(
            pool.check_action(&linux_host, HostCapabilityAction::InteractiveSession),
            ActionEligibility::Allowed
        );
        assert_eq!(
            pool.check_action(&linux_host, HostCapabilityAction::ManagedCodingWorker),
            ActionEligibility::Allowed
        );
        assert!(matches!(
            pool.check_action(&linux_host, HostCapabilityAction::MobileQa),
            ActionEligibility::Unavailable { reason_code, .. }
                if reason_code == "unsupported_platform"
        ));

        pool.register_connected(
            mac_host.clone(),
            dummy_client(4329),
            remote_mode("mac@100.64.10.4", 4329),
            Some(mac_caps),
            Some(HostMode::Normal),
            None,
        );
        assert_eq!(
            pool.check_action(&mac_host, HostCapabilityAction::MobileQa),
            ActionEligibility::Allowed
        );
        assert!(matches!(
            pool.check_action(&mac_host, HostCapabilityAction::ManagedCodingWorker),
            ActionEligibility::Unavailable { reason_code, .. }
                if reason_code == "unsupported_platform"
        ));

        pool.update_host_capabilities(&linux_host, None);
        assert!(matches!(
            pool.check_action(&linux_host, HostCapabilityAction::ManagedCodingWorker),
            ActionEligibility::Unavailable { reason_code, .. } if reason_code == "not_built"
        ));

        pool.register_connected(
            HostId::local(),
            dummy_client(4317),
            local_mode(),
            None,
            None,
            None,
        );
        assert!(matches!(
            pool.check_action(&HostId::local(), HostCapabilityAction::InteractiveSession),
            ActionEligibility::Unavailable { reason_code, .. }
                if reason_code == "host_mode_unknown"
        ));
    }
}
