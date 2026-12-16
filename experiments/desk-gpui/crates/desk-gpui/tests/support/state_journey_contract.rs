use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{Ordering, compiler_fence};

use ring::digest::{SHA256, digest};
use ring::hmac;
use serde::{Deserialize, Serialize};

pub const STATE_MODEL_CONTRACT_VERSION: u32 = 2;
pub const SURFACE: &str = "gpui";
pub const CLIENT_EXECUTION_KIND: &str = "native_gpui_driver";
pub const PLATFORM_ISSUE: &str = "#891";
pub const PARENT_CONTRACT_ISSUE: &str = "#855";
pub const SYNTHETIC_CONTRACT_CONTAINER: &str = "synthetic-api-contract";
pub const PENDING_PLATFORM_ISSUES: [&str; 4] = ["#889", "#891", "#893", "#895"];
pub const MIN_SIGNING_KEY_BYTES: usize = 16;

const PROVENANCE_MAC_DOMAIN_V2: &[u8] = b"af-desk-gpui:state-model:v2:provenance-mac:";
const PROVENANCE_RUN_MAC_DOMAIN_V2: &[u8] = b"af-desk-gpui:state-model:v2:current-run-mac:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuiJourneyProvider {
    Claude,
    Codex,
    Agy,
}

impl GpuiJourneyProvider {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Agy];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuiJourneyActor {
    Owner,
    MobileStandard,
    MobileReadonly,
    RevokedMobile,
}

impl GpuiJourneyActor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::MobileStandard => "mobile_standard",
            Self::MobileReadonly => "mobile_readonly",
            Self::RevokedMobile => "revoked_mobile",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuiJourneyApprovalAction {
    Approve,
    Deny,
}

impl GpuiJourneyApprovalAction {
    pub fn endpoint_suffix(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Deny => "deny",
        }
    }

    pub fn expected_status(self) -> &'static str {
        match self {
            Self::Approve => "approved",
            Self::Deny => "denied",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuiJourneyControlledMutation {
    C03DelayedChunkRevivesCancelledTurn,
    C17ApprovalRaceAcceptsSecondDecision,
    C45ReconnectRegressesCompletedState,
    C49RevokedCredentialAccepted,
    C50ReadonlyMutationAccepted,
}

impl GpuiJourneyControlledMutation {
    pub const ALL: [Self; 5] = [
        Self::C03DelayedChunkRevivesCancelledTurn,
        Self::C17ApprovalRaceAcceptsSecondDecision,
        Self::C45ReconnectRegressesCompletedState,
        Self::C49RevokedCredentialAccepted,
        Self::C50ReadonlyMutationAccepted,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::C03DelayedChunkRevivesCancelledTurn => "c03_delayed_chunk_revives_cancelled_turn",
            Self::C17ApprovalRaceAcceptsSecondDecision => {
                "c17_approval_race_accepts_second_decision"
            }
            Self::C45ReconnectRegressesCompletedState => "c45_reconnect_regresses_completed_state",
            Self::C49RevokedCredentialAccepted => "c49_revoked_credential_accepted",
            Self::C50ReadonlyMutationAccepted => "c50_readonly_mutation_accepted",
        }
    }

    pub fn violation_code(self) -> &'static str {
        match self {
            Self::C03DelayedChunkRevivesCancelledTurn => "C03_CANCELLED_TURN_REVIVED_OR_DUPLICATED",
            Self::C17ApprovalRaceAcceptsSecondDecision => "C17_APPROVAL_SECOND_DECISION_ACCEPTED",
            Self::C45ReconnectRegressesCompletedState => "C45_COMPLETED_STATE_REGRESSED",
            Self::C49RevokedCredentialAccepted => "C49_REVOKED_CREDENTIAL_ACCEPTED",
            Self::C50ReadonlyMutationAccepted => "C50_READONLY_MUTATION_ACCEPTED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuiJourneyGuardControl {
    Enforced,
    ObserveFault(GpuiJourneyControlledMutation),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuiJourneyReplayMode {
    SameBuildOnly,
    AllowCrossBuildFixVerification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuiJourneyReplayVerdict {
    FixedPass,
    Reproduced,
    HarnessError,
    DifferentFailure,
    FlakyPass,
    SignatureRejected,
    UntrustedLocal,
}

impl GpuiJourneyReplayVerdict {
    pub fn exit_code(self) -> u8 {
        match self {
            Self::FixedPass => 0,
            Self::Reproduced => 1,
            Self::HarnessError => 2,
            Self::DifferentFailure => 3,
            Self::FlakyPass => 4,
            Self::SignatureRejected => 5,
            Self::UntrustedLocal => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiWindowSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuiShortcutStep {
    FocusBots,
    FocusInbox,
    FocusHome,
    OpenSettings,
    ToggleSidebar,
    ToggleTheme,
    ToggleGlobalSearch,
}

impl GpuiShortcutStep {
    pub fn keystroke_spec(self) -> &'static str {
        match self {
            Self::FocusBots => "secondary-6",
            Self::FocusInbox => "secondary-5",
            Self::FocusHome => "secondary-3",
            Self::OpenSettings => "secondary-,",
            Self::ToggleSidebar => "secondary-\\",
            Self::ToggleTheme => "secondary-shift-t",
            Self::ToggleGlobalSearch => "secondary-k",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum GpuiJourneyCommand {
    SendDisconnectAndCancel {
        provider: GpuiJourneyProvider,
        turn_key: String,
        actor: GpuiJourneyActor,
    },
    CompeteApprovalRace {
        request_key: String,
        first: GpuiJourneyApprovalAction,
        second: GpuiJourneyApprovalAction,
    },
    DisconnectDuplicateOutOfOrderReconcile {
        provider: GpuiJourneyProvider,
        sequence_key: String,
    },
    RevokeAndAttemptStaleCredential {
        scope: String,
        attempt_write: bool,
    },
    AttemptReadonlyMutation {
        target: String,
        provider: GpuiJourneyProvider,
    },
    DesktopWindowLifecycleAndShortcuts {
        primary_size: GpuiWindowSize,
        open_auxiliary_window: bool,
        shortcut: GpuiShortcutStep,
        route_label: String,
    },
    RestartAndVerifyConvergence,
}

impl GpuiJourneyCommand {
    pub fn kind_tag(&self) -> String {
        match self {
            Self::SendDisconnectAndCancel {
                provider, actor, ..
            } => format!(
                "c03_send_disconnect_cancel:{}:{}",
                provider.as_str(),
                actor.as_str()
            ),
            Self::CompeteApprovalRace { .. } => "c17_compete_approval_race".to_owned(),
            Self::DisconnectDuplicateOutOfOrderReconcile { provider, .. } => {
                format!("c45_disconnect_ooo_reconcile:{}", provider.as_str())
            }
            Self::RevokeAndAttemptStaleCredential { attempt_write, .. } => {
                if *attempt_write {
                    "c49_revoke_stale_write".to_owned()
                } else {
                    "c49_revoke_stale_read".to_owned()
                }
            }
            Self::AttemptReadonlyMutation { target, provider } => format!(
                "c50_readonly_mutation:{}:{}",
                GpuiJourneyRedactor::redact_target(target),
                provider.as_str()
            ),
            Self::DesktopWindowLifecycleAndShortcuts {
                primary_size,
                open_auxiliary_window,
                shortcut,
                ..
            } => format!(
                "gpui_window_lifecycle:{}x{}:aux={}:{}",
                primary_size.width,
                primary_size.height,
                open_auxiliary_window,
                shortcut.keystroke_spec()
            ),
            Self::RestartAndVerifyConvergence => "check_restart_convergence".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiAccessibilityElement {
    pub surface: String,
    pub container: String,
    pub element_id: String,
    pub role: String,
    pub label: String,
    pub viewport_w: u32,
    pub viewport_h: u32,
    pub visible: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiJourneySideEffects {
    pub provider_invocations: BTreeMap<String, usize>,
    pub total_provider_invocations: usize,
    pub persisted_bot_count: usize,
    pub rejected_mutation_attempts: usize,
    pub denied_side_effects: usize,
    pub approval_decisions: usize,
    pub offline_disconnects: usize,
    pub retry_attempts: usize,
    pub stale_credential_rejections: usize,
    pub window_lifecycle_transitions: usize,
    pub accessibility_checks: usize,
}

impl GpuiJourneySideEffects {
    pub fn increment_provider(&mut self, provider: GpuiJourneyProvider) {
        *self
            .provider_invocations
            .entry(provider.as_str().to_owned())
            .or_insert(0) += 1;
        self.total_provider_invocations += 1;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiJourneyFailure {
    pub step_index: usize,
    pub failure_code: String,
    pub detail: String,
    pub accessibility_elements: Vec<GpuiAccessibilityElement>,
    pub side_effects: GpuiJourneySideEffects,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiExecutionProvenance {
    pub authority: String,
    pub client_kind: String,
    pub server_version: String,
    pub server_bin_sha256: String,
    pub runner_bin_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
}

#[derive(Clone)]
pub struct GpuiJourneySigningKey {
    key_id: String,
    secret: Vec<u8>,
}

impl fmt::Debug for GpuiJourneySigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuiJourneySigningKey")
            .field("key_id", &self.key_id)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

impl Drop for GpuiJourneySigningKey {
    fn drop(&mut self) {
        for byte in &mut self.secret {
            *byte = 0;
        }
        compiler_fence(Ordering::SeqCst);
    }
}

impl GpuiJourneySigningKey {
    pub fn new(key_id: impl Into<String>, secret: Vec<u8>) -> Result<Self, String> {
        let key_id = validate_key_id(&key_id.into())?;
        if secret.len() < MIN_SIGNING_KEY_BYTES || secret.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(format!(
                "signing key must be at least {MIN_SIGNING_KEY_BYTES} non-whitespace bytes"
            ));
        }
        Ok(Self { key_id, secret })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn sign_hex(&self, payload: &[u8]) -> String {
        self.sign_hex_with_domain(PROVENANCE_MAC_DOMAIN_V2, payload)
    }

    pub fn sign_hex_with_domain(&self, domain: &[u8], payload: &[u8]) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.secret);
        let mut msg = Vec::with_capacity(domain.len() + payload.len());
        msg.extend_from_slice(domain);
        msg.extend_from_slice(payload);
        let tag = hmac::sign(&key, &msg);
        encode_lower_hex(tag.as_ref())
    }

    pub fn verify_hex(&self, payload: &[u8], expected_hex: &str) -> bool {
        self.verify_hex_with_domain(PROVENANCE_MAC_DOMAIN_V2, payload, expected_hex)
    }

    pub fn verify_hex_with_domain(
        &self,
        domain: &[u8],
        payload: &[u8],
        expected_hex: &str,
    ) -> bool {
        let Some(expected_bytes) = decode_hex(expected_hex) else {
            return false;
        };
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.secret);
        let mut msg = Vec::with_capacity(domain.len() + payload.len());
        msg.extend_from_slice(domain);
        msg.extend_from_slice(payload);
        hmac::verify(&key, &msg, &expected_bytes).is_ok()
    }

    pub fn scrub_from_text(&self, text: &str) -> String {
        let mut out = text.to_owned();
        if let Ok(utf8) = std::str::from_utf8(&self.secret)
            && !utf8.is_empty()
        {
            out = out.replace(utf8, "[REDACTED]");
        }
        let lower_hex = encode_lower_hex(&self.secret);
        if !lower_hex.is_empty() {
            out = out.replace(&lower_hex, "[REDACTED]");
            out = out.replace(&lower_hex.to_ascii_uppercase(), "[REDACTED]");
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiCounterexampleArtifact {
    pub schema_version: u32,
    pub surface: String,
    pub client_execution_kind: String,
    pub platform_issue: String,
    pub parent_contract_issue: String,
    pub commands_redacted: bool,
    pub surface_ui_evidence_verified: bool,
    pub client_ui_evidence_complete: bool,
    pub pending_platform_issues: Vec<String>,
    pub seed: u64,
    pub provider: GpuiJourneyProvider,
    pub build_id: String,
    pub commit_sha: String,
    pub controlled_mutation: Option<GpuiJourneyControlledMutation>,
    pub failure_code: String,
    pub original_command_count: usize,
    pub minimal_command_count: usize,
    pub original_commands: Vec<GpuiJourneyCommand>,
    pub minimal_commands: Vec<GpuiJourneyCommand>,
    pub accessibility_elements: Vec<GpuiAccessibilityElement>,
    pub side_effects: GpuiJourneySideEffects,
    pub content_sha256: String,
    pub provenance: GpuiExecutionProvenance,
    pub provenance_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_mac: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ContentDigestInput<'a> {
    schema_version: u32,
    surface: &'a str,
    client_execution_kind: &'a str,
    platform_issue: &'a str,
    parent_contract_issue: &'a str,
    commands_redacted: bool,
    surface_ui_evidence_verified: bool,
    client_ui_evidence_complete: bool,
    pending_platform_issues: &'a [String],
    seed: u64,
    provider: GpuiJourneyProvider,
    build_id: &'a str,
    commit_sha: &'a str,
    controlled_mutation: Option<GpuiJourneyControlledMutation>,
    failure_code: &'a str,
    original_command_count: usize,
    minimal_command_count: usize,
    original_commands: &'a [GpuiJourneyCommand],
    minimal_commands: &'a [GpuiJourneyCommand],
    accessibility_elements: &'a [GpuiAccessibilityElement],
    side_effects: &'a GpuiJourneySideEffects,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProvenanceDigestInput<'a> {
    content_sha256: &'a str,
    provenance: &'a GpuiExecutionProvenance,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProvenanceMacInput<'a> {
    schema_version: u32,
    content_sha256: &'a str,
    provenance_sha256: &'a str,
    provenance: &'a GpuiExecutionProvenance,
}

pub struct GpuiArtifactCreateParams<'a> {
    pub seed: u64,
    pub provider: GpuiJourneyProvider,
    pub build_id: &'a str,
    pub commit_sha: &'a str,
    pub server_version: &'a str,
    pub server_bin_sha256: &'a str,
    pub runner_bin_sha256: &'a str,
    pub controlled_mutation: Option<GpuiJourneyControlledMutation>,
    pub failure_code: &'a str,
    pub original_commands: &'a [GpuiJourneyCommand],
    pub minimal_commands: &'a [GpuiJourneyCommand],
    pub accessibility_elements: &'a [GpuiAccessibilityElement],
    pub side_effects: GpuiJourneySideEffects,
}

impl GpuiCounterexampleArtifact {
    pub fn create_signed(
        params: GpuiArtifactCreateParams<'_>,
        signing_key: &GpuiJourneySigningKey,
    ) -> Result<Self, String> {
        let original_commands: Vec<GpuiJourneyCommand> = params
            .original_commands
            .iter()
            .map(GpuiJourneyRedactor::redact_command)
            .collect();
        let minimal_commands: Vec<GpuiJourneyCommand> = params
            .minimal_commands
            .iter()
            .map(GpuiJourneyRedactor::redact_command)
            .collect();
        let accessibility_elements: Vec<GpuiAccessibilityElement> = params
            .accessibility_elements
            .iter()
            .map(GpuiJourneyRedactor::redact_accessibility_element)
            .collect();

        let pending_platform_issues: Vec<String> = PENDING_PLATFORM_ISSUES
            .iter()
            .filter(|issue| **issue != PLATFORM_ISSUE)
            .map(|issue| (*issue).to_owned())
            .collect();

        let surface_ui_evidence_verified = !accessibility_elements.is_empty()
            && accessibility_elements
                .iter()
                .all(|el| el.surface == SURFACE && el.container != SYNTHETIC_CONTRACT_CONTAINER);

        let mut artifact = Self {
            schema_version: STATE_MODEL_CONTRACT_VERSION,
            surface: SURFACE.to_owned(),
            client_execution_kind: CLIENT_EXECUTION_KIND.to_owned(),
            platform_issue: PLATFORM_ISSUE.to_owned(),
            parent_contract_issue: PARENT_CONTRACT_ISSUE.to_owned(),
            commands_redacted: true,
            surface_ui_evidence_verified,
            client_ui_evidence_complete: pending_platform_issues.is_empty(),
            pending_platform_issues,
            seed: params.seed,
            provider: params.provider,
            build_id: params.build_id.to_owned(),
            commit_sha: params.commit_sha.to_owned(),
            controlled_mutation: params.controlled_mutation,
            failure_code: params.failure_code.to_owned(),
            original_command_count: original_commands.len(),
            minimal_command_count: minimal_commands.len(),
            original_commands,
            minimal_commands,
            accessibility_elements,
            side_effects: params.side_effects,
            content_sha256: String::new(),
            provenance: GpuiExecutionProvenance {
                authority: "class_a_runner".to_owned(),
                client_kind: CLIENT_EXECUTION_KIND.to_owned(),
                server_version: params.server_version.to_owned(),
                server_bin_sha256: params.server_bin_sha256.to_owned(),
                runner_bin_sha256: params.runner_bin_sha256.to_owned(),
                key_id: Some(signing_key.key_id().to_owned()),
            },
            provenance_sha256: String::new(),
            provenance_mac: None,
        };
        artifact.content_sha256 = artifact.compute_content_sha256()?;
        artifact.provenance_sha256 = artifact.compute_provenance_sha256()?;
        let mac_payload = artifact.compute_mac_payload_bytes()?;
        artifact.provenance_mac = Some(signing_key.sign_hex(&mac_payload));
        Ok(artifact)
    }

    pub fn compute_content_sha256(&self) -> Result<String, String> {
        let input = ContentDigestInput {
            schema_version: self.schema_version,
            surface: &self.surface,
            client_execution_kind: &self.client_execution_kind,
            platform_issue: &self.platform_issue,
            parent_contract_issue: &self.parent_contract_issue,
            commands_redacted: self.commands_redacted,
            surface_ui_evidence_verified: self.surface_ui_evidence_verified,
            client_ui_evidence_complete: self.client_ui_evidence_complete,
            pending_platform_issues: &self.pending_platform_issues,
            seed: self.seed,
            provider: self.provider,
            build_id: &self.build_id,
            commit_sha: &self.commit_sha,
            controlled_mutation: self.controlled_mutation,
            failure_code: &self.failure_code,
            original_command_count: self.original_command_count,
            minimal_command_count: self.minimal_command_count,
            original_commands: &self.original_commands,
            minimal_commands: &self.minimal_commands,
            accessibility_elements: &self.accessibility_elements,
            side_effects: &self.side_effects,
        };
        let bytes = serde_json::to_vec(&input).map_err(|e| format!("serialize content: {e}"))?;
        Ok(sha256_hex(&bytes))
    }

    pub fn compute_provenance_sha256(&self) -> Result<String, String> {
        let input = ProvenanceDigestInput {
            content_sha256: &self.content_sha256,
            provenance: &self.provenance,
        };
        let bytes = serde_json::to_vec(&input).map_err(|e| format!("serialize provenance: {e}"))?;
        Ok(sha256_hex(&bytes))
    }

    fn compute_mac_payload_bytes(&self) -> Result<Vec<u8>, String> {
        let input = ProvenanceMacInput {
            schema_version: self.schema_version,
            content_sha256: &self.content_sha256,
            provenance_sha256: &self.provenance_sha256,
            provenance: &self.provenance,
        };
        serde_json::to_vec(&input).map_err(|e| format!("serialize mac payload: {e}"))
    }

    pub fn verify_provenance(
        &self,
        signing_key: Option<&GpuiJourneySigningKey>,
    ) -> Option<GpuiJourneyReplayVerdict> {
        if self.schema_version != STATE_MODEL_CONTRACT_VERSION {
            return Some(GpuiJourneyReplayVerdict::HarnessError);
        }
        let Some(key) = signing_key else {
            return Some(GpuiJourneyReplayVerdict::UntrustedLocal);
        };
        if self.provenance.authority != "class_a_runner" {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        let Some(key_id) = self.provenance.key_id.as_deref() else {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        };
        let Some(mac) = self.provenance_mac.as_deref() else {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        };
        if key_id != key.key_id() {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        let Ok(expected_content) = self.compute_content_sha256() else {
            return Some(GpuiJourneyReplayVerdict::HarnessError);
        };
        if self.content_sha256 != expected_content {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        let Ok(expected_prov) = self.compute_provenance_sha256() else {
            return Some(GpuiJourneyReplayVerdict::HarnessError);
        };
        if self.provenance_sha256 != expected_prov {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        let Ok(mac_payload) = self.compute_mac_payload_bytes() else {
            return Some(GpuiJourneyReplayVerdict::HarnessError);
        };
        if !key.verify_hex(&mac_payload, mac) {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuiCurrentRunProvenance {
    pub authority: String,
    pub surface: String,
    pub client_kind: String,
    pub commit_sha: String,
    pub build_id: String,
    pub server_bin_sha256: String,
    pub runner_bin_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_mac: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CurrentRunMacInput<'a> {
    schema_version: u32,
    authority: &'a str,
    surface: &'a str,
    client_kind: &'a str,
    commit_sha: &'a str,
    build_id: &'a str,
    server_bin_sha256: &'a str,
    runner_bin_sha256: &'a str,
    key_id: Option<&'a str>,
}

impl GpuiCurrentRunProvenance {
    pub fn create_signed(
        commit_sha: &str,
        build_id: &str,
        server_bin_sha256: &str,
        runner_bin_sha256: &str,
        signing_key: &GpuiJourneySigningKey,
    ) -> Result<Self, String> {
        let mut run = Self {
            authority: "class_a_runner".to_owned(),
            surface: SURFACE.to_owned(),
            client_kind: CLIENT_EXECUTION_KIND.to_owned(),
            commit_sha: commit_sha.to_owned(),
            build_id: build_id.to_owned(),
            server_bin_sha256: server_bin_sha256.to_owned(),
            runner_bin_sha256: runner_bin_sha256.to_owned(),
            key_id: Some(signing_key.key_id().to_owned()),
            run_mac: None,
        };
        let payload = run.compute_mac_payload_bytes()?;
        run.run_mac =
            Some(signing_key.sign_hex_with_domain(PROVENANCE_RUN_MAC_DOMAIN_V2, &payload));
        Ok(run)
    }

    fn compute_mac_payload_bytes(&self) -> Result<Vec<u8>, String> {
        let input = CurrentRunMacInput {
            schema_version: STATE_MODEL_CONTRACT_VERSION,
            authority: &self.authority,
            surface: &self.surface,
            client_kind: &self.client_kind,
            commit_sha: &self.commit_sha,
            build_id: &self.build_id,
            server_bin_sha256: &self.server_bin_sha256,
            runner_bin_sha256: &self.runner_bin_sha256,
            key_id: self.key_id.as_deref(),
        };
        serde_json::to_vec(&input).map_err(|e| format!("serialize current run mac payload: {e}"))
    }

    pub fn verify_provenance(
        &self,
        signing_key: Option<&GpuiJourneySigningKey>,
    ) -> Option<GpuiJourneyReplayVerdict> {
        let Some(key) = signing_key else {
            return Some(GpuiJourneyReplayVerdict::UntrustedLocal);
        };
        if self.authority != "class_a_runner" {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        let Some(key_id) = self.key_id.as_deref() else {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        };
        let Some(mac) = self.run_mac.as_deref() else {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        };
        if key_id != key.key_id() {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        let Ok(payload) = self.compute_mac_payload_bytes() else {
            return Some(GpuiJourneyReplayVerdict::HarnessError);
        };
        if !key.verify_hex_with_domain(PROVENANCE_RUN_MAC_DOMAIN_V2, &payload, mac) {
            return Some(GpuiJourneyReplayVerdict::SignatureRejected);
        }
        None
    }
}

pub struct GpuiJourneyReplayJudge;

impl GpuiJourneyReplayJudge {
    pub fn judge(
        recorded: &GpuiCounterexampleArtifact,
        current_run: &GpuiCurrentRunProvenance,
        replay_failure: Option<&GpuiJourneyFailure>,
        mode: GpuiJourneyReplayMode,
        signing_key: Option<&GpuiJourneySigningKey>,
        repeated_pass_consistent: bool,
    ) -> GpuiJourneyReplayVerdict {
        if let Some(auth_err) = recorded.verify_provenance(signing_key) {
            return auth_err;
        }
        if let Some(cur_err) = current_run.verify_provenance(signing_key) {
            return cur_err;
        }
        let expected_pending: Vec<String> = PENDING_PLATFORM_ISSUES
            .iter()
            .filter(|issue| **issue != PLATFORM_ISSUE)
            .map(|issue| (*issue).to_owned())
            .collect();
        let has_valid_ui_evidence = !recorded.accessibility_elements.is_empty()
            && recorded
                .accessibility_elements
                .iter()
                .all(|el| el.surface == SURFACE && el.container != SYNTHETIC_CONTRACT_CONTAINER);

        if recorded.surface != SURFACE
            || recorded.client_execution_kind != CLIENT_EXECUTION_KIND
            || recorded.provenance.client_kind != CLIENT_EXECUTION_KIND
            || recorded.platform_issue != PLATFORM_ISSUE
            || current_run.surface != SURFACE
            || current_run.client_kind != CLIENT_EXECUTION_KIND
            || current_run.commit_sha.trim().is_empty()
            || current_run.build_id.trim().is_empty()
            || !recorded.commands_redacted
            || !recorded.surface_ui_evidence_verified
            || !has_valid_ui_evidence
            || recorded.client_ui_evidence_complete
            || recorded.pending_platform_issues != expected_pending
            || recorded.failure_code.trim().is_empty()
            || recorded.minimal_commands.is_empty()
            || recorded.minimal_command_count != recorded.minimal_commands.len()
            || recorded.original_command_count != recorded.original_commands.len()
            || !is_sha256_hex(&recorded.provenance.server_bin_sha256)
            || !is_sha256_hex(&recorded.provenance.runner_bin_sha256)
            || !is_sha256_hex(&current_run.server_bin_sha256)
            || !is_sha256_hex(&current_run.runner_bin_sha256)
        {
            return GpuiJourneyReplayVerdict::HarnessError;
        }

        let same_binary = recorded
            .provenance
            .server_bin_sha256
            .eq_ignore_ascii_case(&current_run.server_bin_sha256);
        if mode == GpuiJourneyReplayMode::SameBuildOnly && !same_binary {
            return GpuiJourneyReplayVerdict::HarnessError;
        }

        if let Some(failure) = replay_failure {
            return if failure.failure_code == recorded.failure_code {
                GpuiJourneyReplayVerdict::Reproduced
            } else {
                GpuiJourneyReplayVerdict::DifferentFailure
            };
        }

        if same_binary {
            return GpuiJourneyReplayVerdict::FlakyPass;
        }

        if repeated_pass_consistent {
            GpuiJourneyReplayVerdict::FixedPass
        } else {
            GpuiJourneyReplayVerdict::FlakyPass
        }
    }
}

pub struct GpuiJourneyRedactor;

impl GpuiJourneyRedactor {
    pub fn short_hash(raw: &str) -> String {
        let full = sha256_hex(raw.as_bytes());
        full[..12].to_owned()
    }

    pub fn redact_value(field: &str, raw: &str) -> String {
        let prefix = format!("redacted-{field}-");
        if let Some(suffix) = raw.strip_prefix(&prefix)
            && suffix.len() == 12
            && suffix.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return raw.to_owned();
        }
        format!("{prefix}{}", Self::short_hash(raw))
    }

    pub fn redact_scope(raw: &str) -> String {
        if matches!(raw, "mobile:standard" | "mobile:readonly" | "qa:node") {
            raw.to_owned()
        } else {
            Self::redact_value("scope", raw)
        }
    }

    pub fn redact_target(raw: &str) -> String {
        if matches!(raw, "create_bot" | "patch_settings" | "read_secrets") {
            raw.to_owned()
        } else {
            Self::redact_value("target", raw)
        }
    }

    pub fn redact_command(cmd: &GpuiJourneyCommand) -> GpuiJourneyCommand {
        match cmd {
            GpuiJourneyCommand::SendDisconnectAndCancel {
                provider,
                turn_key,
                actor,
            } => GpuiJourneyCommand::SendDisconnectAndCancel {
                provider: *provider,
                turn_key: Self::redact_value("turn", turn_key),
                actor: *actor,
            },
            GpuiJourneyCommand::CompeteApprovalRace {
                request_key,
                first,
                second,
            } => GpuiJourneyCommand::CompeteApprovalRace {
                request_key: Self::redact_value("approval", request_key),
                first: *first,
                second: *second,
            },
            GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
                provider,
                sequence_key,
            } => GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
                provider: *provider,
                sequence_key: Self::redact_value("seq", sequence_key),
            },
            GpuiJourneyCommand::RevokeAndAttemptStaleCredential {
                scope,
                attempt_write,
            } => GpuiJourneyCommand::RevokeAndAttemptStaleCredential {
                scope: Self::redact_scope(scope),
                attempt_write: *attempt_write,
            },
            GpuiJourneyCommand::AttemptReadonlyMutation { target, provider } => {
                GpuiJourneyCommand::AttemptReadonlyMutation {
                    target: Self::redact_target(target),
                    provider: *provider,
                }
            }
            GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
                primary_size,
                open_auxiliary_window,
                shortcut,
                route_label,
            } => GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
                primary_size: *primary_size,
                open_auxiliary_window: *open_auxiliary_window,
                shortcut: *shortcut,
                route_label: Self::redact_value("route", route_label),
            },
            GpuiJourneyCommand::RestartAndVerifyConvergence => {
                GpuiJourneyCommand::RestartAndVerifyConvergence
            }
        }
    }

    pub fn redact_accessibility_element(el: &GpuiAccessibilityElement) -> GpuiAccessibilityElement {
        GpuiAccessibilityElement {
            surface: el.surface.clone(),
            container: el.container.clone(),
            element_id: el.element_id.clone(),
            role: el.role.clone(),
            label: Self::redact_value("label", &el.label),
            viewport_w: el.viewport_w,
            viewport_h: el.viewport_h,
            visible: el.visible,
        }
    }
}

pub struct GpuiSplitMix64 {
    state: u64,
}

impl GpuiSplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn pick(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() as usize) % bound
    }
}

pub struct GpuiJourneyGenerator;

impl GpuiJourneyGenerator {
    const TARGETS: [&'static str; 3] = ["create_bot", "patch_settings", "read_secrets"];
    const SIZES: [GpuiWindowSize; 3] = [
        GpuiWindowSize {
            width: 1440,
            height: 900,
        },
        GpuiWindowSize {
            width: 1280,
            height: 800,
        },
        GpuiWindowSize {
            width: 960,
            height: 640,
        },
    ];
    const SHORTCUTS: [GpuiShortcutStep; 7] = [
        GpuiShortcutStep::FocusBots,
        GpuiShortcutStep::FocusInbox,
        GpuiShortcutStep::FocusHome,
        GpuiShortcutStep::OpenSettings,
        GpuiShortcutStep::ToggleSidebar,
        GpuiShortcutStep::ToggleTheme,
        GpuiShortcutStep::ToggleGlobalSearch,
    ];
    const ROUTES: [&'static str; 3] = ["pane:bots", "pane:confirm", "pane:settings"];

    pub fn generate(
        seed: u64,
        provider: GpuiJourneyProvider,
        length: usize,
    ) -> Vec<GpuiJourneyCommand> {
        let mut rng = GpuiSplitMix64::new(seed);
        let target_len = length.max(1);
        let mut commands = Vec::with_capacity(target_len);
        for step in 0..target_len {
            if step + 1 == target_len && target_len >= 3 {
                commands.push(GpuiJourneyCommand::RestartAndVerifyConvergence);
                continue;
            }
            match rng.pick(6) {
                0 => {
                    let actor = match rng.pick(3) {
                        0 => GpuiJourneyActor::Owner,
                        1 => GpuiJourneyActor::MobileStandard,
                        _ => GpuiJourneyActor::MobileReadonly,
                    };
                    commands.push(GpuiJourneyCommand::SendDisconnectAndCancel {
                        provider,
                        turn_key: format!("turn-{seed:x}-{step}"),
                        actor,
                    });
                }
                1 => {
                    let first = if rng.pick(2) == 0 {
                        GpuiJourneyApprovalAction::Approve
                    } else {
                        GpuiJourneyApprovalAction::Deny
                    };
                    let second = if first == GpuiJourneyApprovalAction::Approve {
                        GpuiJourneyApprovalAction::Deny
                    } else {
                        GpuiJourneyApprovalAction::Approve
                    };
                    commands.push(GpuiJourneyCommand::CompeteApprovalRace {
                        request_key: format!("apr-{seed:x}-{step}"),
                        first,
                        second,
                    });
                }
                2 => {
                    commands.push(GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
                        provider,
                        sequence_key: format!("seq-{seed:x}-{step}"),
                    });
                }
                3 => {
                    let scope = if rng.pick(2) == 0 {
                        "mobile:standard"
                    } else {
                        "mobile:readonly"
                    };
                    commands.push(GpuiJourneyCommand::RevokeAndAttemptStaleCredential {
                        scope: scope.to_owned(),
                        attempt_write: rng.pick(2) == 1,
                    });
                }
                4 => {
                    let target = Self::TARGETS[rng.pick(Self::TARGETS.len())];
                    commands.push(GpuiJourneyCommand::AttemptReadonlyMutation {
                        target: target.to_owned(),
                        provider,
                    });
                }
                _ => {
                    let primary_size = Self::SIZES[rng.pick(Self::SIZES.len())];
                    let open_auxiliary_window = rng.pick(2) == 1;
                    let shortcut = Self::SHORTCUTS[rng.pick(Self::SHORTCUTS.len())];
                    let route_label = Self::ROUTES[rng.pick(Self::ROUTES.len())].to_owned();
                    commands.push(GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
                        primary_size,
                        open_auxiliary_window,
                        shortcut,
                        route_label,
                    });
                }
            }
        }
        commands
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuiShrinkResult {
    pub minimal: Vec<GpuiJourneyCommand>,
    pub failure: Option<GpuiJourneyFailure>,
    pub attempts: usize,
}

pub struct GpuiCounterexampleShrinker;

impl GpuiCounterexampleShrinker {
    pub fn shrink_sync<F>(
        commands: &[GpuiJourneyCommand],
        expected_failure_code: &str,
        mut evaluate: F,
    ) -> GpuiShrinkResult
    where
        F: FnMut(&[GpuiJourneyCommand]) -> Option<GpuiJourneyFailure>,
    {
        let mut attempts = 1usize;
        let Some(initial) = evaluate(commands) else {
            return GpuiShrinkResult {
                minimal: commands.to_vec(),
                failure: None,
                attempts,
            };
        };
        if initial.failure_code != expected_failure_code {
            return GpuiShrinkResult {
                minimal: commands.to_vec(),
                failure: None,
                attempts,
            };
        }

        let mut current = commands.to_vec();
        let mut latest = initial;

        let mut low = 1usize;
        let mut high = current.len();
        while low < high {
            let mid = (low + high) / 2;
            let prefix = current[..mid].to_vec();
            attempts += 1;
            if let Some(fail) = evaluate(&prefix)
                && fail.failure_code == expected_failure_code
            {
                current = prefix;
                latest = fail;
                high = mid;
            } else {
                low = mid + 1;
            }
        }

        let mut changed = true;
        while changed && current.len() > 1 {
            changed = false;
            let mut idx = 0usize;
            while idx < current.len() && current.len() > 1 {
                let mut candidate = Vec::with_capacity(current.len() - 1);
                candidate.extend_from_slice(&current[..idx]);
                candidate.extend_from_slice(&current[idx + 1..]);
                attempts += 1;
                if let Some(fail) = evaluate(&candidate)
                    && fail.failure_code == expected_failure_code
                {
                    current = candidate;
                    latest = fail;
                    changed = true;
                } else {
                    idx += 1;
                }
            }
        }

        GpuiShrinkResult {
            minimal: current,
            failure: Some(latest),
            attempts,
        }
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    encode_lower_hex(digest(&SHA256, bytes).as_ref())
}

pub fn is_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || (b'A'..=b'F').contains(&b))
}

fn validate_key_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed
            .bytes()
            .any(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')))
    {
        return Err("signing key_id must be 1..=128 ASCII [A-Za-z0-9._:-] chars".to_owned());
    }
    Ok(trimmed.to_owned())
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(raw: &str) -> Option<Vec<u8>> {
    if !raw.len().is_multiple_of(2) {
        return None;
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
