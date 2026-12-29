use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use af_protocol::{
    HostKeyRotationCertificate, HostMode, REMOTE_HANDSHAKE_HASH_LEN, REMOTE_PROTOCOL_VERSION,
    REMOTE_REKEY_AFTER_BYTES, REMOTE_REKEY_AFTER_SECS, REMOTE_RESUMPTION_TICKET_TTL_SECS,
    REMOTE_TICKET_ID_LEN, RedactedArray, RedactedBytes, RemoteResumePayload,
    RemoteResumptionTicketEnvelope, RemoteRole, RemoteWireError, validate_remote_identifier,
};
use subtle::ConstantTimeEq;
use thiserror::Error;

use crate::enrollment::{HostKeyPinStore, ProjectAccessScope};
use crate::error::SecureError;
use crate::handshake::{NoiseInitiator, VerifiedNoiseHandshakeProof};
use crate::identity::{HostPin, IdentityKeypair, NoiseStaticKeypair, resume_signing_transcript};
use crate::resume::HandoverCoordinator;
use crate::transport::{SecureTransport, VerifiedAuthOk, VerifiedResumeOk};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const LEGACY_CLASS_B_OFF_ENV: &str = "AF_B_OFF";
pub const UNSHIP_TRIGGER: &str = "Remove optional LAN discovery and P2P path preference hints in af-remote-secure::continuity once standard OS/transport stacks satisfy equivalent handover targets under ADR-0044 §3.";
pub const DEFAULT_LAN_STABILITY_DWELL_MS: u64 = 2_000;
pub const CONTINUITY_REKEY_AFTER_MS: u64 = REMOTE_REKEY_AFTER_SECS * 1_000;
pub const CONTINUITY_REKEY_AFTER_BYTES: u64 = REMOTE_REKEY_AFTER_BYTES;
pub const DEFAULT_RESUME_TICKET_TTL_MS: u64 = REMOTE_RESUMPTION_TICKET_TTL_SECS * 1_000;
pub const MAX_IDEMPOTENCY_RETRY_KEYS: usize = 4_096;
pub const MAX_CONSUMED_HANDSHAKE_HASHES: usize = 4_096;

fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.map(str::trim) == Some("1")
}

pub fn is_class_b_disabled_values(afdesk_b_off: Option<&str>, af_b_off: Option<&str>) -> bool {
    is_class_b_off_value(afdesk_b_off) || is_class_b_off_value(af_b_off)
}

pub fn is_class_b_disabled() -> bool {
    let afdesk = std::env::var(CLASS_B_OFF_ENV).ok();
    let legacy = std::env::var(LEGACY_CLASS_B_OFF_ENV).ok();
    is_class_b_disabled_values(afdesk.as_deref(), legacy.as_deref())
}

pub fn check_host_mode_allows_remote(mode: HostMode) -> Result<(), ContinuityError> {
    match mode {
        HostMode::Normal => Ok(()),
        HostMode::BootHold | HostMode::Quarantine | HostMode::Adopting => {
            Err(ContinuityError::HostModeBlocked(mode))
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ContinuityError {
    #[error(transparent)]
    Secure(#[from] SecureError),
    #[error(transparent)]
    Wire(#[from] RemoteWireError),
    #[error("remote connections blocked in host mode {0:?}")]
    HostModeBlocked(HostMode),
    #[error("device trust is not active")]
    DeviceNotTrusted,
    #[error("logical session is not active")]
    SessionNotActive,
    #[error("0-RTT business write forbidden: {0:?}")]
    ZeroRttWriteForbidden(BusinessWriteKind),
    #[error("business writes are forbidden for role {0:?}")]
    RoleWriteForbidden(RemoteRole),
    #[error("auto-retry forbidden without explicit clientMessageId")]
    NonIdempotentRetryForbidden,
    #[error("LAN stability dwell window not elapsed: {elapsed_ms}ms < {required_ms}ms")]
    LanDwellNotElapsed { elapsed_ms: u64, required_ms: u64 },
    #[error("candidate path has not completed Noise IK and pinned host key verification")]
    CandidateNotVerified,
    #[error("candidate path not found")]
    CandidateNotFound,
    #[error("optional Class B feature disabled: {0}")]
    ClassBDisabled(&'static str),
    #[error("rekey required before continuing: {0:?}")]
    RekeyRequired(RekeyReason),
    #[error("cursor cannot advance before view/state apply")]
    CursorNotApplied,
    #[error("cursor regression rejected")]
    CursorRegression,
    #[error("project is outside authorized device scope")]
    ProjectOutOfScope,
    #[error("snapshot resync required before replaying events")]
    ResyncRequired,
    #[error("resumption ticket is unavailable")]
    ResumeTicketMissing,
    #[error("invalid event cursor format")]
    InvalidCursorFormat,
    #[error("reconnect is not allowed in current session state")]
    ReconnectNotAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContinuityPolicy {
    pub lan_stability_dwell_ms: u64,
    pub rekey_after_ms: u64,
    pub rekey_after_bytes: u64,
    pub resume_ticket_ttl_ms: u64,
    pub class_b_disabled: bool,
}

impl Default for ContinuityPolicy {
    fn default() -> Self {
        Self {
            lan_stability_dwell_ms: DEFAULT_LAN_STABILITY_DWELL_MS,
            rekey_after_ms: CONTINUITY_REKEY_AFTER_MS,
            rekey_after_bytes: CONTINUITY_REKEY_AFTER_BYTES,
            resume_ticket_ttl_ms: DEFAULT_RESUME_TICKET_TTL_MS,
            class_b_disabled: false,
        }
    }
}

impl ContinuityPolicy {
    pub fn from_env() -> Self {
        Self {
            class_b_disabled: is_class_b_disabled(),
            ..Self::default()
        }
    }

    pub const fn with_class_b_disabled(mut self, disabled: bool) -> Self {
        self.class_b_disabled = disabled;
        self
    }

    pub const fn with_lan_stability_dwell_ms(mut self, dwell_ms: u64) -> Self {
        self.lan_stability_dwell_ms = dwell_ms;
        self
    }

    pub const fn lan_discovery_enabled(&self) -> bool {
        !self.class_b_disabled
    }

    pub const fn p2p_preference_enabled(&self) -> bool {
        !self.class_b_disabled
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceTrustState {
    Trusted {
        device_key_epoch: u64,
        permission_epoch: u64,
    },
    Revoked {
        revoked_at_ms: u64,
    },
    Expired {
        expired_at_ms: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalSessionState {
    Disconnected,
    Handshaking,
    Active { generation: u64 },
    Reconnecting { last_generation: u64 },
    Aborted,
    Terminated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PhysicalTransport {
    LanDirect,
    DomesticP2p,
    SeoulRelay,
}

impl PhysicalTransport {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LanDirect => "lan_direct",
            Self::DomesticP2p => "domestic_p2p",
            Self::SeoulRelay => "seoul_relay",
        }
    }

    const fn preference_rank(self) -> u8 {
        match self {
            Self::LanDirect => 0,
            Self::DomesticP2p => 1,
            Self::SeoulRelay => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectCause {
    TransportLost,
    DeviceRevoked,
    UserAbort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisconnectOutcome {
    pub preserve_device_trust: bool,
    pub preserve_server_work: bool,
    pub call_disconnect_and_hold: bool,
    pub call_af_abort: bool,
    pub fast_reconnect_allowed: bool,
    pub resume_tickets_wiped: bool,
    pub cursors_wiped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BusinessWriteKind {
    SendMessage,
    RunAgent,
    Approve,
    GitCommit,
    GitPush,
    Abort,
    ChangeSettings,
    EnrollOrRevokeDevice,
}

impl BusinessWriteKind {
    pub const fn supports_server_idempotency(self) -> bool {
        matches!(self, Self::SendMessage)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RekeyReason {
    MaxAgeElapsed {
        elapsed_ms: u64,
        limit_ms: u64,
    },
    SendBytesLimit {
        bytes: u64,
        limit_bytes: u64,
    },
    RecvBytesLimit {
        bytes: u64,
        limit_bytes: u64,
    },
    ClockRollback {
        observed_ms: u64,
        high_water_ms: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RekeyState {
    started_at_ms: u64,
    high_water_now_ms: u64,
    bytes_sent: u64,
    bytes_received: u64,
    rekey_count: u64,
    rekey_required: Option<RekeyReason>,
}

impl RekeyState {
    pub const fn new(started_at_ms: u64) -> Self {
        Self {
            started_at_ms,
            high_water_now_ms: started_at_ms,
            bytes_sent: 0,
            bytes_received: 0,
            rekey_count: 0,
            rekey_required: None,
        }
    }

    pub const fn started_at_ms(&self) -> u64 {
        self.started_at_ms
    }

    pub const fn high_water_now_ms(&self) -> u64 {
        self.high_water_now_ms
    }

    pub const fn bytes_sent(&self) -> u64 {
        self.bytes_sent
    }

    pub const fn bytes_received(&self) -> u64 {
        self.bytes_received
    }

    pub const fn rekey_count(&self) -> u64 {
        self.rekey_count
    }

    pub const fn rekey_required(&self) -> Option<RekeyReason> {
        self.rekey_required
    }

    pub fn record_sent(
        &mut self,
        bytes: u64,
        now_ms: u64,
        policy: &ContinuityPolicy,
    ) -> Option<RekeyReason> {
        self.bytes_sent = self.bytes_sent.saturating_add(bytes);
        self.check(now_ms, policy)
    }

    pub fn record_received(
        &mut self,
        bytes: u64,
        now_ms: u64,
        policy: &ContinuityPolicy,
    ) -> Option<RekeyReason> {
        self.bytes_received = self.bytes_received.saturating_add(bytes);
        self.check(now_ms, policy)
    }

    pub fn check(&mut self, now_ms: u64, policy: &ContinuityPolicy) -> Option<RekeyReason> {
        if let Some(reason) = self.rekey_required {
            return Some(reason);
        }
        let high_water = self.high_water_now_ms.max(self.started_at_ms);
        if now_ms < high_water {
            let reason = RekeyReason::ClockRollback {
                observed_ms: now_ms,
                high_water_ms: high_water,
            };
            self.rekey_required = Some(reason);
            return Some(reason);
        }
        self.high_water_now_ms = now_ms;
        let elapsed_ms = now_ms.saturating_sub(self.started_at_ms);
        let reason = if elapsed_ms >= policy.rekey_after_ms {
            Some(RekeyReason::MaxAgeElapsed {
                elapsed_ms,
                limit_ms: policy.rekey_after_ms,
            })
        } else if self.bytes_sent >= policy.rekey_after_bytes {
            Some(RekeyReason::SendBytesLimit {
                bytes: self.bytes_sent,
                limit_bytes: policy.rekey_after_bytes,
            })
        } else if self.bytes_received >= policy.rekey_after_bytes {
            Some(RekeyReason::RecvBytesLimit {
                bytes: self.bytes_received,
                limit_bytes: policy.rekey_after_bytes,
            })
        } else {
            None
        };
        if reason.is_some() {
            self.rekey_required = reason;
        }
        reason
    }

    pub(crate) fn mark_rekey_completed(&mut self, now_ms: u64) {
        self.high_water_now_ms = self.high_water_now_ms.max(now_ms);
        self.started_at_ms = self.high_water_now_ms;
        self.bytes_sent = 0;
        self.bytes_received = 0;
        self.rekey_required = None;
        self.rekey_count = self.rekey_count.saturating_add(1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionChannelState {
    pub e2ee_open: bool,
    pub ws_open: bool,
    pub sse_open: bool,
    pub live_surface_open: bool,
}

impl SessionChannelState {
    pub const fn closed() -> Self {
        Self {
            e2ee_open: false,
            ws_open: false,
            sse_open: false,
            live_surface_open: false,
        }
    }

    pub const fn all_closed(&self) -> bool {
        !self.e2ee_open && !self.ws_open && !self.sse_open && !self.live_surface_open
    }
}

fn parse_ascii_u64(raw: &str) -> Result<u64, ContinuityError> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ContinuityError::InvalidCursorFormat);
    }
    raw.parse::<u64>()
        .map_err(|_| ContinuityError::InvalidCursorFormat)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgUiCursor {
    pub run_seq: u64,
    pub global_seq: u64,
}

impl AgUiCursor {
    pub fn format_last_event_id(self) -> String {
        format!("r:{},g:{}", self.run_seq, self.global_seq)
    }

    pub fn parse_last_event_id(raw: &str) -> Result<Self, ContinuityError> {
        let Some((run_part, global_part)) = raw.split_once(',') else {
            return Err(ContinuityError::InvalidCursorFormat);
        };
        let run_raw = run_part
            .strip_prefix("r:")
            .ok_or(ContinuityError::InvalidCursorFormat)?;
        let global_raw = global_part
            .strip_prefix("g:")
            .ok_or(ContinuityError::InvalidCursorFormat)?;
        let run_seq = parse_ascii_u64(run_raw)?;
        let global_seq = parse_ascii_u64(global_raw)?;
        Ok(Self {
            run_seq,
            global_seq,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputerCursor {
    pub global_seq: u64,
}

impl ComputerCursor {
    pub fn format_last_event_id(self) -> String {
        format!("g:{}", self.global_seq)
    }

    pub fn parse_last_event_id(raw: &str) -> Result<Self, ContinuityError> {
        let global_raw = raw
            .strip_prefix("g:")
            .ok_or(ContinuityError::InvalidCursorFormat)?;
        let global_seq = parse_ascii_u64(global_raw)?;
        Ok(Self { global_seq })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventStreamCursor {
    WsFromSeq(u64),
    AgUi { run_seq: u64, global_seq: u64 },
    Computer { global_seq: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorScope {
    pub permission_epoch: u64,
    pub role: RemoteRole,
    pub allowed_project_ids: BTreeSet<String>,
    pub project_scope_restricted: bool,
}

const fn is_interactive_write_role(role: RemoteRole) -> bool {
    matches!(role, RemoteRole::MobileStandard | RemoteRole::DesktopAttach)
}

fn remote_role_rank(role: RemoteRole) -> Option<u8> {
    match role {
        RemoteRole::MobileReadonly => Some(1),
        RemoteRole::MobileStandard => Some(2),
        RemoteRole::DesktopAttach => Some(3),
        RemoteRole::QaNode | RemoteRole::WorkerBuild | RemoteRole::CloudWebCheck => None,
    }
}

fn narrowed_role(current: RemoteRole, incoming: RemoteRole) -> Result<RemoteRole, ContinuityError> {
    if current == incoming {
        return Ok(current);
    }
    match (remote_role_rank(current), remote_role_rank(incoming)) {
        (Some(curr_rank), Some(next_rank)) => {
            if next_rank < curr_rank {
                Ok(incoming)
            } else {
                Ok(current)
            }
        }
        _ => Err(SecureError::AuthBindingMismatch("role").into()),
    }
}

impl CursorScope {
    pub fn new<I, S>(permission_epoch: u64, role: RemoteRole, allowed_project_ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::restricted(permission_epoch, role, allowed_project_ids)
    }

    pub fn restricted<I, S>(permission_epoch: u64, role: RemoteRole, allowed_project_ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            permission_epoch,
            role,
            allowed_project_ids: allowed_project_ids.into_iter().map(Into::into).collect(),
            project_scope_restricted: true,
        }
    }

    pub fn unrestricted(permission_epoch: u64, role: RemoteRole) -> Self {
        Self {
            permission_epoch,
            role,
            allowed_project_ids: BTreeSet::new(),
            project_scope_restricted: false,
        }
    }

    pub fn project_scope(&self) -> ProjectAccessScope {
        ProjectAccessScope::from_parts(
            self.allowed_project_ids.iter().cloned(),
            self.project_scope_restricted,
        )
    }

    pub fn allows_project(&self, project_id: &str) -> bool {
        if !self.project_scope_restricted && self.allowed_project_ids.is_empty() {
            true
        } else {
            self.allowed_project_ids.contains(project_id)
        }
    }

    pub fn is_narrowed_from(&self, previous: &Self) -> bool {
        let role_narrowed = if self.role == previous.role {
            false
        } else {
            match (remote_role_rank(self.role), remote_role_rank(previous.role)) {
                (Some(next_rank), Some(prev_rank)) => next_rank < prev_rank,
                _ => true,
            }
        };
        if role_narrowed {
            return true;
        }
        self.project_scope()
            .is_narrowed_from(&previous.project_scope())
    }

    pub fn is_widened_from(&self, previous: &Self) -> bool {
        let role_widened = if self.role == previous.role {
            false
        } else {
            match (remote_role_rank(self.role), remote_role_rank(previous.role)) {
                (Some(next_rank), Some(prev_rank)) => next_rank > prev_rank,
                _ => true,
            }
        };
        if role_widened {
            return true;
        }
        !self
            .project_scope()
            .is_within_ceiling(&previous.project_scope())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetentionWindow {
    pub ws_min_available_seq: Option<u64>,
    pub ag_ui_min_global_seq: Option<u64>,
    pub computer_min_global_seq: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResyncReason {
    WsRetentionExceeded,
    AgUiRetentionExceeded,
    ComputerRetentionExceeded,
    PermissionScopeNarrowed,
    PermissionEpochChanged,
    ServerRequestedResync,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayPlan {
    pub ws_from_seq: Option<u64>,
    pub ag_ui_last_event_id: Option<String>,
    pub computer_last_event_id: Option<String>,
    pub resync_required: bool,
    pub resync_reasons: Vec<ResyncReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventCursorStore {
    ws_from_seq: Option<u64>,
    ag_ui_last_event_id: Option<AgUiCursor>,
    computer_last_event_id: Option<ComputerCursor>,
    scope: CursorScope,
    resync_required: bool,
    pending_resync_reasons: Vec<ResyncReason>,
}

impl EventCursorStore {
    pub fn new(scope: CursorScope) -> Self {
        Self {
            ws_from_seq: None,
            ag_ui_last_event_id: None,
            computer_last_event_id: None,
            scope,
            resync_required: false,
            pending_resync_reasons: Vec::new(),
        }
    }

    pub const fn ws_from_seq(&self) -> Option<u64> {
        self.ws_from_seq
    }

    pub const fn ag_ui_last_event_id(&self) -> Option<(u64, u64)> {
        match self.ag_ui_last_event_id {
            Some(c) => Some((c.run_seq, c.global_seq)),
            None => None,
        }
    }

    pub const fn computer_last_event_id(&self) -> Option<u64> {
        match self.computer_last_event_id {
            Some(c) => Some(c.global_seq),
            None => None,
        }
    }

    pub const fn scope(&self) -> &CursorScope {
        &self.scope
    }

    pub const fn is_resync_required(&self) -> bool {
        self.resync_required
    }

    pub fn commit_applied_cursor(
        &mut self,
        cursor: EventStreamCursor,
        applied_to_view: bool,
    ) -> Result<(), ContinuityError> {
        if !applied_to_view {
            return Err(ContinuityError::CursorNotApplied);
        }
        if self.resync_required {
            return Err(ContinuityError::ResyncRequired);
        }
        match cursor {
            EventStreamCursor::WsFromSeq(seq) => {
                if let Some(prev) = self.ws_from_seq
                    && seq < prev
                {
                    return Err(ContinuityError::CursorRegression);
                }
                self.ws_from_seq = Some(seq);
            }
            EventStreamCursor::AgUi {
                run_seq,
                global_seq,
            } => {
                if let Some(prev) = self.ag_ui_last_event_id
                    && (global_seq < prev.global_seq || run_seq < prev.run_seq)
                {
                    return Err(ContinuityError::CursorRegression);
                }
                self.ag_ui_last_event_id = Some(AgUiCursor {
                    run_seq,
                    global_seq,
                });
            }
            EventStreamCursor::Computer { global_seq } => {
                if let Some(prev) = self.computer_last_event_id
                    && global_seq < prev.global_seq
                {
                    return Err(ContinuityError::CursorRegression);
                }
                self.computer_last_event_id = Some(ComputerCursor { global_seq });
            }
        }
        Ok(())
    }

    pub fn commit_applied_cursor_for_project(
        &mut self,
        cursor: EventStreamCursor,
        project_id: &str,
        applied_to_view: bool,
    ) -> Result<(), ContinuityError> {
        if !self.scope.allows_project(project_id) {
            return Err(ContinuityError::ProjectOutOfScope);
        }
        self.commit_applied_cursor(cursor, applied_to_view)
    }

    pub fn filter_event_for_project(&self, project_id: &str) -> Result<(), ContinuityError> {
        if self.resync_required {
            return Err(ContinuityError::ResyncRequired);
        }
        if !self.scope.allows_project(project_id) {
            return Err(ContinuityError::ProjectOutOfScope);
        }
        Ok(())
    }

    fn push_resync_reason(&mut self, reason: ResyncReason) {
        if !self.pending_resync_reasons.contains(&reason) {
            self.pending_resync_reasons.push(reason);
        }
    }

    pub fn mark_resync_required(&mut self, reason: ResyncReason) {
        self.resync_required = true;
        self.push_resync_reason(reason);
        self.ws_from_seq = None;
        self.ag_ui_last_event_id = None;
        self.computer_last_event_id = None;
    }

    fn apply_permission_change_with_floor(
        &mut self,
        new_scope: CursorScope,
        min_epoch: u64,
    ) -> Result<bool, ContinuityError> {
        if self.scope.role != new_scope.role {
            match (
                remote_role_rank(self.scope.role),
                remote_role_rank(new_scope.role),
            ) {
                (Some(_), Some(_)) => {}
                _ => return Err(SecureError::AuthBindingMismatch("role").into()),
            }
        }
        let effective_epoch = self.scope.permission_epoch.max(min_epoch);
        if new_scope.permission_epoch < effective_epoch {
            return Err(SecureError::PermissionEpochMismatch.into());
        }
        if new_scope.permission_epoch == effective_epoch && new_scope.is_widened_from(&self.scope) {
            return Err(SecureError::PermissionEpochMismatch.into());
        }
        let narrowed = new_scope.is_narrowed_from(&self.scope);
        let epoch_changed = new_scope.permission_epoch != self.scope.permission_epoch;
        self.scope = new_scope;
        if narrowed {
            self.mark_resync_required(ResyncReason::PermissionScopeNarrowed);
            return Ok(true);
        }
        if epoch_changed {
            self.mark_resync_required(ResyncReason::PermissionEpochChanged);
            return Ok(true);
        }
        Ok(self.resync_required)
    }

    pub fn apply_permission_change(
        &mut self,
        new_scope: CursorScope,
    ) -> Result<bool, ContinuityError> {
        self.apply_permission_change_with_floor(new_scope, self.scope.permission_epoch)
    }

    pub fn plan_replay(&mut self, retention: &RetentionWindow) -> ReplayPlan {
        let mut retention_exceeded = false;
        if let (Some(cursor), Some(min_seq)) = (self.ws_from_seq, retention.ws_min_available_seq)
            && cursor < min_seq
        {
            self.push_resync_reason(ResyncReason::WsRetentionExceeded);
            retention_exceeded = true;
        }
        if let (Some(cursor), Some(min_global)) =
            (self.ag_ui_last_event_id, retention.ag_ui_min_global_seq)
            && cursor.global_seq < min_global
        {
            self.push_resync_reason(ResyncReason::AgUiRetentionExceeded);
            retention_exceeded = true;
        }
        if let (Some(cursor), Some(min_global)) = (
            self.computer_last_event_id,
            retention.computer_min_global_seq,
        ) && cursor.global_seq < min_global
        {
            self.push_resync_reason(ResyncReason::ComputerRetentionExceeded);
            retention_exceeded = true;
        }
        if retention_exceeded {
            self.resync_required = true;
            self.ws_from_seq = None;
            self.ag_ui_last_event_id = None;
            self.computer_last_event_id = None;
        }
        let resync_required = self.resync_required || !self.pending_resync_reasons.is_empty();
        if resync_required {
            return ReplayPlan {
                ws_from_seq: None,
                ag_ui_last_event_id: None,
                computer_last_event_id: None,
                resync_required: true,
                resync_reasons: self.pending_resync_reasons.clone(),
            };
        }
        ReplayPlan {
            ws_from_seq: self.ws_from_seq,
            ag_ui_last_event_id: self
                .ag_ui_last_event_id
                .map(AgUiCursor::format_last_event_id),
            computer_last_event_id: self
                .computer_last_event_id
                .map(ComputerCursor::format_last_event_id),
            resync_required: false,
            resync_reasons: Vec::new(),
        }
    }

    pub fn acknowledge_resync_snapshot(
        &mut self,
        ws_from_seq: Option<u64>,
        ag_ui_last_event_id: Option<AgUiCursor>,
        computer_last_event_id: Option<ComputerCursor>,
    ) {
        self.ws_from_seq = ws_from_seq;
        self.ag_ui_last_event_id = ag_ui_last_event_id;
        self.computer_last_event_id = computer_last_event_id;
        self.resync_required = false;
        self.pending_resync_reasons.clear();
    }

    pub fn wipe(&mut self) {
        self.ws_from_seq = None;
        self.ag_ui_last_event_id = None;
        self.computer_last_event_id = None;
        self.resync_required = true;
        self.pending_resync_reasons.clear();
    }
}

#[derive(Debug, Clone)]
pub struct RetryIdempotencyGuard {
    max_entries: usize,
    seen: BTreeSet<(BusinessWriteKind, String)>,
    order: VecDeque<(BusinessWriteKind, String)>,
}

impl Default for RetryIdempotencyGuard {
    fn default() -> Self {
        Self::new(MAX_IDEMPOTENCY_RETRY_KEYS)
    }
}

impl RetryIdempotencyGuard {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            seen: BTreeSet::new(),
            order: VecDeque::new(),
        }
    }

    pub fn validate_key(client_message_id: Option<&str>) -> Result<String, ContinuityError> {
        let Some(raw) = client_message_id else {
            return Err(ContinuityError::NonIdempotentRetryForbidden);
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed != raw {
            return Err(ContinuityError::NonIdempotentRetryForbidden);
        }
        validate_remote_identifier(trimmed, "clientMessageId")
            .map_err(|_| ContinuityError::NonIdempotentRetryForbidden)?;
        Ok(trimmed.to_owned())
    }

    pub fn check_auto_retry(
        &self,
        kind: BusinessWriteKind,
        client_message_id: Option<&str>,
    ) -> Result<String, ContinuityError> {
        if !kind.supports_server_idempotency() {
            return Err(ContinuityError::NonIdempotentRetryForbidden);
        }
        let key = Self::validate_key(client_message_id)?;
        if !self.seen.contains(&(kind, key.clone())) {
            return Err(ContinuityError::NonIdempotentRetryForbidden);
        }
        Ok(key)
    }

    pub fn register_first_attempt(
        &mut self,
        kind: BusinessWriteKind,
        client_message_id: &str,
    ) -> Result<bool, ContinuityError> {
        if !kind.supports_server_idempotency() {
            return Err(ContinuityError::NonIdempotentRetryForbidden);
        }
        let key = Self::validate_key(Some(client_message_id))?;
        let entry = (kind, key);
        if self.seen.contains(&entry) {
            return Ok(false);
        }
        if self.order.len() >= self.max_entries
            && let Some(evicted) = self.order.pop_front()
        {
            self.seen.remove(&evicted);
        }
        self.seen.insert(entry.clone());
        self.order.push_back(entry);
        Ok(true)
    }

    pub fn clear(&mut self) {
        self.seen.clear();
        self.order.clear();
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PathCandidate {
    pub path_id: String,
    pub transport: PhysicalTransport,
    pub claimed_ssid: Option<String>,
    pub observed_at_ms: u64,
    pub verified_at_ms: Option<u64>,
    pub host_key_verified: bool,
    pub noise_ik_verified: bool,
    pub handshake_hash: Option<[u8; REMOTE_HANDSHAKE_HASH_LEN]>,
    pub proof_seq: u64,
    pub host_key_epoch: u64,
    pub device_key_epoch: u64,
}

impl fmt::Debug for PathCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PathCandidate")
            .field("path_id", &self.path_id)
            .field("transport", &self.transport)
            .field("claimed_ssid", &self.claimed_ssid)
            .field("observed_at_ms", &self.observed_at_ms)
            .field("verified_at_ms", &self.verified_at_ms)
            .field("host_key_verified", &self.host_key_verified)
            .field("noise_ik_verified", &self.noise_ik_verified)
            .field(
                "handshake_hash",
                &self.handshake_hash.as_ref().map(|_| "[REDACTED]"),
            )
            .field("proof_seq", &self.proof_seq)
            .field("host_key_epoch", &self.host_key_epoch)
            .field("device_key_epoch", &self.device_key_epoch)
            .finish()
    }
}

pub struct CandidateStageRequest<'a> {
    pub path_id: &'a str,
    pub transport: PhysicalTransport,
    pub claimed_ssid: Option<&'a str>,
    pub device_key_epoch: u64,
    pub handshake_proof: &'a VerifiedNoiseHandshakeProof,
    pub observed_at_ms: u64,
    pub now_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationCutover {
    pub previous_generation: u64,
    pub new_generation: u64,
    pub previous_transport: Option<PhysicalTransport>,
    pub new_transport: PhysicalTransport,
    pub path_id: String,
}

#[derive(Clone)]
pub struct ClientContinuityEngine {
    host_id: String,
    device_id: String,
    policy: ContinuityPolicy,
    trust: DeviceTrustState,
    session: LogicalSessionState,
    active_path: Option<PathCandidate>,
    candidates: BTreeMap<String, PathCandidate>,
    handover: HandoverCoordinator,
    pin_store: HostKeyPinStore,
    rekey: RekeyState,
    cursors: EventCursorStore,
    retry_guard: RetryIdempotencyGuard,
    resume_ticket: Option<RemoteResumptionTicketEnvelope>,
    channels: SessionChannelState,
    lan_discovery_hints: Vec<String>,
    last_handshake_hash: Option<[u8; REMOTE_HANDSHAKE_HASH_LEN]>,
    evicted_max_proof_seq: u64,
    consumed_handshake_hashes: BTreeMap<[u8; REMOTE_HANDSHAKE_HASH_LEN], u64>,
    consumed_handshake_order: VecDeque<([u8; REMOTE_HANDSHAKE_HASH_LEN], u64)>,
    pending_resume_handshake_hash: Option<[u8; REMOTE_HANDSHAKE_HASH_LEN]>,
    pending_resume_ticket_id: Option<[u8; REMOTE_TICKET_ID_LEN]>,
    high_water_now_ms: u64,
}

impl fmt::Debug for ClientContinuityEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientContinuityEngine")
            .field("host_id", &self.host_id)
            .field("device_id", &self.device_id)
            .field("policy", &self.policy)
            .field("trust", &self.trust)
            .field("session", &self.session)
            .field("active_path", &self.active_path)
            .field("candidates", &self.candidates)
            .field("handover", &self.handover)
            .field("pin_store", &self.pin_store)
            .field("rekey", &self.rekey)
            .field("cursors", &self.cursors)
            .field("retry_guard", &self.retry_guard)
            .field("resume_ticket", &self.resume_ticket)
            .field("channels", &self.channels)
            .field("lan_discovery_hints", &self.lan_discovery_hints)
            .field(
                "last_handshake_hash",
                &self.last_handshake_hash.as_ref().map(|_| "[REDACTED]"),
            )
            .field("evicted_max_proof_seq", &self.evicted_max_proof_seq)
            .field(
                "consumed_handshake_count",
                &self.consumed_handshake_hashes.len(),
            )
            .field(
                "consumed_handshake_order_len",
                &self.consumed_handshake_order.len(),
            )
            .field(
                "pending_resume_handshake_hash",
                &self
                    .pending_resume_handshake_hash
                    .as_ref()
                    .map(|_| "[REDACTED]"),
            )
            .field(
                "pending_resume_ticket_id",
                &self.pending_resume_ticket_id.as_ref().map(|_| "[REDACTED]"),
            )
            .field("high_water_now_ms", &self.high_water_now_ms)
            .finish()
    }
}

impl ClientContinuityEngine {
    pub fn new(
        host_id: String,
        device_id: String,
        policy: ContinuityPolicy,
        pin_store: HostKeyPinStore,
        initial_trust: DeviceTrustState,
        initial_scope: CursorScope,
        now_ms: u64,
    ) -> Result<Self, ContinuityError> {
        validate_remote_identifier(&host_id, "hostId")?;
        validate_remote_identifier(&device_id, "deviceId")?;
        if let DeviceTrustState::Trusted {
            permission_epoch, ..
        } = initial_trust
            && initial_scope.permission_epoch != permission_epoch
        {
            return Err(SecureError::PermissionEpochMismatch.into());
        }
        Ok(Self {
            host_id,
            device_id,
            policy,
            trust: initial_trust,
            session: LogicalSessionState::Disconnected,
            active_path: None,
            candidates: BTreeMap::new(),
            handover: HandoverCoordinator::new(0),
            pin_store,
            rekey: RekeyState::new(now_ms),
            cursors: EventCursorStore::new(initial_scope),
            retry_guard: RetryIdempotencyGuard::default(),
            resume_ticket: None,
            channels: SessionChannelState::closed(),
            lan_discovery_hints: Vec::new(),
            last_handshake_hash: None,
            evicted_max_proof_seq: 0,
            consumed_handshake_hashes: BTreeMap::new(),
            consumed_handshake_order: VecDeque::new(),
            pending_resume_handshake_hash: None,
            pending_resume_ticket_id: None,
            high_water_now_ms: now_ms,
        })
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub const fn policy(&self) -> &ContinuityPolicy {
        &self.policy
    }

    pub const fn trust_state(&self) -> DeviceTrustState {
        self.trust
    }

    pub const fn session_state(&self) -> LogicalSessionState {
        self.session
    }

    pub fn active_transport(&self) -> Option<PhysicalTransport> {
        self.active_path.as_ref().map(|c| c.transport)
    }

    pub fn active_path_id(&self) -> Option<&str> {
        self.active_path.as_ref().map(|c| c.path_id.as_str())
    }

    pub const fn active_generation(&self) -> u64 {
        self.handover.active_generation()
    }

    pub const fn rekey_state(&self) -> &RekeyState {
        &self.rekey
    }

    pub const fn cursors(&self) -> &EventCursorStore {
        &self.cursors
    }

    pub const fn channels(&self) -> SessionChannelState {
        self.channels
    }

    pub const fn has_resume_ticket(&self) -> bool {
        self.resume_ticket.is_some()
    }

    pub fn set_channel_states(
        &mut self,
        channels: SessionChannelState,
    ) -> Result<(), ContinuityError> {
        self.ensure_trusted()?;
        if !matches!(self.session, LogicalSessionState::Active { .. }) {
            return Err(ContinuityError::SessionNotActive);
        }
        self.channels = channels;
        Ok(())
    }

    pub fn host_pin(&self) -> Option<&HostPin> {
        self.pin_store.get(&self.host_id)
    }

    pub fn apply_host_key_rotation(
        &mut self,
        cert: &HostKeyRotationCertificate,
    ) -> Result<HostPin, ContinuityError> {
        let next_pin = self.pin_store.apply_rotation(cert)?;
        if next_pin.host_id == self.host_id {
            self.candidates
                .retain(|_, candidate| candidate.host_key_epoch == next_pin.host_key_epoch);
            if self.resume_ticket.as_ref().is_some_and(|ticket| {
                ticket.host_id == self.host_id && ticket.host_key_epoch != next_pin.host_key_epoch
            }) {
                self.resume_ticket = None;
            }
            self.clear_pending_resume();
            let pre_rotation_active = self
                .active_path
                .as_ref()
                .is_some_and(|active| active.host_key_epoch != next_pin.host_key_epoch);
            if pre_rotation_active
                || matches!(
                    self.session,
                    LogicalSessionState::Active { .. } | LogicalSessionState::Handshaking
                )
            {
                self.active_path = None;
                self.channels = SessionChannelState::closed();
                let last_generation = self.handover.active_generation();
                self.session = if last_generation == 0 {
                    LogicalSessionState::Disconnected
                } else {
                    LogicalSessionState::Reconnecting { last_generation }
                };
            }
        }
        Ok(next_pin)
    }

    fn effective_now_ms(&mut self, now_ms: u64) -> u64 {
        let effective = now_ms.max(self.high_water_now_ms);
        self.high_water_now_ms = effective;
        effective
    }

    fn is_handshake_consumed(
        &self,
        hash: &[u8; REMOTE_HANDSHAKE_HASH_LEN],
        proof_seq: u64,
    ) -> bool {
        let matches_last = self
            .last_handshake_hash
            .as_ref()
            .is_some_and(|last| bool::from(last.ct_eq(hash)));
        proof_seq == 0
            || proof_seq <= self.evicted_max_proof_seq
            || matches_last
            || self.consumed_handshake_hashes.contains_key(hash)
    }

    fn record_consumed_handshake(&mut self, hash: [u8; REMOTE_HANDSHAKE_HASH_LEN], proof_seq: u64) {
        self.last_handshake_hash = Some(hash);
        if self.consumed_handshake_hashes.contains_key(&hash) {
            return;
        }
        if self.consumed_handshake_order.len() >= MAX_CONSUMED_HANDSHAKE_HASHES
            && let Some((evicted_hash, evicted_seq)) = self.consumed_handshake_order.pop_front()
        {
            self.consumed_handshake_hashes.remove(&evicted_hash);
            self.evicted_max_proof_seq = self.evicted_max_proof_seq.max(evicted_seq);
        }
        self.consumed_handshake_hashes.insert(hash, proof_seq);
        self.consumed_handshake_order.push_back((hash, proof_seq));
    }

    fn verify_handshake_proof(
        &self,
        proof: &VerifiedNoiseHandshakeProof,
        require_fresh_hash: bool,
    ) -> Result<(), ContinuityError> {
        if proof.host_id() != self.host_id {
            return Err(SecureError::HostKeyMismatch.into());
        }
        let hash_is_zero: bool = proof
            .handshake_hash()
            .ct_eq(&[0u8; REMOTE_HANDSHAKE_HASH_LEN])
            .into();
        if hash_is_zero {
            return Err(SecureError::HandshakeFailed.into());
        }
        self.pin_store.verify_discovered_host(
            proof.host_id(),
            proof.host_key_epoch(),
            proof.host_identity_pubkey(),
            proof.host_noise_pubkey(),
        )?;
        if require_fresh_hash
            && self.is_handshake_consumed(proof.handshake_hash(), proof.proof_seq())
        {
            return Err(SecureError::HandshakeFailed.into());
        }
        Ok(())
    }

    fn verify_verified_auth_ok(
        &self,
        verified_auth_ok: &VerifiedAuthOk,
        trusted_device_epoch: u64,
        require_fresh_hash: bool,
    ) -> Result<(), ContinuityError> {
        let auth_ok = verified_auth_ok.payload();
        auth_ok.validate()?;
        if verified_auth_ok.host_id() != self.host_id {
            return Err(SecureError::HostKeyMismatch.into());
        }
        if auth_ok.host_id != self.host_id {
            return Err(SecureError::AuthBindingMismatch("hostId").into());
        }
        if auth_ok.host_key_epoch != verified_auth_ok.host_key_epoch() {
            return Err(SecureError::AuthBindingMismatch("hostKeyEpoch").into());
        }
        if auth_ok.device_id != self.device_id {
            return Err(SecureError::AuthBindingMismatch("deviceId").into());
        }
        if auth_ok.device_key_epoch != trusted_device_epoch {
            return Err(SecureError::DeviceEpochMismatch.into());
        }
        let hash_is_zero: bool = verified_auth_ok
            .handshake_hash()
            .ct_eq(&[0u8; REMOTE_HANDSHAKE_HASH_LEN])
            .into();
        if hash_is_zero {
            return Err(SecureError::HandshakeFailed.into());
        }
        self.pin_store.verify_discovered_host(
            verified_auth_ok.host_id(),
            verified_auth_ok.host_key_epoch(),
            verified_auth_ok.host_identity_pubkey(),
            verified_auth_ok.host_noise_pubkey(),
        )?;
        if require_fresh_hash
            && self.is_handshake_consumed(
                verified_auth_ok.handshake_hash(),
                verified_auth_ok.proof_seq(),
            )
        {
            return Err(SecureError::HandshakeFailed.into());
        }
        Ok(())
    }

    fn clear_pending_resume(&mut self) {
        self.pending_resume_handshake_hash = None;
        self.pending_resume_ticket_id = None;
    }

    fn current_high_water_ms(&self) -> u64 {
        self.rekey.high_water_now_ms().max(self.high_water_now_ms)
    }

    fn validate_ticket_for_role(
        &self,
        ticket: &RemoteResumptionTicketEnvelope,
        expected_role: RemoteRole,
        effective_now_ms: u64,
        enforce_max_ttl: bool,
    ) -> Result<(), ContinuityError> {
        let (device_epoch, perm_epoch) = self.ensure_trusted()?;
        ticket.validate()?;
        let pin = self
            .pin_store
            .get(&self.host_id)
            .ok_or(SecureError::HostKeyMismatch)?;
        if ticket.host_id != self.host_id || ticket.host_key_epoch != pin.host_key_epoch {
            return Err(SecureError::TicketMismatch("host").into());
        }
        if ticket.device_id != self.device_id {
            return Err(SecureError::TicketMismatch("deviceId").into());
        }
        if ticket.device_key_epoch != device_epoch {
            return Err(SecureError::DeviceEpochMismatch.into());
        }
        if ticket.permission_epoch != perm_epoch {
            return Err(SecureError::PermissionEpochMismatch.into());
        }
        if ticket.role != expected_role {
            return Err(SecureError::TicketMismatch("role").into());
        }
        if ticket.expires_at_ms <= effective_now_ms {
            return Err(SecureError::TicketExpired.into());
        }
        if enforce_max_ttl
            && ticket.expires_at_ms.saturating_sub(effective_now_ms)
                > self.policy.resume_ticket_ttl_ms
        {
            return Err(SecureError::TicketInvalid.into());
        }
        Ok(())
    }

    fn validate_ticket_matches_current_state(
        &self,
        ticket: &RemoteResumptionTicketEnvelope,
        effective_now_ms: u64,
        enforce_max_ttl: bool,
    ) -> Result<(), ContinuityError> {
        self.validate_ticket_for_role(
            ticket,
            self.cursors.scope.role,
            effective_now_ms,
            enforce_max_ttl,
        )
    }

    fn resolve_auth_ok_scope(
        &self,
        verified_auth_ok: &VerifiedAuthOk,
        current_perm_epoch: u64,
    ) -> Result<CursorScope, ContinuityError> {
        let effective_role = narrowed_role(self.cursors.scope.role, verified_auth_ok.role())?;
        if let Some(ticket) = &verified_auth_ok.payload().resumption_ticket {
            if ticket.permission_epoch != current_perm_epoch {
                return Err(SecureError::PermissionEpochMismatch.into());
            }
            if ticket.role != effective_role || ticket.role != verified_auth_ok.role() {
                return Err(SecureError::TicketMismatch("role").into());
            }
        }
        let incoming_projects = ProjectAccessScope::from_parts(
            verified_auth_ok.allowed_project_ids().iter().cloned(),
            verified_auth_ok.project_scope_restricted(),
        );
        let effective_projects = self
            .cursors
            .scope
            .project_scope()
            .intersect(&incoming_projects);
        let (allowed_project_ids, project_scope_restricted) = match effective_projects {
            ProjectAccessScope::Unrestricted => (BTreeSet::new(), false),
            ProjectAccessScope::Allowlist(ids) => (ids, true),
        };
        Ok(CursorScope {
            permission_epoch: self.cursors.scope.permission_epoch,
            role: effective_role,
            allowed_project_ids,
            project_scope_restricted,
        })
    }

    fn apply_reconciled_scope(&mut self, new_scope: CursorScope) -> Result<(), ContinuityError> {
        if new_scope != self.cursors.scope {
            let next_role = new_scope.role;
            self.cursors.apply_permission_change(new_scope)?;
            if let Some(ticket) = &self.resume_ticket
                && ticket.role != next_role
            {
                self.resume_ticket = None;
            }
        }
        Ok(())
    }

    fn enforce_transport_policy(
        &self,
        transport: PhysicalTransport,
    ) -> Result<(), ContinuityError> {
        if transport == PhysicalTransport::LanDirect && !self.policy.lan_discovery_enabled() {
            return Err(ContinuityError::ClassBDisabled("lan_discovery"));
        }
        if transport == PhysicalTransport::DomesticP2p && !self.policy.p2p_preference_enabled() {
            return Err(ContinuityError::ClassBDisabled("p2p_preference"));
        }
        Ok(())
    }

    fn ensure_trusted(&self) -> Result<(u64, u64), ContinuityError> {
        match self.trust {
            DeviceTrustState::Trusted {
                device_key_epoch,
                permission_epoch,
            } => Ok((device_key_epoch, permission_epoch)),
            DeviceTrustState::Revoked { .. } => Err(SecureError::DeviceRevoked.into()),
            DeviceTrustState::Expired { .. } => Err(SecureError::DeviceExpired.into()),
        }
    }

    pub fn expire_device_trust(&mut self, now_ms: u64) {
        if matches!(self.trust, DeviceTrustState::Trusted { .. }) {
            self.trust = DeviceTrustState::Expired {
                expired_at_ms: now_ms,
            };
            self.session = LogicalSessionState::Terminated;
            self.active_path = None;
            self.candidates.clear();
            self.resume_ticket = None;
            self.clear_pending_resume();
            self.channels = SessionChannelState::closed();
            self.cursors.wipe();
            self.retry_guard.clear();
        }
    }

    pub fn begin_handshake(&mut self, mode: HostMode) -> Result<(), ContinuityError> {
        check_host_mode_allows_remote(mode)?;
        self.ensure_trusted()?;
        if matches!(
            self.session,
            LogicalSessionState::Aborted | LogicalSessionState::Terminated
        ) {
            return Err(ContinuityError::ReconnectNotAllowed);
        }
        self.clear_pending_resume();
        self.session = LogicalSessionState::Handshaking;
        Ok(())
    }

    pub fn fail_closed_on_negotiation_error(&mut self) {
        if matches!(self.session, LogicalSessionState::Handshaking) {
            let last_generation = self.handover.active_generation();
            self.session = if last_generation == 0 {
                LogicalSessionState::Disconnected
            } else {
                LogicalSessionState::Reconnecting { last_generation }
            };
            self.clear_pending_resume();
            self.channels = SessionChannelState::closed();
        }
    }

    pub fn record_disconnect_and_close(
        &mut self,
        cause: DisconnectCause,
        now_ms: u64,
        transports: &mut [&mut SecureTransport],
    ) -> DisconnectOutcome {
        for transport in transports {
            transport.close();
        }
        self.record_disconnect(cause, now_ms)
    }

    pub fn record_disconnect(&mut self, cause: DisconnectCause, now_ms: u64) -> DisconnectOutcome {
        let _ = self.effective_now_ms(now_ms);
        if matches!(
            self.trust,
            DeviceTrustState::Revoked { .. } | DeviceTrustState::Expired { .. }
        ) || self.session == LogicalSessionState::Terminated
        {
            self.session = LogicalSessionState::Terminated;
            self.active_path = None;
            self.candidates.clear();
            self.resume_ticket = None;
            self.clear_pending_resume();
            self.channels = SessionChannelState::closed();
            self.cursors.wipe();
            self.retry_guard.clear();
            self.lan_discovery_hints.clear();
            return DisconnectOutcome {
                preserve_device_trust: false,
                preserve_server_work: false,
                call_disconnect_and_hold: true,
                call_af_abort: false,
                fast_reconnect_allowed: false,
                resume_tickets_wiped: true,
                cursors_wiped: true,
            };
        }
        match cause {
            DisconnectCause::TransportLost => {
                if self.session == LogicalSessionState::Aborted {
                    self.active_path = None;
                    self.candidates.clear();
                    self.resume_ticket = None;
                    self.clear_pending_resume();
                    self.channels = SessionChannelState::closed();
                    return DisconnectOutcome {
                        preserve_device_trust: true,
                        preserve_server_work: false,
                        call_disconnect_and_hold: false,
                        call_af_abort: false,
                        fast_reconnect_allowed: false,
                        resume_tickets_wiped: true,
                        cursors_wiped: false,
                    };
                }
                let last_generation = self.handover.active_generation();
                self.active_path = None;
                self.clear_pending_resume();
                self.channels = SessionChannelState::closed();
                if matches!(
                    self.session,
                    LogicalSessionState::Active { .. }
                        | LogicalSessionState::Handshaking
                        | LogicalSessionState::Reconnecting { .. }
                ) {
                    self.session = LogicalSessionState::Reconnecting { last_generation };
                }
                DisconnectOutcome {
                    preserve_device_trust: true,
                    preserve_server_work: true,
                    call_disconnect_and_hold: false,
                    call_af_abort: false,
                    fast_reconnect_allowed: true,
                    resume_tickets_wiped: false,
                    cursors_wiped: false,
                }
            }
            DisconnectCause::DeviceRevoked => {
                self.trust = DeviceTrustState::Revoked {
                    revoked_at_ms: now_ms,
                };
                self.session = LogicalSessionState::Terminated;
                self.active_path = None;
                self.candidates.clear();
                self.resume_ticket = None;
                self.clear_pending_resume();
                self.channels = SessionChannelState::closed();
                self.cursors.wipe();
                self.retry_guard.clear();
                self.lan_discovery_hints.clear();
                DisconnectOutcome {
                    preserve_device_trust: false,
                    preserve_server_work: false,
                    call_disconnect_and_hold: true,
                    call_af_abort: false,
                    fast_reconnect_allowed: false,
                    resume_tickets_wiped: true,
                    cursors_wiped: true,
                }
            }
            DisconnectCause::UserAbort => {
                self.session = LogicalSessionState::Aborted;
                self.active_path = None;
                self.candidates.clear();
                self.resume_ticket = None;
                self.clear_pending_resume();
                self.channels = SessionChannelState::closed();
                DisconnectOutcome {
                    preserve_device_trust: true,
                    preserve_server_work: false,
                    call_disconnect_and_hold: false,
                    call_af_abort: true,
                    fast_reconnect_allowed: false,
                    resume_tickets_wiped: true,
                    cursors_wiped: false,
                }
            }
        }
    }

    pub fn register_lan_discovery_hint(
        &mut self,
        endpoint_hint: String,
    ) -> Result<(), ContinuityError> {
        self.ensure_trusted()?;
        if !self.policy.lan_discovery_enabled() {
            return Err(ContinuityError::ClassBDisabled("lan_discovery"));
        }
        self.lan_discovery_hints.push(endpoint_hint);
        Ok(())
    }

    pub fn lan_discovery_hints(&self) -> &[String] {
        &self.lan_discovery_hints
    }

    pub fn activate_initial_connection(
        &mut self,
        host_mode: HostMode,
        path_id: &str,
        transport: PhysicalTransport,
        verified_auth_ok: &VerifiedAuthOk,
        now_ms: u64,
    ) -> Result<GenerationCutover, ContinuityError> {
        check_host_mode_allows_remote(host_mode)?;
        validate_remote_identifier(path_id, "pathId")?;
        let (trusted_device_epoch, current_perm_epoch) = self.ensure_trusted()?;
        if !matches!(
            self.session,
            LogicalSessionState::Disconnected
                | LogicalSessionState::Handshaking
                | LogicalSessionState::Reconnecting { .. }
        ) {
            return Err(ContinuityError::ReconnectNotAllowed);
        }
        let high_water = self.current_high_water_ms();
        if now_ms < high_water {
            return Err(ContinuityError::RekeyRequired(RekeyReason::ClockRollback {
                observed_ms: now_ms,
                high_water_ms: high_water,
            }));
        }
        self.verify_verified_auth_ok(verified_auth_ok, trusted_device_epoch, true)?;
        let previous_generation = self.handover.active_generation();
        let next_generation = verified_auth_ok.connection_generation();
        if next_generation <= previous_generation {
            return Err(SecureError::StaleGeneration.into());
        }
        self.enforce_transport_policy(transport)?;
        if transport == PhysicalTransport::LanDirect && self.policy.lan_stability_dwell_ms > 0 {
            return Err(ContinuityError::LanDwellNotElapsed {
                elapsed_ms: 0,
                required_ms: self.policy.lan_stability_dwell_ms,
            });
        }
        let new_scope = self.resolve_auth_ok_scope(verified_auth_ok, current_perm_epoch)?;
        let candidate_now_ms = now_ms.max(self.high_water_now_ms);
        if let Some(ticket) = &verified_auth_ok.payload().resumption_ticket {
            self.validate_ticket_for_role(ticket, new_scope.role, candidate_now_ms, true)?;
        }
        let active_generation = self
            .handover
            .activate_candidate(previous_generation, next_generation)?;
        self.apply_reconciled_scope(new_scope)?;
        let effective_now_ms = self.effective_now_ms(now_ms);
        if let Some(ticket) = &verified_auth_ok.payload().resumption_ticket {
            self.resume_ticket = Some(ticket.clone());
        } else if previous_generation > 0 {
            self.resume_ticket = None;
        }
        let handshake_hash = *verified_auth_ok.handshake_hash();
        let proof_seq = verified_auth_ok.proof_seq();
        let promoted = PathCandidate {
            path_id: path_id.to_owned(),
            transport,
            claimed_ssid: None,
            observed_at_ms: effective_now_ms,
            verified_at_ms: Some(effective_now_ms),
            host_key_verified: true,
            noise_ik_verified: true,
            handshake_hash: Some(handshake_hash),
            proof_seq,
            host_key_epoch: verified_auth_ok.host_key_epoch(),
            device_key_epoch: trusted_device_epoch,
        };
        self.active_path = Some(promoted);
        self.record_consumed_handshake(handshake_hash, proof_seq);
        self.clear_pending_resume();
        self.session = LogicalSessionState::Active {
            generation: active_generation,
        };
        self.rekey.mark_rekey_completed(effective_now_ms);
        self.channels = SessionChannelState {
            e2ee_open: true,
            ws_open: true,
            sse_open: true,
            live_surface_open: true,
        };
        Ok(GenerationCutover {
            previous_generation,
            new_generation: active_generation,
            previous_transport: None,
            new_transport: transport,
            path_id: path_id.to_owned(),
        })
    }

    pub fn stage_verified_candidate(
        &mut self,
        host_mode: HostMode,
        req: CandidateStageRequest<'_>,
    ) -> Result<(), ContinuityError> {
        check_host_mode_allows_remote(host_mode)?;
        validate_remote_identifier(req.path_id, "pathId")?;
        let (trusted_device_epoch, _) = self.ensure_trusted()?;
        let high_water = self.current_high_water_ms();
        if req.now_ms < high_water {
            return Err(ContinuityError::RekeyRequired(RekeyReason::ClockRollback {
                observed_ms: req.now_ms,
                high_water_ms: high_water,
            }));
        }
        self.verify_handshake_proof(req.handshake_proof, true)?;
        if req.device_key_epoch != trusted_device_epoch {
            return Err(SecureError::DeviceEpochMismatch.into());
        }
        let effective_now_ms = self.effective_now_ms(req.now_ms);
        let candidate = PathCandidate {
            path_id: req.path_id.to_owned(),
            transport: req.transport,
            claimed_ssid: req.claimed_ssid.map(str::to_owned),
            observed_at_ms: req.observed_at_ms,
            verified_at_ms: Some(effective_now_ms),
            host_key_verified: true,
            noise_ik_verified: true,
            handshake_hash: Some(*req.handshake_proof.handshake_hash()),
            proof_seq: req.handshake_proof.proof_seq(),
            host_key_epoch: req.handshake_proof.host_key_epoch(),
            device_key_epoch: req.device_key_epoch,
        };
        self.candidates.insert(req.path_id.to_owned(), candidate);
        Ok(())
    }

    pub fn is_candidate_ready_for_cutover(
        &self,
        path_id: &str,
        now_ms: u64,
    ) -> Result<bool, ContinuityError> {
        let (trusted_device_epoch, _) = self.ensure_trusted()?;
        let candidate = self
            .candidates
            .get(path_id)
            .ok_or(ContinuityError::CandidateNotFound)?;
        let Some(candidate_hash) = candidate.handshake_hash else {
            return Err(ContinuityError::CandidateNotVerified);
        };
        if !candidate.host_key_verified || !candidate.noise_ik_verified {
            return Err(ContinuityError::CandidateNotVerified);
        }
        if self.is_handshake_consumed(&candidate_hash, candidate.proof_seq) {
            return Ok(false);
        }
        let pin = self
            .pin_store
            .get(&self.host_id)
            .ok_or(SecureError::HostKeyMismatch)?;
        if candidate.host_key_epoch < pin.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade.into());
        }
        if candidate.host_key_epoch != pin.host_key_epoch {
            return Err(SecureError::HostKeyMismatch.into());
        }
        if candidate.device_key_epoch != trusted_device_epoch {
            return Err(SecureError::DeviceEpochMismatch.into());
        }
        self.enforce_transport_policy(candidate.transport)?;
        if candidate.transport == PhysicalTransport::LanDirect {
            let verified_at = candidate
                .verified_at_ms
                .ok_or(ContinuityError::CandidateNotVerified)?;
            if now_ms < verified_at {
                return Ok(false);
            }
            let elapsed_ms = now_ms.saturating_sub(verified_at);
            return Ok(elapsed_ms >= self.policy.lan_stability_dwell_ms);
        }
        Ok(true)
    }

    pub fn select_best_ready_path(&self, now_ms: u64) -> Option<&str> {
        let mut best: Option<(&PathCandidate, u8)> = None;
        for candidate in self.candidates.values() {
            if self.policy.class_b_disabled && candidate.transport != PhysicalTransport::SeoulRelay
            {
                continue;
            }
            if !matches!(
                self.is_candidate_ready_for_cutover(&candidate.path_id, now_ms),
                Ok(true)
            ) {
                continue;
            }
            let rank = candidate.transport.preference_rank();
            let replace = match best {
                None => true,
                Some((prev, prev_rank)) => {
                    rank < prev_rank
                        || (rank == prev_rank && candidate.verified_at_ms < prev.verified_at_ms)
                }
            };
            if replace {
                best = Some((candidate, rank));
            }
        }
        best.map(|(c, _)| c.path_id.as_str())
    }

    pub fn cutover_to_candidate(
        &mut self,
        host_mode: HostMode,
        path_id: &str,
        verified_auth_ok: &VerifiedAuthOk,
        now_ms: u64,
    ) -> Result<GenerationCutover, ContinuityError> {
        check_host_mode_allows_remote(host_mode)?;
        let (trusted_device_epoch, current_perm_epoch) = self.ensure_trusted()?;
        if !matches!(self.session, LogicalSessionState::Active { .. }) {
            return Err(ContinuityError::ReconnectNotAllowed);
        }
        let high_water = self.current_high_water_ms();
        if now_ms < high_water {
            return Err(ContinuityError::RekeyRequired(RekeyReason::ClockRollback {
                observed_ms: now_ms,
                high_water_ms: high_water,
            }));
        }
        self.verify_verified_auth_ok(verified_auth_ok, trusted_device_epoch, true)?;
        let candidate = self
            .candidates
            .get(path_id)
            .ok_or(ContinuityError::CandidateNotFound)?;
        let Some(candidate_hash) = candidate.handshake_hash else {
            return Err(ContinuityError::CandidateNotVerified);
        };
        if !candidate.host_key_verified || !candidate.noise_ik_verified {
            return Err(ContinuityError::CandidateNotVerified);
        }
        let auth_hash_match: bool = verified_auth_ok
            .handshake_hash()
            .ct_eq(&candidate_hash)
            .into();
        if !auth_hash_match || verified_auth_ok.proof_seq() != candidate.proof_seq {
            return Err(SecureError::HandshakeFailed.into());
        }
        if self.is_handshake_consumed(&candidate_hash, candidate.proof_seq) {
            return Err(SecureError::HandshakeFailed.into());
        }
        let pin = self
            .pin_store
            .get(&self.host_id)
            .ok_or(SecureError::HostKeyMismatch)?;
        if candidate.host_key_epoch < pin.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade.into());
        }
        if candidate.host_key_epoch != pin.host_key_epoch {
            return Err(SecureError::HostKeyMismatch.into());
        }
        if candidate.device_key_epoch != trusted_device_epoch {
            return Err(SecureError::DeviceEpochMismatch.into());
        }
        self.enforce_transport_policy(candidate.transport)?;
        if candidate.transport == PhysicalTransport::LanDirect {
            let verified_at = candidate
                .verified_at_ms
                .ok_or(ContinuityError::CandidateNotVerified)?;
            let elapsed_ms = now_ms.saturating_sub(verified_at);
            if now_ms < verified_at || elapsed_ms < self.policy.lan_stability_dwell_ms {
                return Err(ContinuityError::LanDwellNotElapsed {
                    elapsed_ms,
                    required_ms: self.policy.lan_stability_dwell_ms,
                });
            }
        }
        let previous_generation = self.handover.active_generation();
        let next_generation = verified_auth_ok.connection_generation();
        if next_generation <= previous_generation {
            return Err(SecureError::StaleGeneration.into());
        }
        let new_scope = self.resolve_auth_ok_scope(verified_auth_ok, current_perm_epoch)?;
        let candidate_now_ms = now_ms.max(self.high_water_now_ms);
        if let Some(ticket) = &verified_auth_ok.payload().resumption_ticket {
            self.validate_ticket_for_role(ticket, new_scope.role, candidate_now_ms, true)?;
        }
        let active_generation = self
            .handover
            .activate_candidate(previous_generation, next_generation)?;
        self.apply_reconciled_scope(new_scope)?;
        let promoted = self
            .candidates
            .remove(path_id)
            .ok_or(ContinuityError::CandidateNotFound)?;
        let previous_transport = self.active_path.as_ref().map(|c| c.transport);
        let new_transport = promoted.transport;
        self.record_consumed_handshake(candidate_hash, promoted.proof_seq);
        self.clear_pending_resume();
        self.active_path = Some(promoted);
        self.session = LogicalSessionState::Active {
            generation: active_generation,
        };
        let effective_now_ms = self.effective_now_ms(now_ms);
        self.rekey.mark_rekey_completed(effective_now_ms);
        self.channels = SessionChannelState {
            e2ee_open: true,
            ws_open: true,
            sse_open: true,
            live_surface_open: true,
        };
        Ok(GenerationCutover {
            previous_generation,
            new_generation: active_generation,
            previous_transport,
            new_transport,
            path_id: path_id.to_owned(),
        })
    }

    pub fn store_resume_ticket(
        &mut self,
        ticket: RemoteResumptionTicketEnvelope,
        now_ms: u64,
    ) -> Result<(), ContinuityError> {
        let effective_now_ms = self.effective_now_ms(now_ms);
        self.validate_ticket_matches_current_state(&ticket, effective_now_ms, true)?;
        self.resume_ticket = Some(ticket);
        Ok(())
    }

    pub fn begin_resume_handshake(
        &mut self,
        host_mode: HostMode,
        device_noise: &NoiseStaticKeypair,
        now_ms: u64,
    ) -> Result<(NoiseInitiator, Vec<u8>), ContinuityError> {
        check_host_mode_allows_remote(host_mode)?;
        self.ensure_trusted()?;
        if !matches!(
            self.session,
            LogicalSessionState::Reconnecting { .. } | LogicalSessionState::Disconnected
        ) {
            return Err(ContinuityError::ReconnectNotAllowed);
        }
        let effective_now_ms = self.effective_now_ms(now_ms);
        let ticket = self
            .resume_ticket
            .clone()
            .ok_or(ContinuityError::ResumeTicketMissing)?;
        if let Err(err) =
            self.validate_ticket_matches_current_state(&ticket, effective_now_ms, false)
        {
            self.resume_ticket = None;
            return Err(err);
        }
        let host_pin = self
            .pin_store
            .get(&self.host_id)
            .ok_or(SecureError::HostKeyMismatch)?
            .clone();
        let mut initiator = NoiseInitiator::new(device_noise, host_pin)?;
        let msg1 = initiator.write_msg1()?;
        self.clear_pending_resume();
        self.session = LogicalSessionState::Handshaking;
        Ok((initiator, msg1))
    }

    pub fn build_resume_payload(
        &mut self,
        host_mode: HostMode,
        device_identity: &IdentityKeypair,
        handshake_proof: &VerifiedNoiseHandshakeProof,
        last_client_seq: u64,
        last_server_seq: u64,
        now_ms: u64,
    ) -> Result<RemoteResumePayload, ContinuityError> {
        check_host_mode_allows_remote(host_mode)?;
        let (device_epoch, perm_epoch) = self.ensure_trusted()?;
        if !matches!(self.session, LogicalSessionState::Handshaking) {
            return Err(ContinuityError::ReconnectNotAllowed);
        }
        let effective_now_ms = self.effective_now_ms(now_ms);
        self.verify_handshake_proof(handshake_proof, true)?;
        let pin_epoch = self
            .pin_store
            .get(&self.host_id)
            .ok_or(SecureError::HostKeyMismatch)?
            .host_key_epoch;
        if handshake_proof.host_id() != self.host_id
            || handshake_proof.host_key_epoch() != pin_epoch
        {
            return Err(SecureError::HostKeyMismatch.into());
        }
        let ticket = self
            .resume_ticket
            .clone()
            .ok_or(ContinuityError::ResumeTicketMissing)?;
        if let Err(err) =
            self.validate_ticket_matches_current_state(&ticket, effective_now_ms, false)
        {
            self.resume_ticket = None;
            return Err(err);
        }
        let ticket_id = *ticket.ticket_id.as_bytes();
        let mut payload = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch: pin_epoch,
            device_id: self.device_id.clone(),
            device_key_epoch: device_epoch,
            permission_epoch: perm_epoch,
            role: self.cursors.scope.role,
            ticket,
            last_client_seq,
            last_server_seq,
            noise_handshake_hash: RedactedArray(*handshake_proof.handshake_hash()),
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = resume_signing_transcript(&payload)?;
        payload.signature = RedactedBytes(device_identity.sign(&transcript)?.to_vec());
        self.pending_resume_handshake_hash = Some(*handshake_proof.handshake_hash());
        self.pending_resume_ticket_id = Some(ticket_id);
        Ok(payload)
    }

    pub fn complete_resume_cutover(
        &mut self,
        host_mode: HostMode,
        path_id: &str,
        transport: PhysicalTransport,
        handshake_proof: &VerifiedNoiseHandshakeProof,
        verified_resume_ok: &VerifiedResumeOk,
        now_ms: u64,
    ) -> Result<GenerationCutover, ContinuityError> {
        check_host_mode_allows_remote(host_mode)?;
        validate_remote_identifier(path_id, "pathId")?;
        let (device_epoch, _) = self.ensure_trusted()?;
        if !matches!(self.session, LogicalSessionState::Handshaking) {
            return Err(ContinuityError::ReconnectNotAllowed);
        }
        let effective_now_ms = self.effective_now_ms(now_ms);
        self.verify_handshake_proof(handshake_proof, true)?;
        let handshake_hash = *handshake_proof.handshake_hash();
        let proof_seq = handshake_proof.proof_seq();
        let Some(pending_hash) = self.pending_resume_handshake_hash else {
            return Err(SecureError::HandshakeFailed.into());
        };
        let pending_hash_eq: bool = pending_hash.ct_eq(&handshake_hash).into();
        if !pending_hash_eq {
            return Err(SecureError::HandshakeFailed.into());
        }
        let Some(pending_ticket_id) = self.pending_resume_ticket_id else {
            return Err(SecureError::TicketInvalid.into());
        };
        let ok_hash_eq: bool = verified_resume_ok
            .handshake_hash()
            .ct_eq(&handshake_hash)
            .into();
        if !ok_hash_eq {
            return Err(SecureError::HandshakeFailed.into());
        }
        let ok_ticket_eq: bool = verified_resume_ok
            .resumed_ticket_id()
            .ct_eq(&pending_ticket_id)
            .into();
        if !ok_ticket_eq {
            return Err(SecureError::TicketMismatch("ticketId").into());
        }
        self.enforce_transport_policy(transport)?;
        let pin = self
            .pin_store
            .get(&self.host_id)
            .ok_or(SecureError::HostKeyMismatch)?;
        let pin_epoch = pin.host_key_epoch;
        let ok_host_key_eq: bool = verified_resume_ok
            .host_noise_pubkey()
            .ct_eq(&pin.noise_static_public_key)
            .into();
        if !ok_host_key_eq {
            return Err(SecureError::HostKeyMismatch.into());
        }
        let consumed = self
            .resume_ticket
            .clone()
            .ok_or(ContinuityError::ResumeTicketMissing)?;
        let pending_ticket_eq: bool = pending_ticket_id
            .ct_eq(consumed.ticket_id.as_bytes())
            .into();
        if !pending_ticket_eq {
            return Err(SecureError::TicketMismatch("ticketId").into());
        }
        if let Err(err) =
            self.validate_ticket_matches_current_state(&consumed, effective_now_ms, false)
        {
            self.resume_ticket = None;
            return Err(err);
        }
        let resume_ok = verified_resume_ok.payload();
        resume_ok.validate()?;
        let previous_generation = self.handover.active_generation();
        if resume_ok.connection_generation <= previous_generation {
            return Err(SecureError::StaleGeneration.into());
        }
        let same_ticket_id: bool = resume_ok
            .next_ticket
            .ticket_id
            .as_bytes()
            .ct_eq(consumed.ticket_id.as_bytes())
            .into();
        if same_ticket_id {
            return Err(SecureError::TicketReplayed.into());
        }
        self.validate_ticket_matches_current_state(&resume_ok.next_ticket, effective_now_ms, true)?;
        let promoted = if transport == PhysicalTransport::LanDirect {
            let Some(candidate) = self.candidates.get(path_id) else {
                return Err(ContinuityError::LanDwellNotElapsed {
                    elapsed_ms: 0,
                    required_ms: self.policy.lan_stability_dwell_ms,
                });
            };
            let candidate_hash_eq = candidate
                .handshake_hash
                .as_ref()
                .is_some_and(|h| bool::from(h.ct_eq(&handshake_hash)));
            if candidate.transport != PhysicalTransport::LanDirect
                || !candidate.host_key_verified
                || !candidate.noise_ik_verified
                || !candidate_hash_eq
                || candidate.proof_seq != proof_seq
            {
                return Err(ContinuityError::CandidateNotVerified);
            }
            if candidate.host_key_epoch < pin_epoch {
                return Err(SecureError::HostEpochDowngrade.into());
            }
            if candidate.host_key_epoch != pin_epoch {
                return Err(SecureError::HostKeyMismatch.into());
            }
            if candidate.device_key_epoch != device_epoch {
                return Err(SecureError::DeviceEpochMismatch.into());
            }
            let verified_at = candidate
                .verified_at_ms
                .ok_or(ContinuityError::CandidateNotVerified)?;
            let elapsed_ms = now_ms.saturating_sub(verified_at);
            if now_ms < verified_at || elapsed_ms < self.policy.lan_stability_dwell_ms {
                return Err(ContinuityError::LanDwellNotElapsed {
                    elapsed_ms,
                    required_ms: self.policy.lan_stability_dwell_ms,
                });
            }
            self.candidates
                .remove(path_id)
                .ok_or(ContinuityError::CandidateNotFound)?
        } else {
            self.candidates.remove(path_id);
            PathCandidate {
                path_id: path_id.to_owned(),
                transport,
                claimed_ssid: None,
                observed_at_ms: effective_now_ms,
                verified_at_ms: Some(effective_now_ms),
                host_key_verified: true,
                noise_ik_verified: true,
                handshake_hash: Some(handshake_hash),
                proof_seq,
                host_key_epoch: pin_epoch,
                device_key_epoch: device_epoch,
            }
        };
        let active_generation = self
            .handover
            .activate_candidate(previous_generation, resume_ok.connection_generation)?;
        self.resume_ticket = Some(resume_ok.next_ticket.clone());
        if resume_ok.resync_required {
            self.cursors
                .mark_resync_required(ResyncReason::ServerRequestedResync);
        }
        let previous_transport = self.active_path.as_ref().map(|c| c.transport);
        self.record_consumed_handshake(handshake_hash, proof_seq);
        self.clear_pending_resume();
        self.active_path = Some(promoted);
        self.session = LogicalSessionState::Active {
            generation: active_generation,
        };
        self.rekey.mark_rekey_completed(effective_now_ms);
        self.channels = SessionChannelState {
            e2ee_open: true,
            ws_open: true,
            sse_open: true,
            live_surface_open: true,
        };
        Ok(GenerationCutover {
            previous_generation,
            new_generation: active_generation,
            previous_transport,
            new_transport: transport,
            path_id: path_id.to_owned(),
        })
    }

    pub fn is_authenticated_business_write_allowed(&self) -> bool {
        matches!(self.session, LogicalSessionState::Active { .. })
            && matches!(self.trust, DeviceTrustState::Trusted { .. })
            && is_interactive_write_role(self.cursors.scope.role)
    }

    pub const fn is_0rtt_business_write_forbidden(&self) -> bool {
        true
    }

    pub fn authorize_business_write(
        &mut self,
        kind: BusinessWriteKind,
        generation: u64,
        client_message_id: Option<&str>,
        is_auto_retry: bool,
        now_ms: u64,
    ) -> Result<(), ContinuityError> {
        self.ensure_trusted()?;
        let active_generation = match self.session {
            LogicalSessionState::Active { generation } => generation,
            LogicalSessionState::Handshaking | LogicalSessionState::Reconnecting { .. } => {
                return Err(ContinuityError::ZeroRttWriteForbidden(kind));
            }
            LogicalSessionState::Disconnected
            | LogicalSessionState::Aborted
            | LogicalSessionState::Terminated => {
                return Err(ContinuityError::SessionNotActive);
            }
        };
        if !self.handover.is_write_allowed(generation) || generation != active_generation {
            return Err(SecureError::StaleGeneration.into());
        }
        if !is_interactive_write_role(self.cursors.scope.role) {
            return Err(ContinuityError::RoleWriteForbidden(self.cursors.scope.role));
        }
        let _ = self.effective_now_ms(now_ms);
        if let Some(reason) = self.rekey.check(now_ms, &self.policy) {
            return Err(ContinuityError::RekeyRequired(reason));
        }
        if is_auto_retry {
            self.retry_guard.check_auto_retry(kind, client_message_id)?;
        } else if let Some(key) = client_message_id
            && kind.supports_server_idempotency()
        {
            let inserted = self.retry_guard.register_first_attempt(kind, key)?;
            if !inserted {
                return Err(ContinuityError::NonIdempotentRetryForbidden);
            }
        }
        Ok(())
    }

    pub fn record_bytes_sent(&mut self, bytes: u64, now_ms: u64) -> Option<RekeyReason> {
        let _ = self.effective_now_ms(now_ms);
        self.rekey.record_sent(bytes, now_ms, &self.policy)
    }

    pub fn record_bytes_received(&mut self, bytes: u64, now_ms: u64) -> Option<RekeyReason> {
        let _ = self.effective_now_ms(now_ms);
        self.rekey.record_received(bytes, now_ms, &self.policy)
    }

    pub fn check_rekey_required(&mut self, now_ms: u64) -> Option<RekeyReason> {
        let _ = self.effective_now_ms(now_ms);
        self.rekey.check(now_ms, &self.policy)
    }

    pub fn complete_rekey(
        &mut self,
        verified_auth_ok: &VerifiedAuthOk,
        now_ms: u64,
    ) -> Result<(), ContinuityError> {
        let (trusted_device_epoch, current_perm_epoch) = self.ensure_trusted()?;
        let active_generation = match self.session {
            LogicalSessionState::Active { generation } => generation,
            _ => return Err(ContinuityError::SessionNotActive),
        };
        let high_water = self.current_high_water_ms();
        if now_ms < high_water {
            return Err(ContinuityError::RekeyRequired(RekeyReason::ClockRollback {
                observed_ms: now_ms,
                high_water_ms: high_water,
            }));
        }
        self.verify_verified_auth_ok(verified_auth_ok, trusted_device_epoch, true)?;
        let next_generation = verified_auth_ok.connection_generation();
        if next_generation < active_generation || !self.handover.is_write_allowed(active_generation)
        {
            return Err(SecureError::StaleGeneration.into());
        }
        let new_scope = self.resolve_auth_ok_scope(verified_auth_ok, current_perm_epoch)?;
        let candidate_now_ms = now_ms.max(self.high_water_now_ms);
        if let Some(ticket) = &verified_auth_ok.payload().resumption_ticket {
            self.validate_ticket_for_role(ticket, new_scope.role, candidate_now_ms, true)?;
        }
        let updated_generation = if next_generation > active_generation {
            self.handover
                .activate_candidate(active_generation, next_generation)?
        } else {
            active_generation
        };
        self.apply_reconciled_scope(new_scope)?;
        let handshake_hash = *verified_auth_ok.handshake_hash();
        let proof_seq = verified_auth_ok.proof_seq();
        self.record_consumed_handshake(handshake_hash, proof_seq);
        let effective_now_ms = self.effective_now_ms(now_ms);
        self.session = LogicalSessionState::Active {
            generation: updated_generation,
        };
        if let Some(active) = self.active_path.as_mut() {
            active.handshake_hash = Some(handshake_hash);
            active.proof_seq = proof_seq;
            active.verified_at_ms = Some(effective_now_ms);
        }
        self.rekey.mark_rekey_completed(effective_now_ms);
        Ok(())
    }

    fn ensure_cursor_generation(&self, connection_generation: u64) -> Result<(), ContinuityError> {
        let active_generation = match self.session {
            LogicalSessionState::Active { generation } => generation,
            _ => return Err(ContinuityError::SessionNotActive),
        };
        if !self.handover.is_write_allowed(connection_generation)
            || connection_generation != active_generation
        {
            return Err(SecureError::StaleGeneration.into());
        }
        Ok(())
    }

    pub fn commit_applied_cursor(
        &mut self,
        connection_generation: u64,
        cursor: EventStreamCursor,
        applied_to_view: bool,
    ) -> Result<(), ContinuityError> {
        self.ensure_trusted()?;
        self.ensure_cursor_generation(connection_generation)?;
        self.cursors.commit_applied_cursor(cursor, applied_to_view)
    }

    pub fn commit_applied_cursor_for_project(
        &mut self,
        connection_generation: u64,
        cursor: EventStreamCursor,
        project_id: &str,
        applied_to_view: bool,
    ) -> Result<(), ContinuityError> {
        self.ensure_trusted()?;
        self.ensure_cursor_generation(connection_generation)?;
        self.cursors
            .commit_applied_cursor_for_project(cursor, project_id, applied_to_view)
    }

    pub fn apply_permission_change(
        &mut self,
        new_scope: CursorScope,
    ) -> Result<bool, ContinuityError> {
        let (device_epoch, current_perm_epoch) = self.ensure_trusted()?;
        let new_perm_epoch = new_scope.permission_epoch;
        if new_perm_epoch < current_perm_epoch {
            return Err(SecureError::PermissionEpochMismatch.into());
        }
        let next_role = new_scope.role;
        let resync = self
            .cursors
            .apply_permission_change_with_floor(new_scope, current_perm_epoch)?;
        self.trust = DeviceTrustState::Trusted {
            device_key_epoch: device_epoch,
            permission_epoch: new_perm_epoch,
        };
        if let Some(ticket) = &self.resume_ticket
            && (ticket.permission_epoch != new_perm_epoch || ticket.role != next_role)
        {
            self.resume_ticket = None;
        }
        Ok(resync)
    }

    pub fn plan_replay(&mut self, retention: &RetentionWindow) -> ReplayPlan {
        self.cursors.plan_replay(retention)
    }

    pub fn acknowledge_resync_snapshot(
        &mut self,
        connection_generation: u64,
        permission_epoch: u64,
        ws_from_seq: Option<u64>,
        ag_ui_last_event_id: Option<AgUiCursor>,
        computer_last_event_id: Option<ComputerCursor>,
    ) -> Result<(), ContinuityError> {
        let (_, current_permission_epoch) = self.ensure_trusted()?;
        self.ensure_cursor_generation(connection_generation)?;
        if permission_epoch != current_permission_epoch
            || permission_epoch != self.cursors.scope.permission_epoch
        {
            return Err(SecureError::PermissionEpochMismatch.into());
        }
        self.cursors.acknowledge_resync_snapshot(
            ws_from_seq,
            ag_ui_last_event_id,
            computer_last_event_id,
        );
        Ok(())
    }

    pub fn register_first_attempt(
        &mut self,
        kind: BusinessWriteKind,
        client_message_id: &str,
    ) -> Result<bool, ContinuityError> {
        self.ensure_trusted()?;
        self.retry_guard
            .register_first_attempt(kind, client_message_id)
    }

    pub fn check_auto_retry(
        &self,
        kind: BusinessWriteKind,
        client_message_id: Option<&str>,
    ) -> Result<String, ContinuityError> {
        self.ensure_trusted()?;
        self.retry_guard.check_auto_retry(kind, client_message_id)
    }
}
