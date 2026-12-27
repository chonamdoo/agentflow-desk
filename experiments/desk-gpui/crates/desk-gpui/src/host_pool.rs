use std::collections::{BTreeMap, HashMap};
use std::fmt;

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    DeskClient, HostMode,
};
use serde::{Deserialize, Serialize};

pub use crate::backend::ConnectionMode;
use crate::cloud_targets::LOCAL_TARGET_ID;
pub use crate::remote_attach::ManagedSshTunnel;

pub type HostModeSnapshot = HostMode;

pub const REMOTE_DISCONNECT_EXIT_CODE: i32 = 75;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HostId(String);

impl HostId {
    pub fn local() -> Self {
        Self(LOCAL_TARGET_ID.to_string())
    }

    pub fn new(id: impl AsRef<str>) -> Option<Self> {
        let trimmed = id.as_ref().trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_local(&self) -> bool {
        self.0 == LOCAL_TARGET_ID
    }
}

impl fmt::Display for HostId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobBindingStatus {
    Pending,
    Running,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobHostBinding {
    pub host_id: HostId,
    pub project_id: String,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub status: JobBindingStatus,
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
    JobHostMismatch {
        request_id: String,
        bound_host: HostId,
        requested_host: HostId,
    },
    JobCancelled {
        request_id: String,
    },
    InvalidRequestId,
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
            Self::JobHostMismatch {
                request_id,
                bound_host,
                requested_host,
            } => write!(
                f,
                "request '{request_id}' is bound to host '{bound_host}', not '{requested_host}'"
            ),
            Self::JobCancelled { request_id } => {
                write!(f, "request '{request_id}' has been cancelled")
            }
            Self::InvalidRequestId => f.write_str("request id must not be empty"),
        }
    }
}

impl std::error::Error for HostDispatchError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitJobOutcome {
    Created(JobHostBinding),
    Existing(JobHostBinding),
}

struct PoolEntry {
    status: HostConnectionStatus,
    client: Option<DeskClient>,
    connection_mode: Option<ConnectionMode>,
    capabilities: Option<Capabilities>,
    host_mode: Option<HostModeSnapshot>,
    tunnel: Option<ManagedSshTunnel>,
}

#[derive(Default)]
pub struct MultiHostPool {
    entries: BTreeMap<HostId, PoolEntry>,
    job_bindings: HashMap<String, JobHostBinding>,
}

impl MultiHostPool {
    pub fn new() -> Self {
        Self::default()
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
        let entry = PoolEntry {
            status: HostConnectionStatus::Connected,
            client: Some(client),
            connection_mode: Some(mode),
            capabilities,
            host_mode,
            tunnel,
        };
        self.entries
            .insert(host_id, entry)
            .and_then(|prev| prev.tunnel)
    }

    pub fn update_host_capabilities(&mut self, host_id: &HostId, capabilities: Capabilities) {
        if let Some(entry) = self.entries.get_mut(host_id) {
            entry.capabilities = Some(capabilities);
        }
    }

    pub fn mark_disconnected(
        &mut self,
        host_id: &HostId,
        reason: Option<String>,
    ) -> Option<ManagedSshTunnel> {
        let next_status = match reason
            .as_deref()
            .map(str::trim)
            .filter(|msg| !msg.is_empty())
        {
            Some(msg) => HostConnectionStatus::Failed(msg.to_string()),
            None => HostConnectionStatus::Disconnected,
        };
        if let Some(entry) = self.entries.get_mut(host_id) {
            entry.client = None;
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

    pub fn resolve_client_for_host(
        &self,
        host_id: &HostId,
    ) -> Result<DeskClient, HostDispatchError> {
        if let Some(entry) = self.entries.get(host_id)
            && entry.status == HostConnectionStatus::Connected
            && let Some(client) = entry.client.as_ref()
        {
            return Ok(client.clone());
        }
        let reason = match self.entries.get(host_id) {
            Some(entry) => match &entry.status {
                HostConnectionStatus::Failed(msg) => msg.clone(),
                HostConnectionStatus::Connecting => {
                    format!("host '{host_id}' is connecting")
                }
                HostConnectionStatus::Disconnected => {
                    format!("host '{host_id}' is disconnected")
                }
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
        if entry.status != HostConnectionStatus::Connected || entry.client.is_none() {
            return ActionEligibility::Unavailable {
                reason_code: "host_disconnected".to_string(),
                message: format!("host '{host_id}' is not connected"),
            };
        }
        match entry.host_mode {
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
            Some(HostMode::Normal | HostMode::BootHold) | None => {}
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

    pub fn submit_job_binding(
        &mut self,
        host_id: HostId,
        project_id: impl Into<String>,
        request_id: impl Into<String>,
        action: HostCapabilityAction,
    ) -> Result<SubmitJobOutcome, HostDispatchError> {
        let raw_request_id = request_id.into();
        let trimmed_request_id = raw_request_id.trim();
        if trimmed_request_id.is_empty() {
            return Err(HostDispatchError::InvalidRequestId);
        }
        let normalized_project_id = project_id.into().trim().to_string();

        if let Some(bound) = self.job_bindings.get(trimmed_request_id) {
            if bound.status == JobBindingStatus::Cancelled {
                return Err(HostDispatchError::JobCancelled {
                    request_id: trimmed_request_id.to_string(),
                });
            }
            if bound.host_id != host_id || bound.project_id != normalized_project_id {
                return Err(HostDispatchError::JobHostMismatch {
                    request_id: trimmed_request_id.to_string(),
                    bound_host: bound.host_id.clone(),
                    requested_host: host_id,
                });
            }
            return Ok(SubmitJobOutcome::Existing(bound.clone()));
        }

        let _ = self.resolve_client_for_host(&host_id)?;
        if let ActionEligibility::Unavailable {
            reason_code,
            message,
        } = self.check_action(&host_id, action)
        {
            return Err(HostDispatchError::HostCapabilityUnavailable {
                host_id,
                action,
                reason_code,
                message,
            });
        }

        let binding = JobHostBinding {
            host_id,
            project_id: normalized_project_id,
            request_id: trimmed_request_id.to_string(),
            session_id: None,
            status: JobBindingStatus::Pending,
        };
        self.job_bindings
            .insert(trimmed_request_id.to_string(), binding.clone());
        Ok(SubmitJobOutcome::Created(binding))
    }

    pub fn mark_job_running(
        &mut self,
        request_id: &str,
        session_id: String,
    ) -> Result<(), HostDispatchError> {
        let trimmed = request_id.trim();
        if trimmed.is_empty() {
            return Err(HostDispatchError::InvalidRequestId);
        }
        let Some(binding) = self.job_bindings.get_mut(trimmed) else {
            return Err(HostDispatchError::InvalidRequestId);
        };
        if binding.status == JobBindingStatus::Cancelled {
            return Err(HostDispatchError::JobCancelled {
                request_id: trimmed.to_string(),
            });
        }
        binding.session_id = Some(session_id);
        binding.status = JobBindingStatus::Running;
        Ok(())
    }

    pub fn mark_job_completed(&mut self, request_id: &str) -> Result<(), HostDispatchError> {
        let trimmed = request_id.trim();
        if trimmed.is_empty() {
            return Err(HostDispatchError::InvalidRequestId);
        }
        let Some(binding) = self.job_bindings.get_mut(trimmed) else {
            return Err(HostDispatchError::InvalidRequestId);
        };
        if binding.status == JobBindingStatus::Cancelled {
            return Err(HostDispatchError::JobCancelled {
                request_id: trimmed.to_string(),
            });
        }
        binding.status = JobBindingStatus::Completed;
        Ok(())
    }

    pub fn cancel_job_binding(&mut self, request_id: &str) -> bool {
        let trimmed = request_id.trim();
        let Some(binding) = self.job_bindings.get_mut(trimmed) else {
            return false;
        };
        match binding.status {
            JobBindingStatus::Pending | JobBindingStatus::Running => {
                binding.status = JobBindingStatus::Cancelled;
                true
            }
            JobBindingStatus::Completed | JobBindingStatus::Cancelled => false,
        }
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

    pub fn drain_tunnels(&mut self) -> Vec<ManagedSshTunnel> {
        self.entries
            .values_mut()
            .filter_map(|entry| entry.tunnel.take())
            .collect()
    }
}

fn evaluate_managed_coding_worker(
    host_id: &HostId,
    capabilities: Option<&Capabilities>,
) -> ActionEligibility {
    let Some(caps) = capabilities else {
        return ActionEligibility::Unavailable {
            reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
            message: format!("host '{host_id}' capabilities are not loaded"),
        };
    };
    if caps.schema != CAPABILITIES_SCHEMA {
        return ActionEligibility::Unavailable {
            reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
            message: format!(
                "host '{host_id}' reported unsupported capabilities schema {}",
                caps.schema
            ),
        };
    }
    match caps
        .items
        .get(CapabilityId::HostManagedCodingWorker.id())
        .copied()
    {
        Some(CapabilityState::Available) => ActionEligibility::Allowed,
        Some(CapabilityState::Unavailable { reason }) => ActionEligibility::Unavailable {
            reason_code: reason.as_str().to_string(),
            message: format!(
                "host '{host_id}' does not support managed coding workers ({})",
                reason.as_str()
            ),
        },
        None => {
            let reason = match caps.os.as_deref() {
                Some(os) if !os.eq_ignore_ascii_case("linux") => {
                    CapabilityUnavailableReason::UnsupportedPlatform
                }
                Some(_) => CapabilityUnavailableReason::MissingDependency,
                None => CapabilityUnavailableReason::NotBuilt,
            };
            ActionEligibility::Unavailable {
                reason_code: reason.as_str().to_string(),
                message: format!(
                    "host '{host_id}' does not advertise {} ({})",
                    CapabilityId::HostManagedCodingWorker.id(),
                    reason.as_str()
                ),
            }
        }
    }
}

fn evaluate_mobile_qa(host_id: &HostId, capabilities: Option<&Capabilities>) -> ActionEligibility {
    let Some(caps) = capabilities else {
        return ActionEligibility::Unavailable {
            reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
            message: format!("host '{host_id}' capabilities are not loaded"),
        };
    };
    if caps.schema != CAPABILITIES_SCHEMA {
        return ActionEligibility::Unavailable {
            reason_code: CapabilityUnavailableReason::NotBuilt.as_str().to_string(),
            message: format!(
                "host '{host_id}' reported unsupported capabilities schema {}",
                caps.schema
            ),
        };
    }
    match caps.items.get(CapabilityId::HostMobileQa.id()).copied() {
        Some(CapabilityState::Available) => ActionEligibility::Allowed,
        Some(CapabilityState::Unavailable { reason }) => ActionEligibility::Unavailable {
            reason_code: reason.as_str().to_string(),
            message: format!(
                "host '{host_id}' does not support mobile QA ({})",
                reason.as_str()
            ),
        },
        None => {
            let reason = match caps.os.as_deref() {
                Some(os) if !os.eq_ignore_ascii_case("macos") => {
                    CapabilityUnavailableReason::UnsupportedPlatform
                }
                _ => CapabilityUnavailableReason::NotBuilt,
            };
            ActionEligibility::Unavailable {
                reason_code: reason.as_str().to_string(),
                message: format!(
                    "host '{host_id}' does not advertise {} ({})",
                    CapabilityId::HostMobileQa.id(),
                    reason.as_str()
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::DeskConfig;

    fn dummy_client(port: u16) -> DeskClient {
        let cfg = DeskConfig::new(
            format!("http://127.0.0.1:{port}"),
            "test-token-0123456789abcdef012345",
        )
        .expect("desk config");
        DeskClient::new(cfg).expect("desk client")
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

    fn linux_caps(worker: CapabilityState, mobile_qa: CapabilityState) -> Capabilities {
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::HostManagedCodingWorker.id().to_string(),
                    worker,
                ),
                (CapabilityId::HostMobileQa.id().to_string(), mobile_qa),
            ]),
            os: Some("linux".to_string()),
            arch: Some("x86_64".to_string()),
            ssh_attach_enabled: Some(true),
        }
    }

    fn macos_caps(worker: CapabilityState, mobile_qa: CapabilityState) -> Capabilities {
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::HostManagedCodingWorker.id().to_string(),
                    worker,
                ),
                (CapabilityId::HostMobileQa.id().to_string(), mobile_qa),
            ]),
            os: Some("macos".to_string()),
            arch: Some("aarch64".to_string()),
            ssh_attach_enabled: Some(false),
        }
    }

    #[test]
    fn host_id_trims_and_rejects_empty() {
        assert_eq!(HostId::new(""), None);
        assert_eq!(HostId::new("   \t\n "), None);
        let local = HostId::local();
        assert!(local.is_local());
        assert_eq!(local.as_str(), "local");
        let parsed = HostId::new("  linux-vm-1  ").expect("valid host id");
        assert_eq!(parsed.as_str(), "linux-vm-1");
        assert!(!parsed.is_local());
    }

    #[test]
    fn idempotent_submit_job_host_fixed_and_no_exec_after_cancel() {
        let mut pool = MultiHostPool::new();
        let host_a = HostId::local();
        let host_b = HostId::new("ops@linux-box").expect("remote host id");
        pool.register_connected(
            host_a.clone(),
            dummy_client(4101),
            local_mode(),
            Some(macos_caps(
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::UnsupportedPlatform,
                },
                CapabilityState::Available,
            )),
            Some(HostMode::Normal),
            None,
        );
        pool.register_connected(
            host_b.clone(),
            dummy_client(4102),
            remote_mode("ops@linux-box", 4102),
            Some(linux_caps(
                CapabilityState::Available,
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::UnsupportedPlatform,
                },
            )),
            Some(HostMode::Normal),
            None,
        );

        assert_eq!(
            pool.submit_job_binding(
                host_b.clone(),
                "proj-1",
                "   ",
                HostCapabilityAction::ManagedCodingWorker,
            ),
            Err(HostDispatchError::InvalidRequestId)
        );

        let created = pool
            .submit_job_binding(
                host_b.clone(),
                "proj-1",
                "req-100",
                HostCapabilityAction::ManagedCodingWorker,
            )
            .expect("first submit creates binding");
        let SubmitJobOutcome::Created(binding) = created else {
            panic!("expected Created outcome");
        };
        assert_eq!(binding.host_id, host_b);
        assert_eq!(binding.project_id, "proj-1");
        assert_eq!(binding.status, JobBindingStatus::Pending);

        let duplicate = pool
            .submit_job_binding(
                host_b.clone(),
                "proj-1",
                "req-100",
                HostCapabilityAction::ManagedCodingWorker,
            )
            .expect("duplicate submit is idempotent");
        assert_eq!(duplicate, SubmitJobOutcome::Existing(binding));

        assert_eq!(
            pool.submit_job_binding(
                host_a.clone(),
                "proj-1",
                "req-100",
                HostCapabilityAction::InteractiveSession,
            ),
            Err(HostDispatchError::JobHostMismatch {
                request_id: "req-100".to_string(),
                bound_host: host_b.clone(),
                requested_host: host_a,
            })
        );

        assert_eq!(
            pool.submit_job_binding(
                host_b.clone(),
                "proj-2",
                "req-100",
                HostCapabilityAction::ManagedCodingWorker,
            ),
            Err(HostDispatchError::JobHostMismatch {
                request_id: "req-100".to_string(),
                bound_host: host_b.clone(),
                requested_host: host_b.clone(),
            })
        );

        pool.mark_job_running("req-100", "sess-100".to_string())
            .expect("pending job transitions to running");
        pool.mark_job_completed("req-100")
            .expect("running job transitions to completed");
        assert!(!pool.cancel_job_binding("req-100"));

        let created_cancel = pool
            .submit_job_binding(
                host_b.clone(),
                "proj-1",
                "req-200",
                HostCapabilityAction::InteractiveSession,
            )
            .expect("submit req-200");
        assert!(matches!(created_cancel, SubmitJobOutcome::Created(_)));
        assert!(pool.cancel_job_binding("req-200"));
        assert!(!pool.cancel_job_binding("req-200"));

        assert_eq!(
            pool.mark_job_running("req-200", "sess-late".to_string()),
            Err(HostDispatchError::JobCancelled {
                request_id: "req-200".to_string(),
            })
        );
        assert_eq!(
            pool.submit_job_binding(
                host_b,
                "proj-1",
                "req-200",
                HostCapabilityAction::InteractiveSession,
            ),
            Err(HostDispatchError::JobCancelled {
                request_id: "req-200".to_string(),
            })
        );
    }

    #[test]
    fn disconnected_remote_host_fails_closed_with_exit_75_and_no_local_fallback() {
        let mut pool = MultiHostPool::new();
        let local = HostId::local();
        let remote = HostId::new("dev@remote-host").expect("remote id");
        let local_client = dummy_client(4201);
        let remote_client = dummy_client(4202);

        pool.register_connected(
            local.clone(),
            local_client,
            local_mode(),
            None,
            Some(HostMode::Normal),
            None,
        );
        pool.register_connected(
            remote.clone(),
            remote_client,
            remote_mode("dev@remote-host", 4202),
            None,
            Some(HostMode::Normal),
            None,
        );

        let _ = pool.mark_disconnected(&remote, Some("ssh tunnel dropped".to_string()));

        assert!(pool.resolve_client_for_host(&local).is_ok());
        assert_eq!(
            pool.resolve_client_for_host(&remote).unwrap_err(),
            HostDispatchError::HostDisconnected {
                host_id: remote.clone(),
                exit_code: Some(REMOTE_DISCONNECT_EXIT_CODE),
                reason: "ssh tunnel dropped".to_string(),
            }
        );
        assert_eq!(
            pool.check_action(&remote, HostCapabilityAction::InteractiveSession),
            ActionEligibility::Unavailable {
                reason_code: "host_disconnected".to_string(),
                message: "host 'dev@remote-host' is not connected".to_string(),
            }
        );

        let unknown = HostId::new("never-registered").expect("unknown id");
        assert_eq!(
            pool.resolve_client_for_host(&unknown).unwrap_err(),
            HostDispatchError::HostDisconnected {
                host_id: unknown,
                exit_code: Some(REMOTE_DISCONNECT_EXIT_CODE),
                reason: "host 'never-registered' is not registered".to_string(),
            }
        );

        let _ = pool.mark_disconnected(&local, None);
        assert_eq!(
            pool.resolve_client_for_host(&local).unwrap_err(),
            HostDispatchError::HostDisconnected {
                host_id: local,
                exit_code: None,
                reason: "host 'local' is disconnected".to_string(),
            }
        );
    }

    #[test]
    fn capability_gating_enforces_linux_macos_and_host_mode() {
        let mut pool = MultiHostPool::new();
        let mac = HostId::local();
        let linux_ok = HostId::new("linux-ready").expect("linux id");
        let linux_missing = HostId::new("linux-no-landlock").expect("linux missing id");
        let quarantined = HostId::new("quarantined-host").expect("quarantined id");
        let adopting = HostId::new("adopting-host").expect("adopting id");

        pool.register_connected(
            mac.clone(),
            dummy_client(4301),
            local_mode(),
            Some(Capabilities {
                schema: CAPABILITIES_SCHEMA,
                items: BTreeMap::from([(
                    CapabilityId::HostMobileQa.id().to_string(),
                    CapabilityState::Available,
                )]),
                os: Some("macos".to_string()),
                arch: Some("aarch64".to_string()),
                ssh_attach_enabled: Some(false),
            }),
            Some(HostMode::Normal),
            None,
        );
        pool.register_connected(
            linux_ok.clone(),
            dummy_client(4302),
            remote_mode("linux-ready", 4302),
            Some(linux_caps(
                CapabilityState::Available,
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::UnsupportedPlatform,
                },
            )),
            Some(HostMode::Normal),
            None,
        );
        pool.register_connected(
            linux_missing.clone(),
            dummy_client(4303),
            remote_mode("linux-no-landlock", 4303),
            Some(linux_caps(
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::MissingDependency,
                },
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::UnsupportedPlatform,
                },
            )),
            Some(HostMode::Normal),
            None,
        );
        pool.register_connected(
            quarantined.clone(),
            dummy_client(4304),
            remote_mode("quarantined-host", 4304),
            Some(linux_caps(
                CapabilityState::Available,
                CapabilityState::Available,
            )),
            Some(HostMode::Quarantine),
            None,
        );
        pool.register_connected(
            adopting.clone(),
            dummy_client(4305),
            remote_mode("adopting-host", 4305),
            Some(linux_caps(
                CapabilityState::Available,
                CapabilityState::Available,
            )),
            Some(HostMode::Adopting),
            None,
        );

        assert_eq!(
            pool.check_action(&mac, HostCapabilityAction::InteractiveSession),
            ActionEligibility::Allowed
        );
        assert_eq!(
            pool.check_action(&mac, HostCapabilityAction::MobileQa),
            ActionEligibility::Allowed
        );
        assert!(matches!(
            pool.check_action(&mac, HostCapabilityAction::ManagedCodingWorker),
            ActionEligibility::Unavailable { ref reason_code, .. }
                if reason_code == "unsupported_platform"
        ));

        assert_eq!(
            pool.check_action(&linux_ok, HostCapabilityAction::ManagedCodingWorker),
            ActionEligibility::Allowed
        );
        assert!(matches!(
            pool.check_action(&linux_ok, HostCapabilityAction::MobileQa),
            ActionEligibility::Unavailable { ref reason_code, .. }
                if reason_code == "unsupported_platform"
        ));

        assert!(matches!(
            pool.check_action(&linux_missing, HostCapabilityAction::ManagedCodingWorker),
            ActionEligibility::Unavailable { ref reason_code, .. }
                if reason_code == "missing_dependency"
        ));
        assert!(matches!(
            pool.submit_job_binding(
                linux_missing.clone(),
                "proj-x",
                "req-blocked",
                HostCapabilityAction::ManagedCodingWorker,
            ),
            Err(HostDispatchError::HostCapabilityUnavailable {
                action: HostCapabilityAction::ManagedCodingWorker,
                ref reason_code,
                ..
            }) if reason_code == "missing_dependency"
        ));

        assert!(matches!(
            pool.check_action(&quarantined, HostCapabilityAction::InteractiveSession),
            ActionEligibility::Unavailable { ref reason_code, .. }
                if reason_code == "host_quarantine"
        ));
        assert!(matches!(
            pool.check_action(&adopting, HostCapabilityAction::InteractiveSession),
            ActionEligibility::Unavailable { ref reason_code, .. }
                if reason_code == "host_adopting"
        ));

        pool.update_host_capabilities(
            &linux_missing,
            linux_caps(
                CapabilityState::Available,
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::UnsupportedPlatform,
                },
            ),
        );
        assert_eq!(
            pool.check_action(&linux_missing, HostCapabilityAction::ManagedCodingWorker),
            ActionEligibility::Allowed
        );

        let snapshot = pool.snapshot_hosts();
        assert_eq!(snapshot.len(), 5);
        let serialized = serde_json::to_value(&snapshot).expect("serialize snapshot");
        assert_eq!(serialized.as_array().map(Vec::len), Some(5));
    }
}
