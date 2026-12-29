use std::collections::{BTreeMap, BTreeSet, VecDeque};

use af_protocol::capabilities::{CAPABILITIES_SCHEMA, Capabilities, CapabilityState};

use crate::remote_continuity::{
    DeviceTrustState, DisconnectKind, RemoteContinuityAdapter, RemoteRequestKind, can_auto_retry,
};

pub const REMOTE_ENCRYPTED_CAPABILITY_ID: &str = "remote.encrypted";
const MAX_SETTLED_MUTATIONS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteRelayLifecycleState {
    Idle,
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteNetworkLifecycleKind {
    Unknown,
    Wifi,
    Cellular,
    Ethernet,
    Online,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleRequestToken {
    pub host_id: Option<String>,
    pub connection_epoch: u64,
    pub permission_epoch: u64,
    pub revoked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseRejectionReason {
    Revoked,
    StaleHost,
    StaleEpoch,
    StalePermissionEpoch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseDisposition {
    Accept,
    Discard(ResponseRejectionReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRecoveryPlan {
    pub host_id: Option<String>,
    pub connection_epoch: u64,
    pub permission_epoch: u64,
    pub ws_from_seq: u64,
    pub ag_ui_last_event_id: Option<String>,
    pub computer_last_event_id: Option<String>,
    pub requires_resync: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisconnectLifecycleOutcome {
    pub relay_state: RemoteRelayLifecycleState,
    pub connection_epoch: u64,
    pub read_recovery_pending: bool,
    pub auto_resend_mutations: usize,
    pub called_abort: bool,
    pub called_hold_disconnect: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkChangeLifecycleOutcome {
    pub network_kind: RemoteNetworkLifecycleKind,
    pub relay_state: RemoteRelayLifecycleState,
    pub treated_as_revocation: bool,
    pub treated_as_user_abort: bool,
    pub auto_resend_mutations: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevocationLifecycleOutcome {
    pub revoked: bool,
    pub connection_epoch: u64,
    pub permission_epoch: u64,
    pub cleared_read_state: bool,
    pub cleared_mutations: bool,
    pub auto_resend_mutations: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundReturnOutcome {
    pub should_recover_reads: bool,
    pub read_plan: Option<ReadRecoveryPlan>,
    pub auto_resend_mutations: usize,
    pub reason: BackgroundReturnReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundReturnReason {
    Revoked,
    RecoveryPending,
    RelayNotConnected,
    Connected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationRejectionReason {
    Revoked,
    StaleHost,
    StaleEpoch,
    StalePermissionEpoch,
    ReadNotMutation,
    DuplicateInFlight,
    DuplicateSettled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationRegistrationResult {
    pub accepted: bool,
    pub mutation_key: Option<String>,
    pub rejection: Option<MutationRejectionReason>,
    pub auto_retry_allowed: bool,
    pub idempotency_contract_exists: bool,
    pub zero_rtt_forbidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteContinuityLifecycleSnapshot {
    pub host_id: Option<String>,
    pub connection_epoch: u64,
    pub permission_epoch: u64,
    pub opt_in_enabled: bool,
    pub server_capability_available: bool,
    pub required_verification_passed: bool,
    pub encrypted_remote_exposed: bool,
    pub revoked: bool,
    pub relay_state: RemoteRelayLifecycleState,
    pub network_kind: RemoteNetworkLifecycleKind,
    pub read_recovery_pending: bool,
    pub last_ws_seq: u64,
    pub last_ag_ui_event_id: Option<String>,
    pub last_computer_event_id: Option<String>,
    pub in_flight_mutation_count: usize,
    pub unknown_outcome_mutation_count: usize,
    pub settled_mutation_count: usize,
}

pub fn is_encrypted_remote_capability_available(capabilities: Option<&Capabilities>) -> bool {
    let Some(caps) = capabilities else {
        return false;
    };
    if caps.schema != CAPABILITIES_SCHEMA {
        return false;
    }
    matches!(
        caps.items.get(REMOTE_ENCRYPTED_CAPABILITY_ID),
        Some(CapabilityState::Available)
    )
}

pub fn is_encrypted_remote_exposure_allowed(
    opt_in_enabled: bool,
    capabilities: Option<&Capabilities>,
    required_verification_passed: bool,
) -> bool {
    opt_in_enabled
        && required_verification_passed
        && is_encrypted_remote_capability_available(capabilities)
}

#[derive(Debug)]
struct InFlightMutationEntry {
    connection_epoch: u64,
}

#[derive(Debug)]
pub struct RemoteContinuityLifecycle {
    adapter: RemoteContinuityAdapter,
    host_id: Option<String>,
    opt_in_enabled: bool,
    server_capability_available: bool,
    required_verification_passed: bool,
    connection_epoch: u64,
    permission_epoch: u64,
    revoked: bool,
    relay_state: RemoteRelayLifecycleState,
    network_kind: RemoteNetworkLifecycleKind,
    read_recovery_pending: bool,
    last_ws_seq: u64,
    last_ag_ui_event_id: Option<String>,
    last_computer_event_id: Option<String>,
    next_mutation_nonce: u64,
    in_flight_mutations: BTreeMap<String, InFlightMutationEntry>,
    unknown_outcome_mutations: BTreeSet<String>,
    settled_mutations: BTreeSet<String>,
    settled_order: VecDeque<String>,
}

impl RemoteContinuityLifecycle {
    pub fn disabled(host_id: Option<String>) -> Self {
        Self::with_adapter(RemoteContinuityAdapter::disabled(), host_id, false, false)
    }

    pub fn with_adapter(
        adapter: RemoteContinuityAdapter,
        host_id: Option<String>,
        opt_in_enabled: bool,
        required_verification_passed: bool,
    ) -> Self {
        Self {
            adapter,
            host_id,
            opt_in_enabled,
            server_capability_available: false,
            required_verification_passed,
            connection_epoch: 0,
            permission_epoch: 0,
            revoked: false,
            relay_state: RemoteRelayLifecycleState::Idle,
            network_kind: RemoteNetworkLifecycleKind::Unknown,
            read_recovery_pending: false,
            last_ws_seq: 0,
            last_ag_ui_event_id: None,
            last_computer_event_id: None,
            next_mutation_nonce: 1,
            in_flight_mutations: BTreeMap::new(),
            unknown_outcome_mutations: BTreeSet::new(),
            settled_mutations: BTreeSet::new(),
            settled_order: VecDeque::new(),
        }
    }

    pub const fn adapter(&self) -> &RemoteContinuityAdapter {
        &self.adapter
    }

    pub const fn can_expose_encrypted_remote(&self) -> bool {
        !self.revoked
            && self.opt_in_enabled
            && self.server_capability_available
            && self.required_verification_passed
    }

    pub fn update_availability(
        &mut self,
        opt_in_enabled: Option<bool>,
        capabilities: Option<Option<&Capabilities>>,
        required_verification_passed: Option<bool>,
    ) -> bool {
        if self.revoked {
            self.opt_in_enabled = false;
            self.server_capability_available = false;
            self.required_verification_passed = false;
            return false;
        }
        if let Some(opt_in) = opt_in_enabled {
            self.opt_in_enabled = opt_in;
        }
        if let Some(caps) = capabilities {
            self.server_capability_available = is_encrypted_remote_capability_available(caps);
        }
        if let Some(verified) = required_verification_passed {
            self.required_verification_passed = verified;
        }
        self.can_expose_encrypted_remote()
    }

    pub fn capture_request_token(&self) -> LifecycleRequestToken {
        LifecycleRequestToken {
            host_id: self.host_id.clone(),
            connection_epoch: self.connection_epoch,
            permission_epoch: self.permission_epoch,
            revoked: self.revoked,
        }
    }

    pub fn should_accept_response(&self, token: &LifecycleRequestToken) -> ResponseDisposition {
        if self.revoked || token.revoked {
            return ResponseDisposition::Discard(ResponseRejectionReason::Revoked);
        }
        if token.host_id != self.host_id {
            return ResponseDisposition::Discard(ResponseRejectionReason::StaleHost);
        }
        if token.connection_epoch != self.connection_epoch {
            return ResponseDisposition::Discard(ResponseRejectionReason::StaleEpoch);
        }
        if token.permission_epoch != self.permission_epoch {
            return ResponseDisposition::Discard(ResponseRejectionReason::StalePermissionEpoch);
        }
        ResponseDisposition::Accept
    }

    pub fn on_host_switched(
        &mut self,
        next_host_id: Option<String>,
        now_ms: u64,
    ) -> RemoteContinuityLifecycleSnapshot {
        if next_host_id == self.host_id {
            return self.snapshot();
        }
        if self.adapter.is_enabled() && self.adapter.trust_state() != DeviceTrustState::Revoked {
            let _ = self
                .adapter
                .disconnect(DisconnectKind::TransportLost, now_ms);
        }
        self.host_id = next_host_id;
        self.connection_epoch = self.connection_epoch.saturating_add(1);
        self.server_capability_available = false;
        self.required_verification_passed = false;
        self.relay_state = RemoteRelayLifecycleState::Idle;
        self.read_recovery_pending = false;
        self.reset_read_cursors();
        self.clear_mutation_tracking();
        self.snapshot()
    }

    pub fn on_relay_connected(&mut self) {
        if self.revoked {
            return;
        }
        self.relay_state = RemoteRelayLifecycleState::Connected;
        self.read_recovery_pending = false;
    }

    pub fn on_relay_disconnected(&mut self, now_ms: u64) -> DisconnectLifecycleOutcome {
        let dropped_epoch = self.connection_epoch;
        self.connection_epoch = self.connection_epoch.saturating_add(1);
        self.relay_state = RemoteRelayLifecycleState::Disconnected;
        self.read_recovery_pending = !self.revoked;
        let stale_keys: Vec<String> = self
            .in_flight_mutations
            .iter()
            .filter(|(_, entry)| entry.connection_epoch <= dropped_epoch)
            .map(|(k, _)| k.clone())
            .collect();
        for key in stale_keys {
            self.in_flight_mutations.remove(&key);
            self.unknown_outcome_mutations.insert(key);
        }
        if self.adapter.is_enabled() && self.adapter.trust_state() != DeviceTrustState::Revoked {
            let _ = self
                .adapter
                .disconnect(DisconnectKind::TransportLost, now_ms);
        }
        DisconnectLifecycleOutcome {
            relay_state: self.relay_state,
            connection_epoch: self.connection_epoch,
            read_recovery_pending: self.read_recovery_pending,
            auto_resend_mutations: 0,
            called_abort: false,
            called_hold_disconnect: false,
        }
    }

    pub fn on_network_changed(
        &mut self,
        kind: RemoteNetworkLifecycleKind,
    ) -> NetworkChangeLifecycleOutcome {
        self.network_kind = kind;
        if self.adapter.is_enabled()
            && self.adapter.trust_state() != DeviceTrustState::Revoked
            && matches!(
                kind,
                RemoteNetworkLifecycleKind::Offline | RemoteNetworkLifecycleKind::Cellular
            )
        {
            let _ = self.adapter.reset_lan_dwell();
        }
        NetworkChangeLifecycleOutcome {
            network_kind: self.network_kind,
            relay_state: self.relay_state,
            treated_as_revocation: false,
            treated_as_user_abort: false,
            auto_resend_mutations: 0,
        }
    }

    pub fn on_permission_revoked(&mut self, now_ms: u64) -> RevocationLifecycleOutcome {
        self.revoked = true;
        self.connection_epoch = self.connection_epoch.saturating_add(1);
        self.permission_epoch = self.permission_epoch.saturating_add(1);
        self.opt_in_enabled = false;
        self.server_capability_available = false;
        self.required_verification_passed = false;
        self.relay_state = RemoteRelayLifecycleState::Disconnected;
        self.read_recovery_pending = false;
        self.reset_read_cursors();
        self.clear_mutation_tracking();
        if self.adapter.trust_state() != DeviceTrustState::Revoked {
            if self.adapter.is_enabled() {
                let _ = self
                    .adapter
                    .disconnect(DisconnectKind::DeviceRevoked, now_ms);
            } else {
                self.adapter.revoke_disabled();
            }
        }
        RevocationLifecycleOutcome {
            revoked: true,
            connection_epoch: self.connection_epoch,
            permission_epoch: self.permission_epoch,
            cleared_read_state: true,
            cleared_mutations: true,
            auto_resend_mutations: 0,
        }
    }

    pub fn on_background_return(&mut self) -> BackgroundReturnOutcome {
        if self.revoked {
            return BackgroundReturnOutcome {
                should_recover_reads: false,
                read_plan: None,
                auto_resend_mutations: 0,
                reason: BackgroundReturnReason::Revoked,
            };
        }
        if self.read_recovery_pending {
            return BackgroundReturnOutcome {
                should_recover_reads: true,
                read_plan: Some(self.build_read_recovery_plan()),
                auto_resend_mutations: 0,
                reason: BackgroundReturnReason::RecoveryPending,
            };
        }
        if self.relay_state != RemoteRelayLifecycleState::Connected {
            self.read_recovery_pending = true;
            return BackgroundReturnOutcome {
                should_recover_reads: true,
                read_plan: Some(self.build_read_recovery_plan()),
                auto_resend_mutations: 0,
                reason: BackgroundReturnReason::RelayNotConnected,
            };
        }
        BackgroundReturnOutcome {
            should_recover_reads: false,
            read_plan: None,
            auto_resend_mutations: 0,
            reason: BackgroundReturnReason::Connected,
        }
    }

    pub fn on_user_abort(&mut self, now_ms: u64) -> bool {
        if self.revoked
            || !self.adapter.is_enabled()
            || self.adapter.trust_state() == DeviceTrustState::Revoked
        {
            return false;
        }
        self.adapter
            .disconnect(DisconnectKind::UserAbort, now_ms)
            .map(|effects| effects.invoke_af_abort)
            .unwrap_or(false)
    }

    pub fn record_read_cursor(
        &mut self,
        ws_seq: Option<u64>,
        ag_ui_last_event_id: Option<&str>,
        computer_last_event_id: Option<&str>,
        ui_applied: bool,
    ) -> bool {
        if self.revoked || !ui_applied {
            return false;
        }
        if let Some(seq) = ws_seq
            && seq > self.last_ws_seq
        {
            self.last_ws_seq = seq;
        }
        if let Some(ag_ui) = ag_ui_last_event_id {
            self.last_ag_ui_event_id = Some(ag_ui.to_string());
        }
        if let Some(computer) = computer_last_event_id {
            self.last_computer_event_id = Some(computer.to_string());
        }
        true
    }

    pub fn reset_read_cursor_on_resync(&mut self, ws_seq: u64) -> bool {
        if self.revoked {
            return false;
        }
        self.last_ws_seq = ws_seq;
        true
    }

    pub fn build_read_recovery_plan(&self) -> ReadRecoveryPlan {
        ReadRecoveryPlan {
            host_id: self.host_id.clone(),
            connection_epoch: self.connection_epoch,
            permission_epoch: self.permission_epoch,
            ws_from_seq: self.last_ws_seq,
            ag_ui_last_event_id: self.last_ag_ui_event_id.clone(),
            computer_last_event_id: self.last_computer_event_id.clone(),
            requires_resync: self.read_recovery_pending,
        }
    }

    pub fn register_mutation(
        &mut self,
        request: &RemoteRequestKind,
        token: Option<&LifecycleRequestToken>,
    ) -> MutationRegistrationResult {
        self.register_mutation_with_key(request, token, None)
    }

    pub fn register_mutation_with_key(
        &mut self,
        request: &RemoteRequestKind,
        token: Option<&LifecycleRequestToken>,
        request_key: Option<&str>,
    ) -> MutationRegistrationResult {
        let zero_rtt_forbidden = !matches!(request, RemoteRequestKind::Read);
        let idempotency_contract_exists = can_auto_retry(request);
        if let Some(tok) = token {
            match self.should_accept_response(tok) {
                ResponseDisposition::Accept => {}
                ResponseDisposition::Discard(reason) => {
                    return MutationRegistrationResult {
                        accepted: false,
                        mutation_key: None,
                        rejection: Some(map_rejection(reason)),
                        auto_retry_allowed: false,
                        idempotency_contract_exists,
                        zero_rtt_forbidden,
                    };
                }
            }
        } else if self.revoked {
            return MutationRegistrationResult {
                accepted: false,
                mutation_key: None,
                rejection: Some(MutationRejectionReason::Revoked),
                auto_retry_allowed: false,
                idempotency_contract_exists,
                zero_rtt_forbidden,
            };
        }
        if matches!(request, RemoteRequestKind::Read) {
            return MutationRegistrationResult {
                accepted: false,
                mutation_key: None,
                rejection: Some(MutationRejectionReason::ReadNotMutation),
                auto_retry_allowed: false,
                idempotency_contract_exists: true,
                zero_rtt_forbidden: false,
            };
        }
        let key = self.mutation_key(request, request_key);
        if self.in_flight_mutations.contains_key(&key) {
            return MutationRegistrationResult {
                accepted: false,
                mutation_key: Some(key),
                rejection: Some(MutationRejectionReason::DuplicateInFlight),
                auto_retry_allowed: false,
                idempotency_contract_exists,
                zero_rtt_forbidden,
            };
        }
        if idempotency_contract_exists && self.settled_mutations.contains(&key) {
            return MutationRegistrationResult {
                accepted: false,
                mutation_key: Some(key),
                rejection: Some(MutationRejectionReason::DuplicateSettled),
                auto_retry_allowed: false,
                idempotency_contract_exists,
                zero_rtt_forbidden,
            };
        }
        let entry_epoch = token
            .map(|t| t.connection_epoch)
            .unwrap_or(self.connection_epoch);
        self.unknown_outcome_mutations.remove(&key);
        self.in_flight_mutations.insert(
            key.clone(),
            InFlightMutationEntry {
                connection_epoch: entry_epoch,
            },
        );
        MutationRegistrationResult {
            accepted: true,
            mutation_key: Some(key),
            rejection: None,
            auto_retry_allowed: false,
            idempotency_contract_exists,
            zero_rtt_forbidden,
        }
    }

    pub fn settle_mutation(
        &mut self,
        request: &RemoteRequestKind,
        token: Option<&LifecycleRequestToken>,
    ) -> bool {
        self.settle_mutation_with_key(request, token, None)
    }

    pub fn settle_mutation_with_key(
        &mut self,
        request: &RemoteRequestKind,
        token: Option<&LifecycleRequestToken>,
        mutation_key_override: Option<&str>,
    ) -> bool {
        if let Some(tok) = token
            && self.should_accept_response(tok) != ResponseDisposition::Accept
        {
            return false;
        }
        if self.revoked {
            return false;
        }
        let key = mutation_key_override
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.existing_or_idempotent_key(request));
        let removed = self.in_flight_mutations.remove(&key).is_some();
        self.unknown_outcome_mutations.remove(&key);
        if can_auto_retry(request) && self.settled_mutations.insert(key.clone()) {
            self.settled_order.push_back(key);
            if self.settled_order.len() > MAX_SETTLED_MUTATIONS
                && let Some(oldest) = self.settled_order.pop_front()
            {
                self.settled_mutations.remove(&oldest);
            }
        }
        removed
    }

    pub fn release_in_flight_mutation(&mut self, mutation_key: &str) -> bool {
        if mutation_key.is_empty() {
            return false;
        }
        self.in_flight_mutations.remove(mutation_key).is_some()
    }

    pub fn snapshot(&self) -> RemoteContinuityLifecycleSnapshot {
        RemoteContinuityLifecycleSnapshot {
            host_id: self.host_id.clone(),
            connection_epoch: self.connection_epoch,
            permission_epoch: self.permission_epoch,
            opt_in_enabled: self.opt_in_enabled,
            server_capability_available: self.server_capability_available,
            required_verification_passed: self.required_verification_passed,
            encrypted_remote_exposed: self.can_expose_encrypted_remote(),
            revoked: self.revoked,
            relay_state: self.relay_state,
            network_kind: self.network_kind,
            read_recovery_pending: self.read_recovery_pending,
            last_ws_seq: self.last_ws_seq,
            last_ag_ui_event_id: self.last_ag_ui_event_id.clone(),
            last_computer_event_id: self.last_computer_event_id.clone(),
            in_flight_mutation_count: self.in_flight_mutations.len(),
            unknown_outcome_mutation_count: self.unknown_outcome_mutations.len(),
            settled_mutation_count: self.settled_mutations.len(),
        }
    }

    fn existing_or_idempotent_key(&self, request: &RemoteRequestKind) -> String {
        let host = self.host_id.as_deref().unwrap_or("");
        let label = request_label(request);
        match request {
            RemoteRequestKind::SendMessage { client_message_id }
                if !client_message_id.trim().is_empty() =>
            {
                format!("{host}\0{label}\0id:{}", client_message_id.trim())
            }
            _ => format!("{host}\0{label}\0__op:{label}"),
        }
    }

    fn mutation_key(&mut self, request: &RemoteRequestKind, request_key: Option<&str>) -> String {
        let host = self.host_id.as_deref().unwrap_or("");
        let label = request_label(request);
        if let RemoteRequestKind::SendMessage { client_message_id } = request
            && !client_message_id.trim().is_empty()
        {
            return format!("{host}\0{label}\0id:{}", client_message_id.trim());
        }
        if let Some(key) = request_key
            && !key.trim().is_empty()
        {
            return format!("{host}\0{label}\0req:{}", key.trim());
        }
        let nonce = self.next_mutation_nonce;
        self.next_mutation_nonce = self.next_mutation_nonce.saturating_add(1);
        format!("{host}\0{label}\0call:{nonce}")
    }

    fn reset_read_cursors(&mut self) {
        self.last_ws_seq = 0;
        self.last_ag_ui_event_id = None;
        self.last_computer_event_id = None;
    }

    fn clear_mutation_tracking(&mut self) {
        self.in_flight_mutations.clear();
        self.unknown_outcome_mutations.clear();
        self.settled_mutations.clear();
        self.settled_order.clear();
    }
}

fn map_rejection(reason: ResponseRejectionReason) -> MutationRejectionReason {
    match reason {
        ResponseRejectionReason::Revoked => MutationRejectionReason::Revoked,
        ResponseRejectionReason::StaleHost => MutationRejectionReason::StaleHost,
        ResponseRejectionReason::StaleEpoch => MutationRejectionReason::StaleEpoch,
        ResponseRejectionReason::StalePermissionEpoch => {
            MutationRejectionReason::StalePermissionEpoch
        }
    }
}

fn request_label(request: &RemoteRequestKind) -> &'static str {
    match request {
        RemoteRequestKind::Read => "read",
        RemoteRequestKind::SendMessage { .. } => "send_message",
        RemoteRequestKind::StartRun => "start_run",
        RemoteRequestKind::Approve => "approve",
        RemoteRequestKind::Abort => "abort",
        RemoteRequestKind::GitCommit => "git_commit",
        RemoteRequestKind::GitPush => "git_push",
        RemoteRequestKind::SettingsMutation => "settings_mutation",
        RemoteRequestKind::DeviceEnrollment => "device_enrollment",
        RemoteRequestKind::DeviceRevocation => "device_revocation",
        RemoteRequestKind::OtherMutation => "other_mutation",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_continuity::RemoteContinuityConfig;
    use af_protocol::capabilities::CapabilityUnavailableReason;

    fn available_caps() -> Capabilities {
        let mut items = BTreeMap::new();
        items.insert(
            REMOTE_ENCRYPTED_CAPABILITY_ID.to_string(),
            CapabilityState::Available,
        );
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items,
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        }
    }

    #[test]
    fn keeps_encrypted_remote_hidden_until_all_gates_pass() {
        let caps = available_caps();
        assert!(!is_encrypted_remote_exposure_allowed(
            false,
            Some(&caps),
            true
        ));
        assert!(!is_encrypted_remote_exposure_allowed(
            true,
            Some(&caps),
            false
        ));
        assert!(!is_encrypted_remote_exposure_allowed(true, None, true));

        let mut unavailable = available_caps();
        unavailable.items.insert(
            REMOTE_ENCRYPTED_CAPABILITY_ID.to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        );
        assert!(!is_encrypted_remote_exposure_allowed(
            true,
            Some(&unavailable),
            true
        ));

        let mut wrong_schema = available_caps();
        wrong_schema.schema = 2;
        assert!(!is_encrypted_remote_exposure_allowed(
            true,
            Some(&wrong_schema),
            true
        ));

        assert!(is_encrypted_remote_exposure_allowed(
            true,
            Some(&caps),
            true
        ));

        let lifecycle = RemoteContinuityLifecycle::disabled(Some("https://host-a".into()));
        assert!(!lifecycle.can_expose_encrypted_remote());
        assert!(!lifecycle.adapter().is_enabled());
    }

    #[test]
    fn separates_network_change_from_relay_disconnect_and_blocks_auto_resend() {
        let cfg = RemoteContinuityConfig {
            enabled: true,
            ..RemoteContinuityConfig::default()
        };
        let adapter = RemoteContinuityAdapter::new(cfg, 1).expect("adapter");
        let mut lifecycle = RemoteContinuityLifecycle::with_adapter(
            adapter,
            Some("https://host-a".into()),
            false,
            false,
        );
        lifecycle.on_relay_connected();
        assert!(lifecycle.record_read_cursor(Some(42), Some("r:1,g:9"), None, true));
        let token = lifecycle.capture_request_token();

        let net = lifecycle.on_network_changed(RemoteNetworkLifecycleKind::Cellular);
        assert!(!net.treated_as_revocation);
        assert!(!net.treated_as_user_abort);
        assert_eq!(net.auto_resend_mutations, 0);
        assert_eq!(
            lifecycle.should_accept_response(&token),
            ResponseDisposition::Accept
        );

        let drop = lifecycle.on_relay_disconnected(1_000);
        assert!(drop.read_recovery_pending);
        assert!(!drop.called_abort);
        assert!(!drop.called_hold_disconnect);
        assert_eq!(drop.auto_resend_mutations, 0);
        assert_eq!(
            lifecycle.should_accept_response(&token),
            ResponseDisposition::Discard(ResponseRejectionReason::StaleEpoch)
        );

        let bg = lifecycle.on_background_return();
        assert!(bg.should_recover_reads);
        assert_eq!(bg.auto_resend_mutations, 0);
        assert_eq!(bg.read_plan.expect("plan").ws_from_seq, 42);
    }

    #[test]
    fn discards_late_responses_after_host_switch_and_deduplicates_mutations() {
        let mut lifecycle = RemoteContinuityLifecycle::disabled(Some("https://host-a".into()));
        let caps = available_caps();
        lifecycle.update_availability(Some(true), Some(Some(&caps)), Some(true));
        assert!(lifecycle.can_expose_encrypted_remote());
        lifecycle.update_availability(None, Some(None), None);
        assert!(!lifecycle.can_expose_encrypted_remote());
        lifecycle.update_availability(Some(true), Some(Some(&caps)), Some(true));
        assert!(lifecycle.can_expose_encrypted_remote());
        lifecycle.record_read_cursor(Some(500), None, None, true);
        assert!(lifecycle.reset_read_cursor_on_resync(3));
        assert_eq!(lifecycle.snapshot().last_ws_seq, 3);
        lifecycle.record_read_cursor(Some(10), None, None, true);
        let token_a = lifecycle.capture_request_token();
        let send = RemoteRequestKind::SendMessage {
            client_message_id: "cmsg-1".into(),
        };

        let first = lifecycle.register_mutation(&send, Some(&token_a));
        assert!(first.accepted);
        assert!(!first.auto_retry_allowed);
        assert!(first.idempotency_contract_exists);

        let dup = lifecycle.register_mutation(&send, Some(&token_a));
        assert!(!dup.accepted);
        assert_eq!(
            dup.rejection,
            Some(MutationRejectionReason::DuplicateInFlight)
        );

        let approve_a = lifecycle.register_mutation(&RemoteRequestKind::Approve, Some(&token_a));
        let approve_b = lifecycle.register_mutation(&RemoteRequestKind::Approve, Some(&token_a));
        assert!(approve_a.accepted);
        assert!(approve_b.accepted);
        assert_ne!(approve_a.mutation_key, approve_b.mutation_key);

        assert!(lifecycle.settle_mutation(&send, Some(&token_a)));
        let dup_settled = lifecycle.register_mutation(&send, Some(&token_a));
        assert!(!dup_settled.accepted);
        assert_eq!(
            dup_settled.rejection,
            Some(MutationRejectionReason::DuplicateSettled)
        );

        let approve_c = lifecycle.register_mutation(&RemoteRequestKind::Approve, Some(&token_a));
        assert!(approve_c.accepted);
        lifecycle.on_relay_disconnected(1_500);
        assert_eq!(lifecycle.snapshot().in_flight_mutation_count, 0);
        assert!(lifecycle.snapshot().unknown_outcome_mutation_count >= 1);

        let switched = lifecycle.on_host_switched(Some("https://host-b".into()), 2_000);
        assert!(!switched.encrypted_remote_exposed);
        assert!(!switched.server_capability_available);
        assert!(!switched.required_verification_passed);
        assert_eq!(switched.last_ws_seq, 0);
        assert_eq!(switched.in_flight_mutation_count, 0);
        assert_eq!(
            lifecycle.should_accept_response(&token_a),
            ResponseDisposition::Discard(ResponseRejectionReason::StaleHost)
        );

        let revoked = lifecycle.on_permission_revoked(3_000);
        assert!(revoked.revoked);
        assert!(revoked.cleared_read_state);
        assert!(revoked.cleared_mutations);
        assert_eq!(lifecycle.adapter().trust_state(), DeviceTrustState::Revoked);
        assert!(!lifecycle.on_background_return().should_recover_reads);
    }
}
