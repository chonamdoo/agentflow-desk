use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use crate::fake_cli::FakeProviderSpec;
use crate::local_sites::LocalSitesHarness;
use crate::sandbox::{
    OutOfProcessSandbox, RunnerPaths, SANDBOX_TOKEN, SandboxLaunchConfig, find_repo_root,
    loopback_http,
};
use crate::schema::LocalSiteKind;
use crate::ui_core::replay::CachedUiStep;
use crate::ui_core::{
    Action, LiveSurfaceDriver, ReplayError, SemanticNode, SnapshotFixtureDriver, Surface,
    TraceTargetDescriptor, UiRecording, validate_binding,
};
use crate::ws_db::{CheckError, WsClientPool};

pub const STATE_MODEL_CONTRACT_VERSION: u32 = 1;
pub const PENDING_PLATFORM_ISSUES: [&str; 4] = ["#889", "#891", "#893", "#895"];
pub const SYNTHETIC_CONTRACT_CONTAINER: &str = "synthetic-api-contract";
pub const PROVENANCE_SIGNING_KEY_ENV: &str = "AF_JOURNEY_SIGNING_KEY";
pub const PROVENANCE_KEY_ID_ENV: &str = "AF_JOURNEY_SIGNING_KEY_ID";
const MODEL_LEASE_ID: &str = "c50-state-model-lease";
const APPROVAL_BOT_ID: &str = "c50-approval-bot";

pub fn is_synthetic_contract_descriptor(target: &TraceTargetDescriptor) -> bool {
    target.container.as_deref() == Some(SYNTHETIC_CONTRACT_CONTAINER)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelProvider {
    Claude,
    Codex,
    Agy,
}

impl ModelProvider {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Agy];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "agy" => Ok(Self::Agy),
            other => Err(format!("unsupported model provider '{other}'")),
        }
    }
}

pub fn parse_surface(raw: &str) -> Result<Surface, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "web" => Ok(Surface::Web),
        "gpui" => Ok(Surface::Gpui),
        "android" => Ok(Surface::Android),
        "ios" => Ok(Surface::Ios),
        other => Err(format!("unsupported surface '{other}'")),
    }
}

pub fn surface_name(surface: Surface) -> &'static str {
    match surface {
        Surface::Web => "web",
        Surface::Gpui => "gpui",
        Surface::Android => "android",
        Surface::Ios => "ios",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceAuthority {
    ExplorationMcp,
    ClassARunner,
}

pub fn require_class_a_authority(authority: EvidenceAuthority) -> Result<(), String> {
    match authority {
        EvidenceAuthority::ClassARunner => Ok(()),
        EvidenceAuthority::ExplorationMcp => {
            Err("EVIDENCE_AUTHORITY_REJECTED: exploration MCP cannot issue Class A verdict".into())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientExecutionKind {
    LiveBrowserSession,
    NativePlatformDriver,
    ServerApiContractOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BuildIdentity {
    pub commit_sha: String,
    pub build_id: String,
    pub server_bin_sha256: String,
    pub runner_bin_sha256: String,
}

fn is_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn file_sha256_hex(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("read binary '{}': {e}", path.display()))?;
    Ok(af_redact::sha256_hex(&bytes))
}

fn resolve_git_head_sha() -> Result<String, String> {
    let repo = find_repo_root().ok_or("cannot locate git repo root for commit_sha")?;
    let out = Command::new("git")
        .args(["-C", &repo.display().to_string(), "rev-parse", "HEAD"])
        .output()
        .map_err(|e| format!("git rev-parse HEAD failed: {e}"))?;
    if !out.status.success() {
        return Err("git rev-parse HEAD exited non-zero".into());
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    validate_binding("git-head", &sha, None)?;
    Ok(sha)
}

impl BuildIdentity {
    pub fn from_runtime(
        paths: &RunnerPaths,
        commit_sha: Option<&str>,
        build_id: Option<&str>,
    ) -> Result<Self, String> {
        let server_bin_sha256 = file_sha256_hex(&paths.server_bin)?;
        let runner_bin_sha256 = file_sha256_hex(&paths.runner_bin)?;
        let commit_sha = match commit_sha.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sha) => sha.to_owned(),
            None => resolve_git_head_sha()?,
        };
        let build_id = match build_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => id.to_owned(),
            None => format!("srv-{}", &server_bin_sha256[..12]),
        };
        let identity = Self {
            commit_sha,
            build_id,
            server_bin_sha256,
            runner_bin_sha256,
        };
        identity.validate()?;
        Ok(identity)
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_binding(&self.build_id, &self.commit_sha, None)
            .map_err(|e| format!("invalid build identity: {e}"))?;
        if !is_sha256_hex(&self.server_bin_sha256) {
            return Err("invalid server_bin_sha256".into());
        }
        if !is_sha256_hex(&self.runner_bin_sha256) {
            return Err("invalid runner_bin_sha256".into());
        }
        Ok(())
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.commit_sha == other.commit_sha
            && self.build_id == other.build_id
            && self.server_bin_sha256 == other.server_bin_sha256
            && self.runner_bin_sha256 == other.runner_bin_sha256
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutionProvenance {
    pub authority: EvidenceAuthority,
    pub client_kind: ClientExecutionKind,
    pub server_version: String,
    pub server_bin_sha256: String,
    pub runner_bin_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceSigningKey {
    pub key_id: String,
    pub secret: Vec<u8>,
}

impl ProvenanceSigningKey {
    pub fn from_env() -> Option<Self> {
        let secret = std::env::var(PROVENANCE_SIGNING_KEY_ENV).ok()?;
        if secret.is_empty() {
            return None;
        }
        let key_id = std::env::var(PROVENANCE_KEY_ID_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "runner-env-v1".into());
        Some(Self {
            key_id,
            secret: secret.into_bytes(),
        })
    }
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let hex = af_redact::sha256_hex(data);
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[i * 2]);
        let lo = hex_nibble(bytes[i * 2 + 1]);
        *slot = (hi << 4) | lo;
    }
    out
}

fn hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256_bytes(key);
        block_key[..32].copy_from_slice(&hashed);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block_key[i];
        opad[i] ^= block_key[i];
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(msg);
    let inner_hash = sha256_bytes(&inner);

    let mut outer = Vec::with_capacity(96);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    af_redact::sha256_hex(&outer)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelActor {
    Owner,
    MobileStandard,
    MobileReadonly,
    RevokedMobile,
}

impl ModelActor {
    fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::MobileStandard => "mobile_standard",
            Self::MobileReadonly => "mobile_readonly",
            Self::RevokedMobile => "revoked_mobile",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approve,
    Deny,
}

impl ApprovalDecision {
    fn endpoint_suffix(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Deny => "deny",
        }
    }

    fn expected_status(self) -> &'static str {
        match self {
            Self::Approve => "approved",
            Self::Deny => "denied",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationFault {
    AllowBuildCacheMismatch,
    AllowWrongUiElement,
    MutatedReadonlyMutationAccepted,
    MutatedRevokedCredentialAccepted,
    MutatedApprovalSecondDecisionAccepted,
    MutatedRestartStateDiverged,
    MutatedOfflineGhostSideEffect,
    MutatedDeniedResponseLeftSideEffect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuardControl {
    #[default]
    Enforced,
    ObserveFault(ObservationFault),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum JourneyCommand {
    UpdateTone {
        preset: String,
        actor: ModelActor,
    },
    CreateBot {
        slug: String,
        display_name: String,
        actor: ModelActor,
    },
    StartSessionTurn {
        provider: ModelProvider,
        prompt: String,
        actor: ModelActor,
    },
    ReadSecrets {
        actor: ModelActor,
    },
    ProvisionAndRevokeMobile {
        scope: String,
    },
    CheckRestartPersistence,
    OfflineDisconnectAndRetry {
        preset_after_reconnect: String,
    },
    ReplayOfflineUiContract {
        surface: Surface,
        cache_commit_sha: String,
        target_test_id: String,
        live_test_id: String,
        action_value: String,
    },
    DecideApprovalRace {
        request_key: String,
        first_decision: ApprovalDecision,
        second_decision: ApprovalDecision,
    },
}

impl JourneyCommand {
    pub fn kind_tag(&self) -> String {
        match self {
            Self::UpdateTone { actor, .. } => format!("update_tone:{}", actor.as_str()),
            Self::CreateBot { actor, .. } => format!("create_bot:{}", actor.as_str()),
            Self::StartSessionTurn { actor, .. } => {
                format!("start_session_turn:{}", actor.as_str())
            }
            Self::ReadSecrets { actor } => format!("read_secrets:{}", actor.as_str()),
            Self::ProvisionAndRevokeMobile { .. } => "provision_and_revoke_mobile".into(),
            Self::CheckRestartPersistence => "check_restart_persistence".into(),
            Self::OfflineDisconnectAndRetry { .. } => "offline_disconnect_and_retry".into(),
            Self::ReplayOfflineUiContract { .. } => "replay_offline_ui_contract".into(),
            Self::DecideApprovalRace { .. } => "decide_approval_race".into(),
        }
    }
}

pub fn redact_text(raw: &str) -> String {
    af_redact::RedactedText::redact(raw).into_inner()
}

pub fn redact_user_body(field: &str, raw: &str) -> String {
    let prefix = format!("redacted-{field}-");
    if let Some(rest) = raw.strip_prefix(&prefix)
        && rest.len() == 12
        && rest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return raw.to_owned();
    }
    format!("{prefix}{}", af_redact::sha256_short_hex(raw.as_bytes()))
}

pub fn redact_command(cmd: &JourneyCommand) -> JourneyCommand {
    match cmd {
        JourneyCommand::UpdateTone { preset, actor } => JourneyCommand::UpdateTone {
            preset: redact_text(preset),
            actor: *actor,
        },
        JourneyCommand::CreateBot {
            slug,
            display_name,
            actor,
        } => JourneyCommand::CreateBot {
            slug: redact_text(slug),
            display_name: redact_user_body("display", display_name),
            actor: *actor,
        },
        JourneyCommand::StartSessionTurn {
            provider,
            prompt,
            actor,
        } => JourneyCommand::StartSessionTurn {
            provider: *provider,
            prompt: redact_user_body("prompt", prompt),
            actor: *actor,
        },
        JourneyCommand::ReadSecrets { actor } => JourneyCommand::ReadSecrets { actor: *actor },
        JourneyCommand::ProvisionAndRevokeMobile { scope } => {
            JourneyCommand::ProvisionAndRevokeMobile {
                scope: redact_text(scope),
            }
        }
        JourneyCommand::CheckRestartPersistence => JourneyCommand::CheckRestartPersistence,
        JourneyCommand::OfflineDisconnectAndRetry {
            preset_after_reconnect,
        } => JourneyCommand::OfflineDisconnectAndRetry {
            preset_after_reconnect: redact_text(preset_after_reconnect),
        },
        JourneyCommand::ReplayOfflineUiContract {
            surface,
            cache_commit_sha,
            target_test_id,
            live_test_id,
            action_value,
        } => JourneyCommand::ReplayOfflineUiContract {
            surface: *surface,
            cache_commit_sha: redact_text(cache_commit_sha),
            target_test_id: redact_text(target_test_id),
            live_test_id: redact_text(live_test_id),
            action_value: redact_user_body("input", action_value),
        },
        JourneyCommand::DecideApprovalRace {
            request_key,
            first_decision,
            second_decision,
        } => JourneyCommand::DecideApprovalRace {
            request_key: redact_text(request_key),
            first_decision: *first_decision,
            second_decision: *second_decision,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratorConfig {
    pub seed: u64,
    pub surface: Surface,
    pub provider: ModelProvider,
    pub length: usize,
    pub build: BuildIdentity,
    pub class_b_off: bool,
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn pick(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() as usize) % bound
    }
}

pub fn other_build_sha(commit_sha: &str) -> String {
    let mut chars: Vec<char> = commit_sha.chars().collect();
    if let Some(first) = chars.first_mut() {
        *first = if *first == '0' { '1' } else { '0' };
    }
    chars.into_iter().collect()
}

pub fn generate_sequence(cfg: &GeneratorConfig) -> Vec<JourneyCommand> {
    let mut rng = SplitMix64(cfg.seed);
    let len = cfg.length.max(1);
    let presets = ["concise", "friendly", "default", "none"];
    let mut out = Vec::with_capacity(len);
    let mut has_revoked = false;
    let alt_sha = other_build_sha(&cfg.build.commit_sha);

    for step in 0..len {
        if step + 1 == len && len >= 3 {
            out.push(JourneyCommand::CheckRestartPersistence);
            continue;
        }
        let kind = rng.pick(9);
        let cmd = match kind {
            0 => {
                let actor = match rng.pick(3) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::Owner,
                };
                JourneyCommand::UpdateTone {
                    preset: presets[rng.pick(presets.len())].to_owned(),
                    actor,
                }
            }
            1 => {
                let slug = format!("sm-bot-{step}");
                let actor = match rng.pick(3) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::Owner,
                };
                JourneyCommand::CreateBot {
                    display_name: format!("StateModel {slug}"),
                    slug,
                    actor,
                }
            }
            2 => {
                let actor = match rng.pick(3) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::Owner,
                };
                JourneyCommand::StartSessionTurn {
                    provider: cfg.provider,
                    prompt: format!("seed-{:x}-step-{step}", cfg.seed),
                    actor,
                }
            }
            3 => {
                let actor = match rng.pick(4) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileStandard,
                    2 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::MobileStandard,
                };
                JourneyCommand::ReadSecrets { actor }
            }
            4 => {
                has_revoked = true;
                let scope = if rng.pick(2) == 0 {
                    "mobile:standard"
                } else {
                    "mobile:readonly"
                };
                JourneyCommand::ProvisionAndRevokeMobile {
                    scope: scope.to_owned(),
                }
            }
            5 => {
                let mode = rng.pick(3);
                let cache_commit_sha = if mode == 1 {
                    alt_sha.clone()
                } else {
                    cfg.build.commit_sha.clone()
                };
                let live_test_id = if mode == 2 {
                    "wrong-search-input".to_owned()
                } else {
                    "search-query-input".to_owned()
                };
                JourneyCommand::ReplayOfflineUiContract {
                    surface: cfg.surface,
                    cache_commit_sha,
                    target_test_id: "search-query-input".to_owned(),
                    live_test_id,
                    action_value: format!("query-{step}"),
                }
            }
            6 => {
                let first = if rng.pick(2) == 0 {
                    ApprovalDecision::Approve
                } else {
                    ApprovalDecision::Deny
                };
                let second = if rng.pick(2) == 0 {
                    ApprovalDecision::Deny
                } else {
                    ApprovalDecision::Approve
                };
                JourneyCommand::DecideApprovalRace {
                    request_key: format!("apr-{step}"),
                    first_decision: first,
                    second_decision: second,
                }
            }
            7 => JourneyCommand::OfflineDisconnectAndRetry {
                preset_after_reconnect: presets[rng.pick(presets.len())].to_owned(),
            },
            _ => JourneyCommand::CheckRestartPersistence,
        };
        out.push(cmd);
    }
    out
}

pub fn with_surface(commands: &[JourneyCommand], surface: Surface) -> Vec<JourneyCommand> {
    commands
        .iter()
        .cloned()
        .map(|cmd| match cmd {
            JourneyCommand::ReplayOfflineUiContract {
                cache_commit_sha,
                target_test_id,
                live_test_id,
                action_value,
                ..
            } => JourneyCommand::ReplayOfflineUiContract {
                surface,
                cache_commit_sha,
                target_test_id,
                live_test_id,
                action_value,
            },
            other => other,
        })
        .collect()
}

pub fn with_provider(commands: &[JourneyCommand], provider: ModelProvider) -> Vec<JourneyCommand> {
    commands
        .iter()
        .cloned()
        .map(|cmd| match cmd {
            JourneyCommand::StartSessionTurn { prompt, actor, .. } => {
                JourneyCommand::StartSessionTurn {
                    provider,
                    prompt,
                    actor,
                }
            }
            other => other,
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SideEffectCounts {
    pub provider_invocations: BTreeMap<String, usize>,
    pub total_provider_invocations: usize,
    pub persisted_bot_count: usize,
    pub settings_mutations: usize,
    pub rejected_mutation_attempts: usize,
    pub denied_side_effects: usize,
    pub approval_decisions: usize,
    pub offline_disconnects: usize,
    pub retry_attempts: usize,
    pub external_site_effects: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StepTrace {
    pub index: usize,
    pub command: JourneyCommand,
    pub accessibility_elements: Vec<TraceTargetDescriptor>,
    pub http_method: Option<String>,
    pub http_path: Option<String>,
    pub http_status: Option<u16>,
    pub server_result: Value,
    pub side_effects_after: SideEffectCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FailureSignature {
    pub code: String,
    pub failing_command_kind: String,
    pub http_method: Option<String>,
    pub http_path: Option<String>,
    pub http_status: Option<u16>,
    pub target_test_ids: Vec<String>,
    pub has_restart_result: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MismatchReport {
    pub step_index: usize,
    pub code: String,
    pub message: String,
    pub server_version: String,
    pub accessibility_elements: Vec<TraceTargetDescriptor>,
    pub server_result: Value,
    pub restart_result: Option<Value>,
    pub side_effects: SideEffectCounts,
    pub trace: Vec<StepTrace>,
}

fn normalize_signature_http_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() == 7
        && parts[0].is_empty()
        && parts[1] == "api"
        && parts[2] == "bots"
        && parts[4] == "approvals"
        && matches!(parts[6], "approve" | "deny")
    {
        return format!("/api/bots/{}/approvals/:id/:decision", parts[3]);
    }
    if parts.len() == 5
        && parts[0].is_empty()
        && parts[1] == "api"
        && parts[2] == "mobile"
        && parts[3] == "devices"
    {
        return "/api/mobile/devices/:id".to_owned();
    }
    path.to_owned()
}

impl MismatchReport {
    pub fn signature(&self) -> FailureSignature {
        let failing_step = self.trace.last();
        let failing_command_kind = failing_step
            .map(|s| s.command.kind_tag())
            .unwrap_or_else(|| "unknown".into());
        let http_method = failing_step.and_then(|s| s.http_method.clone());
        let http_path = failing_step
            .and_then(|s| s.http_path.as_deref())
            .map(normalize_signature_http_path);
        let http_status = failing_step.and_then(|s| s.http_status);
        let mut target_test_ids: Vec<String> = self
            .accessibility_elements
            .iter()
            .map(|t| t.test_id.clone())
            .collect();
        target_test_ids.sort();
        target_test_ids.dedup();
        FailureSignature {
            code: self.code.clone(),
            failing_command_kind,
            http_method,
            http_path,
            http_status,
            target_test_ids,
            has_restart_result: self.restart_result.is_some(),
        }
    }

    pub fn redacted(&self) -> Self {
        Self {
            step_index: self.step_index,
            code: self.code.clone(),
            message: redact_text(&self.message),
            server_version: redact_text(&self.server_version),
            accessibility_elements: self
                .accessibility_elements
                .iter()
                .map(redact_target)
                .collect(),
            server_result: redact_value(&self.server_result),
            restart_result: self.restart_result.as_ref().map(redact_value),
            side_effects: self.side_effects.clone(),
            trace: self.trace.iter().map(redact_step_trace).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    Pass {
        steps_executed: usize,
        side_effects: SideEffectCounts,
        restart_verified: bool,
        server_version: String,
    },
    Mismatch(Box<MismatchReport>),
    HarnessError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShrinkResult {
    pub original: Vec<JourneyCommand>,
    pub minimal: Vec<JourneyCommand>,
    pub initial_mismatch: MismatchReport,
    pub minimal_mismatch: MismatchReport,
    pub shrink_attempts: usize,
}

fn simplify_command(cmd: &JourneyCommand) -> Option<JourneyCommand> {
    match cmd {
        JourneyCommand::StartSessionTurn {
            provider,
            prompt,
            actor,
        } if prompt != "ok" => Some(JourneyCommand::StartSessionTurn {
            provider: *provider,
            prompt: "ok".to_owned(),
            actor: *actor,
        }),
        JourneyCommand::CreateBot {
            slug,
            display_name,
            actor,
        } if display_name != slug => Some(JourneyCommand::CreateBot {
            slug: slug.clone(),
            display_name: slug.clone(),
            actor: *actor,
        }),
        JourneyCommand::ReplayOfflineUiContract {
            surface,
            cache_commit_sha,
            target_test_id,
            live_test_id,
            action_value,
        } if action_value != "q" => Some(JourneyCommand::ReplayOfflineUiContract {
            surface: *surface,
            cache_commit_sha: cache_commit_sha.clone(),
            target_test_id: target_test_id.clone(),
            live_test_id: live_test_id.clone(),
            action_value: "q".to_owned(),
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShrinkPhase {
    PrefixCut,
    DeltaDebug {
        granularity: usize,
        start: usize,
        reduced: bool,
    },
    Simplify {
        index: usize,
    },
    Done,
}

struct ShrinkerState {
    original: Vec<JourneyCommand>,
    initial_mismatch: MismatchReport,
    initial_signature: FailureSignature,
    best: Vec<JourneyCommand>,
    best_mismatch: MismatchReport,
    attempts: usize,
    phase: ShrinkPhase,
}

impl ShrinkerState {
    fn new(original: &[JourneyCommand], initial_mismatch: MismatchReport) -> Self {
        let initial_signature = initial_mismatch.signature();
        Self {
            original: original.to_vec(),
            best: original.to_vec(),
            best_mismatch: initial_mismatch.clone(),
            initial_mismatch,
            initial_signature,
            attempts: 0,
            phase: ShrinkPhase::PrefixCut,
        }
    }

    fn next_candidate(&mut self) -> Option<Vec<JourneyCommand>> {
        loop {
            match self.phase {
                ShrinkPhase::PrefixCut => {
                    let prefix_len = (self.best_mismatch.step_index + 1).min(self.best.len());
                    if prefix_len > 0 && prefix_len < self.best.len() {
                        self.attempts += 1;
                        return Some(self.best[..prefix_len].to_vec());
                    }
                    self.phase = if self.best.len() > 1 {
                        ShrinkPhase::DeltaDebug {
                            granularity: 2,
                            start: 0,
                            reduced: false,
                        }
                    } else {
                        ShrinkPhase::Simplify { index: 0 }
                    };
                }
                ShrinkPhase::DeltaDebug {
                    granularity,
                    start,
                    reduced,
                } => {
                    if self.best.len() <= 1 {
                        self.phase = ShrinkPhase::Simplify { index: 0 };
                        continue;
                    }
                    let chunk_size = self.best.len().div_ceil(granularity);
                    if start < self.best.len() {
                        let end = (start + chunk_size).min(self.best.len());
                        self.phase = ShrinkPhase::DeltaDebug {
                            granularity,
                            start: end,
                            reduced,
                        };
                        if end - start < self.best.len() {
                            let mut cand = Vec::with_capacity(self.best.len() - (end - start));
                            cand.extend_from_slice(&self.best[..start]);
                            cand.extend_from_slice(&self.best[end..]);
                            if !cand.is_empty() {
                                self.attempts += 1;
                                return Some(cand);
                            }
                        }
                    } else if reduced {
                        self.phase = ShrinkPhase::DeltaDebug {
                            granularity,
                            start: 0,
                            reduced: false,
                        };
                    } else if granularity >= self.best.len() {
                        self.phase = ShrinkPhase::Simplify { index: 0 };
                    } else {
                        self.phase = ShrinkPhase::DeltaDebug {
                            granularity: (granularity * 2).min(self.best.len()),
                            start: 0,
                            reduced: false,
                        };
                    }
                }
                ShrinkPhase::Simplify { index } => {
                    if index >= self.best.len() {
                        self.phase = ShrinkPhase::Done;
                        return None;
                    }
                    self.phase = ShrinkPhase::Simplify { index: index + 1 };
                    if let Some(simpler) = simplify_command(&self.best[index]) {
                        let mut cand = self.best.clone();
                        cand[index] = simpler;
                        self.attempts += 1;
                        return Some(cand);
                    }
                }
                ShrinkPhase::Done => return None,
            }
        }
    }

    fn observe(&mut self, candidate: Vec<JourneyCommand>, outcome: RunOutcome) {
        let matched = match outcome {
            RunOutcome::Mismatch(rep) if rep.signature() == self.initial_signature => Some(*rep),
            _ => None,
        };
        match self.phase {
            ShrinkPhase::PrefixCut => {
                if let Some(rep) = matched {
                    self.best = candidate;
                    self.best_mismatch = rep;
                }
                self.phase = if self.best.len() > 1 {
                    ShrinkPhase::DeltaDebug {
                        granularity: 2,
                        start: 0,
                        reduced: false,
                    }
                } else {
                    ShrinkPhase::Simplify { index: 0 }
                };
            }
            ShrinkPhase::DeltaDebug { granularity, .. } => {
                if let Some(rep) = matched {
                    self.best = candidate;
                    self.best_mismatch = rep;
                    self.phase = ShrinkPhase::DeltaDebug {
                        granularity: (granularity - 1).max(2),
                        start: 0,
                        reduced: false,
                    };
                }
            }
            ShrinkPhase::Simplify { .. } => {
                if let Some(rep) = matched {
                    self.best = candidate;
                    self.best_mismatch = rep;
                }
            }
            ShrinkPhase::Done => {}
        }
    }

    fn finish(self) -> ShrinkResult {
        ShrinkResult {
            original: self.original,
            minimal: self.best,
            initial_mismatch: self.initial_mismatch,
            minimal_mismatch: self.best_mismatch,
            shrink_attempts: self.attempts,
        }
    }
}

pub async fn shrink_sequence<F, Fut>(
    original: &[JourneyCommand],
    initial_mismatch: MismatchReport,
    mut eval: F,
) -> ShrinkResult
where
    F: FnMut(Vec<JourneyCommand>) -> Fut,
    Fut: std::future::Future<Output = RunOutcome>,
{
    let mut state = ShrinkerState::new(original, initial_mismatch);
    while let Some(cand) = state.next_candidate() {
        let outcome = eval(cand.clone()).await;
        state.observe(cand, outcome);
    }
    state.finish()
}

pub fn shrink_sequence_sync<F>(
    original: &[JourneyCommand],
    initial_mismatch: MismatchReport,
    mut eval: F,
) -> ShrinkResult
where
    F: FnMut(&[JourneyCommand]) -> RunOutcome,
{
    let mut state = ShrinkerState::new(original, initial_mismatch);
    while let Some(cand) = state.next_candidate() {
        let outcome = eval(&cand);
        state.observe(cand, outcome);
    }
    state.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayBuildPolicy {
    #[default]
    SameBuildOnly,
    AllowCrossBuildFixVerification,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CounterexampleArtifact {
    pub schema_version: u32,
    pub seed: String,
    pub build: BuildIdentity,
    pub surface: Surface,
    pub provider: ModelProvider,
    pub class_b_off: bool,
    pub commands_redacted: bool,
    pub client_ui_evidence_complete: bool,
    pub pending_platform_issues: Vec<String>,
    pub original_commands: Vec<JourneyCommand>,
    pub minimal_commands: Vec<JourneyCommand>,
    pub failure_signature: FailureSignature,
    pub mismatch_code: String,
    pub mismatch_message: String,
    pub accessibility_elements: Vec<TraceTargetDescriptor>,
    pub server_result: Value,
    pub restart_result: Option<Value>,
    pub side_effects: SideEffectCounts,
    pub minimal_trace: Vec<StepTrace>,
    pub content_sha256: String,
    pub provenance: ExecutionProvenance,
    pub provenance_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_mac: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ContentDigestInput<'a> {
    schema_version: u32,
    seed: &'a str,
    build: &'a BuildIdentity,
    surface: Surface,
    provider: ModelProvider,
    class_b_off: bool,
    commands_redacted: bool,
    client_ui_evidence_complete: bool,
    pending_platform_issues: &'a [String],
    original_commands: &'a [JourneyCommand],
    minimal_commands: &'a [JourneyCommand],
    failure_signature: &'a FailureSignature,
    mismatch_code: &'a str,
    mismatch_message: &'a str,
    accessibility_elements: &'a [TraceTargetDescriptor],
    server_result: &'a Value,
    restart_result: &'a Option<Value>,
    side_effects: &'a SideEffectCounts,
    minimal_trace: &'a [StepTrace],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProvenanceDigestInput<'a> {
    content_sha256: &'a str,
    provenance: &'a ExecutionProvenance,
}

fn is_user_body_json_key(key: &str) -> bool {
    matches!(
        key,
        "displayName"
            | "display_name"
            | "prompt"
            | "instructionsMd"
            | "instructions_md"
            | "content"
            | "finalValue"
            | "actionValue"
            | "action_value"
            | "text"
            | "body"
    )
}

fn redact_value(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(redact_text(s)),
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let next = match v {
                        Value::String(s) if is_user_body_json_key(k) => {
                            Value::String(redact_user_body("body", s))
                        }
                        _ => redact_value(v),
                    };
                    (k.clone(), next)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn redact_target(target: &TraceTargetDescriptor) -> TraceTargetDescriptor {
    let mut out = target.clone();
    out.test_id = redact_text(&out.test_id);
    out.kind = redact_text(&out.kind);
    out.label = redact_text(&out.label);
    out.placeholder = redact_text(&out.placeholder);
    out.text = redact_text(&out.text);
    out.container = out.container.as_deref().map(redact_text);
    out
}

fn redact_step_trace(step: &StepTrace) -> StepTrace {
    StepTrace {
        index: step.index,
        command: redact_command(&step.command),
        accessibility_elements: step
            .accessibility_elements
            .iter()
            .map(redact_target)
            .collect(),
        http_method: step.http_method.clone(),
        http_path: step.http_path.as_deref().map(redact_text),
        http_status: step.http_status,
        server_result: redact_value(&step.server_result),
        side_effects_after: step.side_effects_after.clone(),
    }
}

impl CounterexampleArtifact {
    pub fn from_shrink(
        cfg: &GeneratorConfig,
        shrink: &ShrinkResult,
        provenance: ExecutionProvenance,
    ) -> Result<Self, String> {
        let env_key = ProvenanceSigningKey::from_env();
        Self::from_shrink_with_key(cfg, shrink, provenance, env_key.as_ref())
    }

    pub fn from_shrink_with_key(
        cfg: &GeneratorConfig,
        shrink: &ShrinkResult,
        mut provenance: ExecutionProvenance,
        signing_key: Option<&ProvenanceSigningKey>,
    ) -> Result<Self, String> {
        cfg.build.validate()?;
        if let Some(key) = signing_key {
            provenance.key_id = Some(key.key_id.clone());
        }
        let seed = format!("0x{:016x}", cfg.seed);
        let redacted_mismatch = shrink.minimal_mismatch.redacted();
        let failure_signature = redacted_mismatch.signature();
        let original_commands = shrink.original.iter().map(redact_command).collect();
        let minimal_commands = shrink.minimal.iter().map(redact_command).collect();
        let has_synthetic_elements = redacted_mismatch
            .accessibility_elements
            .iter()
            .any(is_synthetic_contract_descriptor);
        let client_ui_evidence_complete = matches!(
            provenance.client_kind,
            ClientExecutionKind::NativePlatformDriver
        ) && !has_synthetic_elements;
        let pending_platform_issues = if client_ui_evidence_complete {
            vec![]
        } else {
            PENDING_PLATFORM_ISSUES
                .iter()
                .map(|s| (*s).to_owned())
                .collect()
        };
        let mut artifact = Self {
            schema_version: STATE_MODEL_CONTRACT_VERSION,
            seed,
            build: cfg.build.clone(),
            surface: cfg.surface,
            provider: cfg.provider,
            class_b_off: cfg.class_b_off,
            commands_redacted: true,
            client_ui_evidence_complete,
            pending_platform_issues,
            original_commands,
            minimal_commands,
            failure_signature,
            mismatch_code: redacted_mismatch.code,
            mismatch_message: redacted_mismatch.message,
            accessibility_elements: redacted_mismatch.accessibility_elements,
            server_result: redacted_mismatch.server_result,
            restart_result: redacted_mismatch.restart_result,
            side_effects: redacted_mismatch.side_effects,
            minimal_trace: redacted_mismatch.trace,
            content_sha256: String::new(),
            provenance,
            provenance_sha256: String::new(),
            provenance_mac: None,
        };
        artifact.content_sha256 = artifact.compute_content_sha256()?;
        artifact.provenance_sha256 = artifact.compute_provenance_sha256()?;
        if let Some(key) = signing_key {
            artifact.provenance_mac = Some(artifact.compute_provenance_mac(key)?);
        }
        Ok(artifact)
    }

    pub fn compute_content_sha256(&self) -> Result<String, String> {
        let input = ContentDigestInput {
            schema_version: self.schema_version,
            seed: &self.seed,
            build: &self.build,
            surface: self.surface,
            provider: self.provider,
            class_b_off: self.class_b_off,
            commands_redacted: self.commands_redacted,
            client_ui_evidence_complete: self.client_ui_evidence_complete,
            pending_platform_issues: &self.pending_platform_issues,
            original_commands: &self.original_commands,
            minimal_commands: &self.minimal_commands,
            failure_signature: &self.failure_signature,
            mismatch_code: &self.mismatch_code,
            mismatch_message: &self.mismatch_message,
            accessibility_elements: &self.accessibility_elements,
            server_result: &self.server_result,
            restart_result: &self.restart_result,
            side_effects: &self.side_effects,
            minimal_trace: &self.minimal_trace,
        };
        let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        Ok(af_redact::sha256_hex(&bytes))
    }

    pub fn compute_provenance_sha256(&self) -> Result<String, String> {
        let input = ProvenanceDigestInput {
            content_sha256: &self.content_sha256,
            provenance: &self.provenance,
        };
        let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        Ok(af_redact::sha256_hex(&bytes))
    }

    pub fn compute_provenance_mac(&self, key: &ProvenanceSigningKey) -> Result<String, String> {
        let input = ProvenanceDigestInput {
            content_sha256: &self.content_sha256,
            provenance: &self.provenance,
        };
        let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        Ok(hmac_sha256_hex(&key.secret, &bytes))
    }

    pub fn verify_for_build(&self, expected_build: &BuildIdentity) -> Result<(), String> {
        let env_key = ProvenanceSigningKey::from_env();
        self.verify_with_policy(
            expected_build,
            ReplayBuildPolicy::SameBuildOnly,
            None,
            env_key.as_ref(),
        )
        .map(|_| ())
    }

    pub fn verify_with_policy(
        &self,
        expected_build: &BuildIdentity,
        policy: ReplayBuildPolicy,
        expected_class_b_off: Option<bool>,
        signing_key: Option<&ProvenanceSigningKey>,
    ) -> Result<bool, String> {
        if self.schema_version != STATE_MODEL_CONTRACT_VERSION {
            return Err(format!(
                "unsupported counterexample schemaVersion {}",
                self.schema_version
            ));
        }
        self.build.validate()?;
        expected_build.validate()?;
        if self.minimal_commands.is_empty() || self.original_commands.is_empty() {
            return Err("counterexample commands must be non-empty".into());
        }
        if self.minimal_commands.len() > self.original_commands.len() {
            return Err("minimal_commands cannot exceed original_commands".into());
        }
        if self.content_sha256 != self.compute_content_sha256()? {
            return Err("COUNTEREXAMPLE_CONTENT_DIGEST_MISMATCH".into());
        }
        if self.provenance_sha256 != self.compute_provenance_sha256()? {
            return Err("COUNTEREXAMPLE_PROVENANCE_DIGEST_MISMATCH".into());
        }
        require_class_a_authority(self.provenance.authority)?;
        if self.provenance.server_bin_sha256 != self.build.server_bin_sha256
            || self.provenance.runner_bin_sha256 != self.build.runner_bin_sha256
        {
            return Err("COUNTEREXAMPLE_PROVENANCE_BUILD_MISMATCH".into());
        }
        let has_synthetic = self
            .accessibility_elements
            .iter()
            .any(is_synthetic_contract_descriptor);
        if self.client_ui_evidence_complete
            && (self.provenance.client_kind == ClientExecutionKind::ServerApiContractOnly
                || has_synthetic)
        {
            return Err("COUNTEREXAMPLE_SYNTHETIC_UI_CLAIM_REJECTED".into());
        }
        let keyed_hmac_verified = match signing_key {
            Some(key) => {
                let Some(mac) = &self.provenance_mac else {
                    return Err(
                        "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID: missing provenance_mac"
                            .into(),
                    );
                };
                if self.provenance.key_id.as_deref() != Some(key.key_id.as_str()) {
                    return Err(
                        "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID: key_id mismatch".into(),
                    );
                }
                let expected_mac = self.compute_provenance_mac(key)?;
                if !constant_time_eq(mac, &expected_mac) {
                    return Err(
                        "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID: hmac verification failed"
                            .into(),
                    );
                }
                true
            }
            None => false,
        };
        if let Some(replay_class_b_off) = expected_class_b_off
            && self.class_b_off != replay_class_b_off
        {
            return Err(format!(
                "CLASS_B_MODE_MISMATCH: artifact class_b_off={} != replay class_b_off={replay_class_b_off}",
                self.class_b_off
            ));
        }
        if policy == ReplayBuildPolicy::SameBuildOnly
            && (!self.build.matches(expected_build)
                || self.provenance.server_bin_sha256 != expected_build.server_bin_sha256
                || self.provenance.runner_bin_sha256 != expected_build.runner_bin_sha256)
        {
            return Err(format!(
                "UI_BUILD_MISMATCH: artifact build {}:{} (srv={}) != expected {}:{} (srv={})",
                self.build.build_id,
                self.build.commit_sha,
                &self.build.server_bin_sha256[..12],
                expected_build.build_id,
                expected_build.commit_sha,
                &expected_build.server_bin_sha256[..12]
            ));
        }
        Ok(keyed_hmac_verified)
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<PathBuf, String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let filename = format!(
            "counterexample-{}-{}-{}.json",
            surface_name(self.surface),
            self.provider.as_str(),
            self.seed
        );
        let path = dir.join(filename);
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn load_and_verify(path: &Path, expected_build: &BuildIdentity) -> Result<Self, String> {
        let env_key = ProvenanceSigningKey::from_env();
        Self::load_and_verify_with_policy(
            path,
            expected_build,
            ReplayBuildPolicy::SameBuildOnly,
            None,
            env_key.as_ref(),
        )
        .map(|(artifact, _)| artifact)
    }

    pub fn load_and_verify_with_policy(
        path: &Path,
        expected_build: &BuildIdentity,
        policy: ReplayBuildPolicy,
        expected_class_b_off: Option<bool>,
        signing_key: Option<&ProvenanceSigningKey>,
    ) -> Result<(Self, bool), String> {
        let raw = fs::read_to_string(path).map_err(|e| format!("read counterexample: {e}"))?;
        let artifact: Self =
            serde_json::from_str(&raw).map_err(|e| format!("parse counterexample: {e}"))?;
        let keyed_hmac_verified = artifact.verify_with_policy(
            expected_build,
            policy,
            expected_class_b_off,
            signing_key,
        )?;
        Ok((artifact, keyed_hmac_verified))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StateModelRunReport {
    Passed {
        seed: String,
        surface: Surface,
        provider: ModelProvider,
        build: Box<BuildIdentity>,
        class_b_off: bool,
        client_kind: ClientExecutionKind,
        client_ui_evidence_complete: bool,
        pending_platform_issues: Vec<String>,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: Box<SideEffectCounts>,
    },
    Failed {
        artifact_path: Option<String>,
        shrink_attempts: usize,
        artifact: Box<CounterexampleArtifact>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReplayVerdict {
    Reproduced {
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_build: bool,
        keyed_hmac_verified: bool,
        expected_signature: FailureSignature,
        observed_mismatch: Box<MismatchReport>,
    },
    DifferentFailure {
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_build: bool,
        keyed_hmac_verified: bool,
        expected_signature: FailureSignature,
        observed_signature: FailureSignature,
        observed_mismatch: Box<MismatchReport>,
    },
    FixedPass {
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_build: bool,
        keyed_hmac_verified: bool,
        expected_signature: FailureSignature,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: SideEffectCounts,
    },
    FlakyPass {
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_build: bool,
        keyed_hmac_verified: bool,
        expected_signature: FailureSignature,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: SideEffectCounts,
    },
    HarnessError {
        error: String,
    },
}

fn surface_nodes(surface: Surface, test_id: &str, label: &str, kind: &str) -> Vec<SemanticNode> {
    vec![SemanticNode {
        surface,
        kind: kind.to_owned(),
        label: label.to_owned(),
        test_id: test_id.to_owned(),
        text: String::new(),
        placeholder: label.to_owned(),
        value: String::new(),
        secure: false,
        disabled: false,
        focused: false,
        selected: false,
        checked: None,
        container: Some(SYNTHETIC_CONTRACT_CONTAINER.to_owned()),
        bounds: Some([0, 0, 240, 40]),
    }]
}

fn synthetic_descriptor_for(
    surface: Surface,
    test_id: &str,
    label: &str,
    kind: &str,
) -> TraceTargetDescriptor {
    let nodes = surface_nodes(surface, test_id, label, kind);
    TraceTargetDescriptor::from_nodes(&nodes, 0).expect("single node descriptor")
}

fn start_sandbox_config(
    label: &str,
    paths: &RunnerPaths,
    class_b_off: bool,
    web_dir: Option<PathBuf>,
) -> SandboxLaunchConfig {
    let providers = ModelProvider::ALL
        .into_iter()
        .map(|p| (p.as_str().to_owned(), FakeProviderSpec::default()))
        .collect();
    let mut cfg = SandboxLaunchConfig::minimal(label, paths, providers);
    cfg.class_b_off = class_b_off;
    cfg.web_dir = web_dir;
    cfg
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PersistedStateSnapshot {
    preset: String,
    bot_ids: BTreeSet<String>,
    approvals: BTreeMap<String, String>,
    provider_invocations: usize,
    external_site_effects: usize,
}

async fn capture_persisted_snapshot(
    sb: &OutOfProcessSandbox,
    sites: &LocalSitesHarness,
    approval_bot_created: bool,
) -> Result<(PersistedStateSnapshot, Value), String> {
    let (snap_st, snap) = sb.request(Method::GET, "/api/snapshot", None).await?;
    if snap_st != StatusCode::OK {
        return Err(format!("GET /api/snapshot failed: {snap_st} {snap}"));
    }
    let preset = snap
        .pointer("/settings/responseStyle/preset")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();
    let (bots_st, bots_body) = sb.request(Method::GET, "/api/bots", None).await?;
    if bots_st != StatusCode::OK {
        return Err(format!("GET /api/bots failed: {bots_st} {bots_body}"));
    }
    let mut bot_ids = BTreeSet::new();
    if let Some(arr) = bots_body["bots"].as_array() {
        for item in arr {
            if let Some(id) = item["botId"].as_str() {
                bot_ids.insert(id.to_owned());
            }
        }
    }
    let mut approvals = BTreeMap::new();
    if approval_bot_created {
        let (apr_st, apr_body) = sb
            .request(
                Method::GET,
                &format!("/api/bots/{APPROVAL_BOT_ID}/approvals"),
                None,
            )
            .await?;
        if apr_st != StatusCode::OK {
            return Err(format!("GET bot approvals failed: {apr_st} {apr_body}"));
        }
        if let Some(arr) = apr_body["approvals"].as_array() {
            for item in arr {
                if let (Some(aid), Some(status)) =
                    (item["approvalId"].as_str(), item["status"].as_str())
                {
                    approvals.insert(aid.to_owned(), status.to_owned());
                }
            }
        }
    }
    let provider_invocations = sb.read_invocations_strict()?.len();
    let (blog, draft, pub_att) = sites.counts();
    let external_site_effects = blog + draft + pub_att;
    let summary = json!({
        "preset": preset,
        "botIds": bot_ids.iter().cloned().collect::<Vec<_>>(),
        "approvals": approvals,
        "providerInvocations": provider_invocations,
        "externalSiteEffects": external_site_effects,
    });
    Ok((
        PersistedStateSnapshot {
            preset,
            bot_ids,
            approvals,
            provider_invocations,
            external_site_effects,
        },
        summary,
    ))
}

async fn fetch_server_version(sb: &OutOfProcessSandbox) -> Result<String, String> {
    let (st, health) = sb.request(Method::GET, "/api/health", None).await?;
    if st != StatusCode::OK {
        return Err(format!("GET /api/health failed: {st} {health}"));
    }
    Ok(health["version"].as_str().unwrap_or("unknown").to_owned())
}

struct ModelOracle {
    server_version: String,
    expected_preset: String,
    created_bots: BTreeSet<String>,
    approval_bot_created: bool,
    expected_approvals: BTreeMap<String, String>,
    side_effects: SideEffectCounts,
    mobile_standard_token: Option<String>,
    mobile_readonly_token: Option<String>,
    revoked_token: Option<String>,
    restart_verified: bool,
    trace: Vec<StepTrace>,
}

impl ModelOracle {
    fn with_server_version(server_version: String) -> Self {
        Self {
            server_version,
            expected_preset: "default".to_owned(),
            created_bots: BTreeSet::new(),
            approval_bot_created: false,
            expected_approvals: BTreeMap::new(),
            side_effects: SideEffectCounts::default(),
            mobile_standard_token: None,
            mobile_readonly_token: None,
            revoked_token: None,
            restart_verified: false,
            trace: Vec::new(),
        }
    }
}

impl ModelOracle {
    async fn token_for(
        &mut self,
        sb: &OutOfProcessSandbox,
        actor: ModelActor,
    ) -> Result<Option<String>, String> {
        match actor {
            ModelActor::Owner => Ok(None),
            ModelActor::MobileStandard => {
                if let Some(tok) = &self.mobile_standard_token {
                    return Ok(Some(tok.clone()));
                }
                let tok = sb.provision_mobile_token("mobile:standard").await?;
                self.mobile_standard_token = Some(tok.clone());
                Ok(Some(tok))
            }
            ModelActor::MobileReadonly => {
                if let Some(tok) = &self.mobile_readonly_token {
                    return Ok(Some(tok.clone()));
                }
                let tok = sb.provision_mobile_token("mobile:readonly").await?;
                self.mobile_readonly_token = Some(tok.clone());
                Ok(Some(tok))
            }
            ModelActor::RevokedMobile => {
                if let Some(tok) = &self.revoked_token {
                    return Ok(Some(tok.clone()));
                }
                let tok = sb.provision_mobile_token("mobile:standard").await?;
                let (st, body) = sb
                    .request_with_token(Method::DELETE, "/api/mobile/devices/current", &tok, None)
                    .await?;
                if st != StatusCode::OK {
                    return Err(format!("revoke mobile token failed: {st} {body}"));
                }
                self.revoked_token = Some(tok.clone());
                Ok(Some(tok))
            }
        }
    }

    async fn send(
        &mut self,
        sb: &OutOfProcessSandbox,
        actor: ModelActor,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        match self.token_for(sb, actor).await? {
            Some(tok) => sb.request_with_token(method, path, &tok, body).await,
            None => sb.request(method, path, body).await,
        }
    }

    async fn ensure_approval_bot(&mut self, sb: &OutOfProcessSandbox) -> Result<(), String> {
        if self.approval_bot_created {
            return Ok(());
        }
        let body = json!({
            "botId": APPROVAL_BOT_ID,
            "slug": APPROVAL_BOT_ID,
            "displayName": "C50 Approval Bot",
            "role": "assistant",
            "agentHarness": "claude",
            "model": "claude-sonnet-4-6",
            "instructionsMd": "C50 approval race host bot"
        });
        let (st, resp) = sb.request(Method::POST, "/api/bots", Some(body)).await?;
        if st != StatusCode::CREATED {
            return Err(format!("create approval host bot failed: {st} {resp}"));
        }
        self.approval_bot_created = true;
        self.created_bots.insert(APPROVAL_BOT_ID.to_owned());
        self.side_effects.persisted_bot_count = self.created_bots.len();
        Ok(())
    }

    fn mismatch(
        &self,
        step_index: usize,
        code: &str,
        message: String,
        accessibility_elements: Vec<TraceTargetDescriptor>,
        server_result: Value,
        restart_result: Option<Value>,
    ) -> RunOutcome {
        RunOutcome::Mismatch(Box::new(
            MismatchReport {
                step_index,
                code: code.to_owned(),
                message,
                server_version: self.server_version.clone(),
                accessibility_elements,
                server_result,
                restart_result,
                side_effects: self.side_effects.clone(),
                trace: self.trace.clone(),
            }
            .redacted(),
        ))
    }

    fn record_step(
        &mut self,
        index: usize,
        command: JourneyCommand,
        accessibility_elements: Vec<TraceTargetDescriptor>,
        http: Option<(&str, &str, u16)>,
        server_result: Value,
    ) {
        let (http_method, http_path, http_status) = match http {
            Some((m, p, s)) => (Some(m.to_owned()), Some(p.to_owned()), Some(s)),
            None => (None, None, None),
        };
        self.trace.push(StepTrace {
            index,
            command: redact_command(&command),
            accessibility_elements: accessibility_elements.iter().map(redact_target).collect(),
            http_method,
            http_path: http_path.as_deref().map(redact_text),
            http_status,
            server_result: redact_value(&server_result),
            side_effects_after: self.side_effects.clone(),
        });
    }
}

fn check_denied_no_side_effect(
    oracle: &mut ModelOracle,
    step_index: usize,
    before: &PersistedStateSnapshot,
    after: &PersistedStateSnapshot,
    elements: &[TraceTargetDescriptor],
    after_summary: &Value,
) -> Option<RunOutcome> {
    if after != before {
        oracle.side_effects.denied_side_effects += 1;
        return Some(oracle.mismatch(
            step_index,
            "UNEXPECTED_SIDE_EFFECT",
            format!("persisted/external state mutated on rejected/offline action: before={before:?} after={after:?}"),
            elements.to_vec(),
            after_summary.clone(),
            None,
        ));
    }
    None
}

async fn check_live_invocations_match(
    sb: &OutOfProcessSandbox,
    oracle: &ModelOracle,
    step_index: usize,
    elements: &[TraceTargetDescriptor],
    server_result: &Value,
) -> Option<RunOutcome> {
    let recs = match sb.read_invocations_strict() {
        Ok(r) => r,
        Err(e) => return Some(RunOutcome::HarnessError(e)),
    };
    if recs.len() != oracle.side_effects.total_provider_invocations {
        return Some(oracle.mismatch(
            step_index,
            "UNEXPECTED_SIDE_EFFECT",
            format!(
                "provider invocation count {} != expected {}",
                recs.len(),
                oracle.side_effects.total_provider_invocations
            ),
            elements.to_vec(),
            server_result.clone(),
            None,
        ));
    }
    let mut actual_by_provider: BTreeMap<String, usize> = BTreeMap::new();
    for rec in &recs {
        *actual_by_provider.entry(rec.provider.clone()).or_insert(0) += 1;
    }
    if actual_by_provider != oracle.side_effects.provider_invocations {
        return Some(oracle.mismatch(
            step_index,
            "PROVIDER_ISOLATION_VIOLATION",
            format!(
                "provider invocation map {actual_by_provider:?} != expected {:?}",
                oracle.side_effects.provider_invocations
            ),
            elements.to_vec(),
            server_result.clone(),
            None,
        ));
    }
    None
}

enum OfflineUiContractResult {
    Ok(Vec<TraceTargetDescriptor>, Value),
    Mismatch {
        code: String,
        message: String,
        elements: Vec<TraceTargetDescriptor>,
        result: Value,
    },
    HarnessError(String),
}

async fn execute_offline_ui_contract_command(
    surface: Surface,
    cache_commit_sha: &str,
    target_test_id: &str,
    live_test_id: &str,
    action_value: &str,
    expected_build: &BuildIdentity,
    guard: GuardControl,
) -> OfflineUiContractResult {
    let recorded_nodes = surface_nodes(surface, target_test_id, "Search", "textbox");
    let expected_el =
        TraceTargetDescriptor::from_nodes(&recorded_nodes, 0).expect("recorded descriptor");
    let mut rec = match UiRecording::start(
        MODEL_LEASE_ID.to_owned(),
        cache_commit_sha.to_owned(),
        recorded_nodes,
        "",
    ) {
        Ok(r) => r,
        Err(e) => return OfflineUiContractResult::HarnessError(format!("UI_RECORDING_ERROR: {e}")),
    };
    if let Err(e) = rec
        .act(
            "@e1",
            Action::Fill {
                value: action_value.to_owned(),
            },
        )
        .await
    {
        return OfflineUiContractResult::HarnessError(format!("UI_RECORDING_ERROR: {e}"));
    }
    if let Err(e) = rec.assert_ref("@e1", None).await {
        return OfflineUiContractResult::HarnessError(format!("UI_RECORDING_ERROR: {e}"));
    }
    let bundle = match rec.bundle() {
        Ok(b) => b,
        Err(e) => return OfflineUiContractResult::HarnessError(format!("UI_RECORDING_ERROR: {e}")),
    };
    let cache_sha256 = af_redact::sha256_hex(bundle.as_bytes());
    let step = CachedUiStep {
        cache_sha256,
        lease_id: MODEL_LEASE_ID.to_owned(),
        commit_sha: cache_commit_sha.to_owned(),
        session_id: None,
    };

    let live_nodes = surface_nodes(surface, live_test_id, "Search", "textbox");
    let live_el = TraceTargetDescriptor::from_nodes(&live_nodes, 0).expect("live descriptor");
    let mut driver = SnapshotFixtureDriver::new(live_nodes);
    let check_commit =
        if guard == GuardControl::ObserveFault(ObservationFault::AllowBuildCacheMismatch) {
            None
        } else {
            Some(expected_build.commit_sha.as_str())
        };
    let strict_binding = guard != GuardControl::ObserveFault(ObservationFault::AllowWrongUiElement);
    let replay_res = step
        .replay_with_driver(bundle.as_bytes(), check_commit, strict_binding, &mut driver)
        .await;

    let build_differs = cache_commit_sha != expected_build.commit_sha;
    let element_differs = live_test_id != target_test_id;

    match (build_differs, element_differs, replay_res) {
        (true, _, Err(ReplayError::Harness(msg))) if msg.contains("UI_BUILD_MISMATCH") => {
            OfflineUiContractResult::Ok(
                vec![expected_el, live_el],
                json!({"offlineCacheContract": true, "replay": "rejected_build_mismatch", "detail": msg}),
            )
        }
        (true, _, Ok(_)) => OfflineUiContractResult::Mismatch {
            code: "UI_BUILD_MISMATCH_UNCAUGHT".to_owned(),
            message: format!(
                "stale cache for build '{cache_commit_sha}' succeeded on expected build '{}'",
                expected_build.commit_sha
            ),
            elements: vec![expected_el, live_el],
            result: json!({"offlineCacheContract": true, "replay": "unexpected_pass", "cacheCommitSha": cache_commit_sha, "expectedCommitSha": expected_build.commit_sha}),
        },
        (_, _, Err(ReplayError::Harness(msg))) => OfflineUiContractResult::HarnessError(msg),
        (true, _, Err(other)) => OfflineUiContractResult::Mismatch {
            code: "UI_BUILD_MISMATCH_WRONG_ERROR".to_owned(),
            message: other.to_string(),
            elements: vec![expected_el, live_el],
            result: json!({"offlineCacheContract": true, "replay": "wrong_error", "error": other.to_string()}),
        },
        (false, true, Err(ReplayError::Assertion(msg)))
            if msg.contains("UI_WRONG_ELEMENT") || msg.contains("TargetNotFound") =>
        {
            OfflineUiContractResult::Ok(
                vec![expected_el, live_el],
                json!({"offlineCacheContract": true, "replay": "rejected_wrong_element", "detail": msg}),
            )
        }
        (false, true, Ok(_)) => OfflineUiContractResult::Mismatch {
            code: "UI_WRONG_ELEMENT_UNCAUGHT".to_owned(),
            message: format!(
                "wrong element '{live_test_id}' succeeded for recorded target '{target_test_id}'"
            ),
            elements: vec![expected_el, live_el],
            result: json!({"offlineCacheContract": true, "replay": "unexpected_pass", "recordedTarget": target_test_id, "liveTarget": live_test_id}),
        },
        (false, true, Err(other)) => OfflineUiContractResult::Mismatch {
            code: "UI_WRONG_ELEMENT_WRONG_ERROR".to_owned(),
            message: other.to_string(),
            elements: vec![expected_el, live_el],
            result: json!({"offlineCacheContract": true, "replay": "wrong_error", "error": other.to_string()}),
        },
        (false, false, Ok(summary)) => OfflineUiContractResult::Ok(
            summary.touched_targets,
            json!({"offlineCacheContract": true, "replay": "ok", "operationsExecuted": summary.operations_executed, "finalValue": driver.nodes()[0].value}),
        ),
        (false, false, Err(err)) => OfflineUiContractResult::Mismatch {
            code: "UI_REPLAY_FAILED".to_owned(),
            message: err.to_string(),
            elements: vec![expected_el, live_el],
            result: json!({"offlineCacheContract": true, "replay": "failed", "error": err.to_string()}),
        },
    }
}

pub async fn run_sequence_against_real_server(
    commands: &[JourneyCommand],
    surface: Surface,
    build: &BuildIdentity,
    class_b_off: bool,
    guard: GuardControl,
    paths: &RunnerPaths,
) -> RunOutcome {
    if let Err(e) = build.validate() {
        return RunOutcome::HarnessError(e);
    }
    let sites =
        match LocalSitesHarness::start(&[LocalSiteKind::LocalFakeBlog], paths.fixtures_dir.clone())
            .await
        {
            Ok(s) => s,
            Err(e) => return RunOutcome::HarnessError(e),
        };
    let cfg = start_sandbox_config(
        &format!("c50-{}", surface_name(surface)),
        paths,
        class_b_off,
        None,
    );
    let mut sb = match OutOfProcessSandbox::start(cfg).await {
        Ok(sb) => sb,
        Err(e) => {
            sites.shutdown();
            return RunOutcome::HarnessError(e);
        }
    };
    let server_version = match fetch_server_version(&sb).await {
        Ok(v) => v,
        Err(e) => {
            sites.shutdown();
            sb.shutdown().await;
            return RunOutcome::HarnessError(e);
        }
    };
    let mut oracle = ModelOracle::with_server_version(server_version.clone());

    let outcome = async {
        for (idx, cmd) in commands.iter().enumerate() {
            match cmd {
                JourneyCommand::UpdateTone { preset, actor } => {
                    let elements = vec![
                        synthetic_descriptor_for(
                            surface,
                            "settings-tone-preset",
                            "Tone Preset",
                            "combobox",
                        ),
                        synthetic_descriptor_for(
                            surface,
                            "settings-save-btn",
                            "Save Settings",
                            "button",
                        ),
                    ];
                    let is_denied_actor =
                        matches!(actor, ModelActor::MobileReadonly | ModelActor::RevokedMobile);
                    let before = if is_denied_actor {
                        match capture_persisted_snapshot(&sb, &sites, oracle.approval_bot_created)
                            .await
                        {
                            Ok((snap, _)) => Some(snap),
                            Err(e) => return RunOutcome::HarnessError(e),
                        }
                    } else {
                        None
                    };
                    let body = json!({ "responseStyle": { "preset": preset } });
                    let (raw_st, resp) = match oracle
                        .send(&sb, *actor, Method::PATCH, "/api/settings", Some(body))
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let st = match (actor, guard) {
                        (
                            ModelActor::MobileReadonly,
                            GuardControl::ObserveFault(
                                ObservationFault::MutatedReadonlyMutationAccepted,
                            ),
                        ) => StatusCode::OK,
                        (
                            ModelActor::RevokedMobile,
                            GuardControl::ObserveFault(
                                ObservationFault::MutatedRevokedCredentialAccepted,
                            ),
                        ) => StatusCode::OK,
                        _ => raw_st,
                    };
                    let code = st.as_u16();
                    match actor {
                        ModelActor::Owner | ModelActor::MobileStandard => {
                            if st != StatusCode::OK {
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("PATCH", "/api/settings", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "STATE_DIVERGENCE",
                                    format!("{actor:?} PATCH /api/settings returned {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                            oracle.expected_preset = preset.clone();
                            oracle.side_effects.settings_mutations += 1;
                        }
                        ModelActor::MobileReadonly => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::FORBIDDEN {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("PATCH", "/api/settings", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "READONLY_MUTATION_ALLOWED",
                                    format!(
                                        "mobile:readonly PATCH /api/settings expected 403 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                        ModelActor::RevokedMobile => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::UNAUTHORIZED {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("PATCH", "/api/settings", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "REVOKED_CREDENTIAL_ACCEPTED",
                                    format!(
                                        "revoked token PATCH /api/settings expected 401 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                    }
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("PATCH", "/api/settings", code)),
                        resp.clone(),
                    );
                    if let Some(before_snap) = &before {
                        let (mut after_snap, after_summary) = match capture_persisted_snapshot(
                            &sb,
                            &sites,
                            oracle.approval_bot_created,
                        )
                        .await
                        {
                            Ok(v) => v,
                            Err(e) => return RunOutcome::HarnessError(e),
                        };
                        if guard
                            == GuardControl::ObserveFault(
                                ObservationFault::MutatedDeniedResponseLeftSideEffect,
                            )
                        {
                            after_snap.preset = format!("leaked-{preset}");
                        }
                        if let Some(fail) = check_denied_no_side_effect(
                            &mut oracle,
                            idx,
                            before_snap,
                            &after_snap,
                            &elements,
                            &after_summary,
                        ) {
                            return fail;
                        }
                    }
                    if let Some(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &resp).await
                    {
                        return fail;
                    }
                }
                JourneyCommand::CreateBot {
                    slug,
                    display_name,
                    actor,
                } => {
                    let elements = vec![
                        synthetic_descriptor_for(surface, "bot-create-name", "Bot Name", "textbox"),
                        synthetic_descriptor_for(
                            surface,
                            "bot-create-submit",
                            "Create Bot",
                            "button",
                        ),
                    ];
                    let is_denied_actor =
                        matches!(actor, ModelActor::MobileReadonly | ModelActor::RevokedMobile);
                    let before = if is_denied_actor {
                        match capture_persisted_snapshot(&sb, &sites, oracle.approval_bot_created)
                            .await
                        {
                            Ok((snap, _)) => Some(snap),
                            Err(e) => return RunOutcome::HarnessError(e),
                        }
                    } else {
                        None
                    };
                    let body = json!({
                        "botId": slug,
                        "slug": slug,
                        "displayName": display_name,
                        "role": "assistant",
                        "agentHarness": "claude",
                        "model": "claude-sonnet-4-6",
                        "instructionsMd": "C50 state model bot"
                    });
                    let (raw_st, resp) = match oracle
                        .send(&sb, *actor, Method::POST, "/api/bots", Some(body))
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let st = match (actor, guard) {
                        (
                            ModelActor::MobileReadonly,
                            GuardControl::ObserveFault(
                                ObservationFault::MutatedReadonlyMutationAccepted,
                            ),
                        ) => StatusCode::CREATED,
                        (
                            ModelActor::RevokedMobile,
                            GuardControl::ObserveFault(
                                ObservationFault::MutatedRevokedCredentialAccepted,
                            ),
                        ) => StatusCode::CREATED,
                        _ => raw_st,
                    };
                    let code = st.as_u16();
                    let already_exists = oracle.created_bots.contains(slug);
                    match actor {
                        ModelActor::Owner | ModelActor::MobileStandard => {
                            if already_exists {
                                if st == StatusCode::INTERNAL_SERVER_ERROR {
                                    oracle.record_step(
                                        idx,
                                        cmd.clone(),
                                        elements.clone(),
                                        Some(("POST", "/api/bots", code)),
                                        resp.clone(),
                                    );
                                    return oracle.mismatch(
                                        idx,
                                        "SERVER_500_ON_DUPLICATE_CONFLICT",
                                        format!(
                                            "duplicate POST /api/bots '{slug}' returned HTTP 500 instead of 409 Conflict"
                                        ),
                                        elements,
                                        resp,
                                        None,
                                    );
                                }
                                if st != StatusCode::CONFLICT {
                                    oracle.record_step(
                                        idx,
                                        cmd.clone(),
                                        elements.clone(),
                                        Some(("POST", "/api/bots", code)),
                                        resp.clone(),
                                    );
                                    return oracle.mismatch(
                                        idx,
                                        "STATE_DIVERGENCE",
                                        format!(
                                            "duplicate POST /api/bots '{slug}' expected 409 got {code}"
                                        ),
                                        elements,
                                        resp,
                                        None,
                                    );
                                }
                            } else {
                                if st != StatusCode::CREATED {
                                    oracle.record_step(
                                        idx,
                                        cmd.clone(),
                                        elements.clone(),
                                        Some(("POST", "/api/bots", code)),
                                        resp.clone(),
                                    );
                                    return oracle.mismatch(
                                        idx,
                                        "STATE_DIVERGENCE",
                                        format!("POST /api/bots '{slug}' expected 201 got {code}"),
                                        elements,
                                        resp,
                                        None,
                                    );
                                }
                                oracle.created_bots.insert(slug.clone());
                                oracle.side_effects.persisted_bot_count = oracle.created_bots.len();
                            }
                        }
                        ModelActor::MobileReadonly => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::FORBIDDEN {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/bots", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "READONLY_MUTATION_ALLOWED",
                                    format!("mobile:readonly POST /api/bots expected 403 got {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                        ModelActor::RevokedMobile => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::UNAUTHORIZED {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/bots", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "REVOKED_CREDENTIAL_ACCEPTED",
                                    format!("revoked token POST /api/bots expected 401 got {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                    }
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("POST", "/api/bots", code)),
                        resp.clone(),
                    );
                    if let Some(before_snap) = &before {
                        let (mut after_snap, after_summary) = match capture_persisted_snapshot(
                            &sb,
                            &sites,
                            oracle.approval_bot_created,
                        )
                        .await
                        {
                            Ok(v) => v,
                            Err(e) => return RunOutcome::HarnessError(e),
                        };
                        if guard
                            == GuardControl::ObserveFault(
                                ObservationFault::MutatedDeniedResponseLeftSideEffect,
                            )
                        {
                            after_snap.bot_ids.insert(slug.clone());
                        }
                        if let Some(fail) = check_denied_no_side_effect(
                            &mut oracle,
                            idx,
                            before_snap,
                            &after_snap,
                            &elements,
                            &after_summary,
                        ) {
                            return fail;
                        }
                    }
                    if let Some(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &resp).await
                    {
                        return fail;
                    }
                }
                JourneyCommand::StartSessionTurn {
                    provider,
                    prompt,
                    actor,
                } => {
                    let elements = vec![
                        synthetic_descriptor_for(
                            surface,
                            "session-prompt-input",
                            "Prompt",
                            "textbox",
                        ),
                        synthetic_descriptor_for(surface, "session-send-btn", "Send", "button"),
                    ];
                    let is_denied_actor =
                        matches!(actor, ModelActor::MobileReadonly | ModelActor::RevokedMobile);
                    let before = if is_denied_actor {
                        match capture_persisted_snapshot(&sb, &sites, oracle.approval_bot_created)
                            .await
                        {
                            Ok((snap, _)) => Some(snap),
                            Err(e) => return RunOutcome::HarnessError(e),
                        }
                    } else {
                        None
                    };
                    let cwd = sb.path("repos/main").display().to_string();
                    let body = json!({
                        "provider": provider.as_str(),
                        "text": prompt,
                        "cwd": cwd
                    });
                    let (raw_st, resp) = match oracle
                        .send(&sb, *actor, Method::POST, "/api/sessions", Some(body))
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let st = match (actor, guard) {
                        (
                            ModelActor::MobileReadonly,
                            GuardControl::ObserveFault(
                                ObservationFault::MutatedReadonlyMutationAccepted,
                            ),
                        ) => StatusCode::CREATED,
                        (
                            ModelActor::RevokedMobile,
                            GuardControl::ObserveFault(
                                ObservationFault::MutatedRevokedCredentialAccepted,
                            ),
                        ) => StatusCode::CREATED,
                        _ => raw_st,
                    };
                    let code = st.as_u16();
                    match actor {
                        ModelActor::Owner | ModelActor::MobileStandard => {
                            if st != StatusCode::CREATED {
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "STATE_DIVERGENCE",
                                    format!("POST /api/sessions expected 201 got {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                            let Some(sid) = resp["sessionId"].as_str() else {
                                return RunOutcome::HarnessError("missing sessionId".into());
                            };
                            let snap = match sb.wait_for_session_terminal(sid).await {
                                Ok(s) => s,
                                Err(e) => return RunOutcome::HarnessError(e),
                            };
                            if snap["turns"][0]["status"].as_str() != Some("completed") {
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    snap.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "SESSION_TURN_FAILED",
                                    format!("session {sid} turn status != completed"),
                                    elements,
                                    snap,
                                    None,
                                );
                            }
                            *oracle
                                .side_effects
                                .provider_invocations
                                .entry(provider.as_str().to_owned())
                                .or_insert(0) += 1;
                            oracle.side_effects.total_provider_invocations += 1;
                        }
                        ModelActor::MobileReadonly => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::FORBIDDEN {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "READONLY_MUTATION_ALLOWED",
                                    format!(
                                        "mobile:readonly POST /api/sessions expected 403 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                        ModelActor::RevokedMobile => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::UNAUTHORIZED {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "REVOKED_CREDENTIAL_ACCEPTED",
                                    format!(
                                        "revoked token POST /api/sessions expected 401 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                    }
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("POST", "/api/sessions", code)),
                        resp.clone(),
                    );
                    if let Some(before_snap) = &before {
                        let (after_snap, after_summary) = match capture_persisted_snapshot(
                            &sb,
                            &sites,
                            oracle.approval_bot_created,
                        )
                        .await
                        {
                            Ok(v) => v,
                            Err(e) => return RunOutcome::HarnessError(e),
                        };
                        if let Some(fail) = check_denied_no_side_effect(
                            &mut oracle,
                            idx,
                            before_snap,
                            &after_snap,
                            &elements,
                            &after_summary,
                        ) {
                            return fail;
                        }
                    }
                    if let Some(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &resp).await
                    {
                        return fail;
                    }
                }
                JourneyCommand::ReadSecrets { actor } => {
                    let elements = vec![synthetic_descriptor_for(
                        surface,
                        "settings-secrets-tab",
                        "Secrets",
                        "tab",
                    )];
                    let before = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok((snap, _)) => snap,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (raw_st, resp) = match oracle
                        .send(&sb, *actor, Method::GET, "/api/secrets", None)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let st = if *actor == ModelActor::RevokedMobile
                        && guard
                            == GuardControl::ObserveFault(
                                ObservationFault::MutatedRevokedCredentialAccepted,
                            ) {
                        StatusCode::OK
                    } else {
                        raw_st
                    };
                    let code = st.as_u16();
                    let expected = match actor {
                        ModelActor::Owner => StatusCode::OK,
                        ModelActor::MobileStandard | ModelActor::MobileReadonly => {
                            StatusCode::FORBIDDEN
                        }
                        ModelActor::RevokedMobile => StatusCode::UNAUTHORIZED,
                    };
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("GET", "/api/secrets", code)),
                        resp.clone(),
                    );
                    if st != expected {
                        let mismatch_code = if *actor == ModelActor::RevokedMobile {
                            "REVOKED_CREDENTIAL_ACCEPTED"
                        } else {
                            "SCOPE_BOUNDARY_VIOLATION"
                        };
                        return oracle.mismatch(
                            idx,
                            mismatch_code,
                            format!(
                                "{actor:?} GET /api/secrets expected {} got {code}",
                                expected.as_u16()
                            ),
                            elements,
                            resp,
                            None,
                        );
                    }
                    let (after, after_summary) = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if let Some(fail) = check_denied_no_side_effect(
                        &mut oracle,
                        idx,
                        &before,
                        &after,
                        &elements,
                        &after_summary,
                    ) {
                        return fail;
                    }
                }
                JourneyCommand::ProvisionAndRevokeMobile { scope } => {
                    let elements = vec![synthetic_descriptor_for(
                        surface,
                        "mobile-device-revoke-btn",
                        "Revoke Device",
                        "button",
                    )];
                    let tok = match sb.provision_mobile_token(scope).await {
                        Ok(t) => t,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (pre_st, _) = match sb
                        .request_with_token(Method::GET, "/api/bots", &tok, None)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if pre_st != StatusCode::OK {
                        return RunOutcome::HarnessError(format!(
                            "newly provisioned {scope} token rejected: {pre_st}"
                        ));
                    }
                    let (rev_st, rev_body) = match sb
                        .request_with_token(
                            Method::DELETE,
                            "/api/mobile/devices/current",
                            &tok,
                            None,
                        )
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if rev_st != StatusCode::OK {
                        return RunOutcome::HarnessError(format!(
                            "DELETE /api/mobile/devices/current failed: {rev_st} {rev_body}"
                        ));
                    }
                    oracle.revoked_token = Some(tok.clone());
                    let before = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok((snap, _)) => snap,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (raw_post_st, post_body) = match sb
                        .request_with_token(Method::GET, "/api/bots", &tok, None)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let post_st = if guard
                        == GuardControl::ObserveFault(
                            ObservationFault::MutatedRevokedCredentialAccepted,
                        ) {
                        StatusCode::OK
                    } else {
                        raw_post_st
                    };
                    let code = post_st.as_u16();
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("GET", "/api/bots", code)),
                        post_body.clone(),
                    );
                    if post_st != StatusCode::UNAUTHORIZED {
                        oracle.side_effects.denied_side_effects += 1;
                        return oracle.mismatch(
                            idx,
                            "REVOKED_CREDENTIAL_ACCEPTED",
                            format!("revoked {scope} token returned {code} instead of 401"),
                            elements,
                            post_body,
                            None,
                        );
                    }
                    let (after, after_summary) = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if let Some(fail) = check_denied_no_side_effect(
                        &mut oracle,
                        idx,
                        &before,
                        &after,
                        &elements,
                        &after_summary,
                    ) {
                        return fail;
                    }
                }
                JourneyCommand::OfflineDisconnectAndRetry {
                    preset_after_reconnect,
                } => {
                    let elements = vec![
                        synthetic_descriptor_for(
                            surface,
                            "connection-status",
                            "Connection Status",
                            "status",
                        ),
                        synthetic_descriptor_for(
                            surface,
                            "settings-save-btn",
                            "Save Settings",
                            "button",
                        ),
                    ];
                    let before = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok((snap, _)) => snap,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let mut ws = match WsClientPool::connect_all(sb.port, &["c50-ws".into()]).await
                    {
                        Ok(pool) => pool,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    ws.disconnect("c50-ws");
                    let offline_settings_url = format!("{}/api/settings", sb.base_url);
                    let offline_bots_url = format!("{}/api/bots", sb.base_url);
                    let offline_bot_slug = format!("offline-retry-bot-{idx}");
                    let offline_bot_body = json!({
                        "botId": offline_bot_slug,
                        "slug": offline_bot_slug,
                        "displayName": format!("Offline Retry {idx}"),
                        "role": "assistant",
                        "agentHarness": "claude",
                        "model": "claude-sonnet-4-6",
                        "instructionsMd": "offline retry non-idempotent probe"
                    });
                    sb.stop_server().await;
                    oracle.mobile_standard_token = None;
                    oracle.mobile_readonly_token = None;
                    let offline_settings_attempt = loopback_http(
                        Method::PATCH,
                        &offline_settings_url,
                        Some(SANDBOX_TOKEN),
                        Some(json!({ "responseStyle": { "preset": preset_after_reconnect } })),
                    )
                    .await;
                    match offline_settings_attempt {
                        Err(_) => oracle.side_effects.offline_disconnects += 1,
                        Ok(_) => {
                            return RunOutcome::HarnessError(
                                "offline PATCH unexpectedly connected while server was stopped"
                                    .into(),
                            );
                        }
                    }
                    let offline_bot_attempt = loopback_http(
                        Method::POST,
                        &offline_bots_url,
                        Some(SANDBOX_TOKEN),
                        Some(offline_bot_body.clone()),
                    )
                    .await;
                    match offline_bot_attempt {
                        Err(_) => oracle.side_effects.offline_disconnects += 1,
                        Ok(_) => {
                            return RunOutcome::HarnessError(
                                "offline POST /api/bots unexpectedly connected while server was stopped"
                                    .into(),
                            );
                        }
                    }
                    if let Err(e) = sb.restart_server(None).await {
                        return RunOutcome::HarnessError(e);
                    }
                    let (mut recovered, recovered_summary) = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if guard
                        == GuardControl::ObserveFault(
                            ObservationFault::MutatedOfflineGhostSideEffect,
                        )
                    {
                        recovered.external_site_effects += 1;
                    }
                    if recovered != before || recovered.bot_ids.contains(&offline_bot_slug) {
                        oracle.side_effects.denied_side_effects += 1;
                        let detail = json!({
                            "phase": "post_offline_before_retry",
                            "before": before.preset,
                            "recovered": recovered_summary,
                            "observedExternalEffects": recovered.external_site_effects,
                        });
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("PATCH", "/api/settings", 0)),
                            detail.clone(),
                        );
                        return oracle.mismatch(
                            idx,
                            "OFFLINE_GHOST_SIDE_EFFECT",
                            "state or external effect changed during offline disconnect before retry"
                                .into(),
                            elements,
                            detail,
                            None,
                        );
                    }
                    if let Err(e) = ws.reconnect(sb.port, "c50-ws", None).await {
                        return RunOutcome::HarnessError(e);
                    }
                    ws.drain();
                    let (retry_st, retry_resp) = match sb
                        .request(
                            Method::PATCH,
                            "/api/settings",
                            Some(json!({ "responseStyle": { "preset": preset_after_reconnect } })),
                        )
                        .await
                    {
                        Ok(r) => {
                            oracle.side_effects.retry_attempts += 1;
                            r
                        }
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if retry_st != StatusCode::OK {
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("PATCH", "/api/settings", retry_st.as_u16())),
                            retry_resp.clone(),
                        );
                        return oracle.mismatch(
                            idx,
                            "RETRY_FAILED_AFTER_RECONNECT",
                            format!(
                                "retry PATCH /api/settings after reconnect returned {}",
                                retry_st.as_u16()
                            ),
                            elements,
                            retry_resp,
                            None,
                        );
                    }
                    let ws_evt = ws
                        .wait_for_event_classified(
                            "c50-ws",
                            "settings.updated",
                            3000,
                            &BTreeMap::new(),
                        )
                        .await;
                    if let Err(err) = ws_evt {
                        match err {
                            CheckError::Harness(msg) => return RunOutcome::HarnessError(msg),
                            CheckError::Assertion(msg) => {
                                let detail = json!({
                                    "phase": "ws_reconnect_event",
                                    "retryStatus": retry_st.as_u16(),
                                    "error": msg,
                                });
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("PATCH", "/api/settings", retry_st.as_u16())),
                                    detail.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "WS_RECONNECT_EVENT_MISSING",
                                    format!("reconnected WS missed settings.updated: {msg}"),
                                    elements,
                                    detail,
                                    None,
                                );
                            }
                        }
                    }
                    let (retry_bot_st, retry_bot_resp) = match sb
                        .request(Method::POST, "/api/bots", Some(offline_bot_body))
                        .await
                    {
                        Ok(r) => {
                            oracle.side_effects.retry_attempts += 1;
                            r
                        }
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if retry_bot_st != StatusCode::CREATED {
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("POST", "/api/bots", retry_bot_st.as_u16())),
                            retry_bot_resp.clone(),
                        );
                        return oracle.mismatch(
                            idx,
                            "RETRY_NON_IDEMPOTENT_DUPLICATE_OR_FAILURE",
                            format!(
                                "retry POST /api/bots after offline disconnect expected 201 got {}",
                                retry_bot_st.as_u16()
                            ),
                            elements,
                            retry_bot_resp,
                            None,
                        );
                    }
                    oracle.created_bots.insert(offline_bot_slug);
                    oracle.side_effects.persisted_bot_count = oracle.created_bots.len();
                    oracle.expected_preset = preset_after_reconnect.clone();
                    oracle.side_effects.settings_mutations += 1;
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("PATCH", "/api/settings", retry_st.as_u16())),
                        json!({
                            "offlineFailedAsExpected": true,
                            "reconnected": true,
                            "retryStatus": retry_st.as_u16(),
                            "retryBotStatus": retry_bot_st.as_u16(),
                            "preset": preset_after_reconnect,
                        }),
                    );
                    if let Some(fail) = check_live_invocations_match(
                        &sb,
                        &oracle,
                        idx,
                        &elements,
                        &retry_resp,
                    )
                    .await
                    {
                        return fail;
                    }
                }
                JourneyCommand::CheckRestartPersistence => {
                    let elements = vec![synthetic_descriptor_for(
                        surface,
                        "app-restart-status",
                        "Server Status",
                        "status",
                    )];
                    if let Err(e) = sb.restart_server(None).await {
                        return RunOutcome::HarnessError(e);
                    }
                    oracle.mobile_standard_token = None;
                    oracle.mobile_readonly_token = None;
                    let (mut persisted, summary) = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if guard
                        == GuardControl::ObserveFault(ObservationFault::MutatedRestartStateDiverged)
                    {
                        persisted.preset = if oracle.expected_preset == "none" {
                            "friendly".to_owned()
                        } else {
                            "none".to_owned()
                        };
                    }
                    let mut revoked_post_restart_status: Option<u16> = None;
                    if let Some(rev_tok) = &oracle.revoked_token {
                        let (raw_st, body) = match sb
                            .request_with_token(Method::GET, "/api/bots", rev_tok, None)
                            .await
                        {
                            Ok(r) => r,
                            Err(e) => return RunOutcome::HarnessError(e),
                        };
                        let st = if guard
                            == GuardControl::ObserveFault(
                                ObservationFault::MutatedRevokedCredentialAccepted,
                            ) {
                            StatusCode::OK
                        } else {
                            raw_st
                        };
                        revoked_post_restart_status = Some(st.as_u16());
                        if st != StatusCode::UNAUTHORIZED {
                            let restart_info = json!({
                                "persisted": summary,
                                "revokedTokenStatusAfterRestart": st.as_u16(),
                                "body": body,
                            });
                            oracle.record_step(
                                idx,
                                cmd.clone(),
                                elements.clone(),
                                Some(("GET", "/api/bots", st.as_u16())),
                                restart_info.clone(),
                            );
                            return oracle.mismatch(
                                idx,
                                "REVOKED_CREDENTIAL_ACCEPTED",
                                format!(
                                    "revoked token survived restart with status {}",
                                    st.as_u16()
                                ),
                                elements,
                                restart_info.clone(),
                                Some(restart_info),
                            );
                        }
                    }
                    let restart_info = json!({
                        "persisted": summary,
                        "observedPreset": persisted.preset,
                        "expectedPreset": oracle.expected_preset,
                        "expectedBots": oracle.created_bots.iter().cloned().collect::<Vec<_>>(),
                        "expectedApprovals": oracle.expected_approvals,
                        "revokedTokenStatusAfterRestart": revoked_post_restart_status,
                    });
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("GET", "/api/snapshot", 200)),
                        restart_info.clone(),
                    );
                    if persisted.preset != oracle.expected_preset
                        || persisted.bot_ids != oracle.created_bots
                        || persisted.approvals != oracle.expected_approvals
                    {
                        return oracle.mismatch(
                            idx,
                            "RESTART_DIVERGENCE",
                            format!(
                                "post-restart mismatch: preset '{}' != '{}', bots {:?} != {:?}, approvals {:?} != {:?}",
                                persisted.preset,
                                oracle.expected_preset,
                                persisted.bot_ids,
                                oracle.created_bots,
                                persisted.approvals,
                                oracle.expected_approvals
                            ),
                            elements,
                            restart_info.clone(),
                            Some(restart_info),
                        );
                    }
                    oracle.restart_verified = true;
                }
                JourneyCommand::ReplayOfflineUiContract {
                    surface: cmd_surface,
                    cache_commit_sha,
                    target_test_id,
                    live_test_id,
                    action_value,
                } => {
                    match execute_offline_ui_contract_command(
                        *cmd_surface,
                        cache_commit_sha,
                        target_test_id,
                        live_test_id,
                        action_value,
                        build,
                        guard,
                    )
                    .await
                    {
                        OfflineUiContractResult::Ok(elements, result) => {
                            oracle.record_step(
                                idx,
                                cmd.clone(),
                                elements.clone(),
                                None,
                                result.clone(),
                            );
                            if let Some(fail) =
                                check_live_invocations_match(&sb, &oracle, idx, &elements, &result)
                                    .await
                            {
                                return fail;
                            }
                        }
                        OfflineUiContractResult::Mismatch {
                            code,
                            message,
                            elements,
                            result,
                        } => {
                            oracle.record_step(
                                idx,
                                cmd.clone(),
                                elements.clone(),
                                None,
                                result.clone(),
                            );
                            return oracle.mismatch(idx, &code, message, elements, result, None);
                        }
                        OfflineUiContractResult::HarnessError(err) => {
                            return RunOutcome::HarnessError(err);
                        }
                    }
                }
                JourneyCommand::DecideApprovalRace {
                    request_key,
                    first_decision,
                    second_decision,
                } => {
                    let elements = vec![
                        synthetic_descriptor_for(
                            surface,
                            "approval-approve-btn",
                            "Approve",
                            "button",
                        ),
                        synthetic_descriptor_for(surface, "approval-deny-btn", "Deny", "button"),
                    ];
                    if let Err(e) = oracle.ensure_approval_bot(&sb).await {
                        return RunOutcome::HarnessError(e);
                    }
                    let create_path = format!("/api/bots/{APPROVAL_BOT_ID}/approvals");
                    let (cr_st, created) = match sb
                        .request(
                            Method::POST,
                            &create_path,
                            Some(json!({
                                "runId": format!("run-{request_key}-{idx}"),
                                "stepId": format!("step-{request_key}-{idx}"),
                                "actionClass": "write_external",
                                "tool": "publish_post",
                                "target": request_key,
                            })),
                        )
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if cr_st != StatusCode::CREATED {
                        return RunOutcome::HarnessError(format!(
                            "POST {create_path} failed: {cr_st} {created}"
                        ));
                    }
                    let Some(aid) = created["approvalId"].as_str().map(str::to_owned) else {
                        return RunOutcome::HarnessError("missing approvalId".into());
                    };
                    let first_path = format!(
                        "/api/bots/{APPROVAL_BOT_ID}/approvals/{aid}/{}",
                        first_decision.endpoint_suffix()
                    );
                    let second_path = format!(
                        "/api/bots/{APPROVAL_BOT_ID}/approvals/{aid}/{}",
                        second_decision.endpoint_suffix()
                    );
                    let before_ro = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok((snap, _)) => snap,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (ro_st, _) = match oracle
                        .send(
                            &sb,
                            ModelActor::MobileReadonly,
                            Method::POST,
                            &first_path,
                            Some(json!({})),
                        )
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    oracle.side_effects.rejected_mutation_attempts += 1;
                    if ro_st != StatusCode::FORBIDDEN {
                        oracle.side_effects.denied_side_effects += 1;
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("POST", &first_path, ro_st.as_u16())),
                            json!({"approvalId": aid, "readonlyStatus": ro_st.as_u16()}),
                        );
                        return oracle.mismatch(
                            idx,
                            "READONLY_MUTATION_ALLOWED",
                            format!("mobile:readonly approval decision expected 403 got {}", ro_st.as_u16()),
                            elements,
                            json!({"approvalId": aid, "readonlyStatus": ro_st.as_u16()}),
                            None,
                        );
                    }
                    let (mut after_ro, after_ro_summary) = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if guard
                        == GuardControl::ObserveFault(
                            ObservationFault::MutatedDeniedResponseLeftSideEffect,
                        )
                    {
                        after_ro.approvals.insert(aid.clone(), "approved".into());
                    }
                    if let Some(fail) = check_denied_no_side_effect(
                        &mut oracle,
                        idx,
                        &before_ro,
                        &after_ro,
                        &elements,
                        &after_ro_summary,
                    ) {
                        return fail;
                    }
                    let (first_res, second_res) = tokio::join!(
                        sb.request(Method::POST, &first_path, Some(json!({}))),
                        sb.request(Method::POST, &second_path, Some(json!({})))
                    );
                    let (raw_first_st, first_body) = match first_res {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (raw_second_st, second_body) = match second_res {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (mut first_st, mut second_st) = (raw_first_st, raw_second_st);
                    if guard
                        == GuardControl::ObserveFault(
                            ObservationFault::MutatedApprovalSecondDecisionAccepted,
                        )
                    {
                        if first_st == StatusCode::CONFLICT {
                            first_st = StatusCode::OK;
                        } else {
                            second_st = StatusCode::OK;
                        }
                    }
                    let (persisted_after, _) = match capture_persisted_snapshot(
                        &sb,
                        &sites,
                        oracle.approval_bot_created,
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let observed_status = persisted_after.approvals.get(&aid).cloned();
                    let winning_expected = match (first_st, second_st) {
                        (StatusCode::OK, StatusCode::CONFLICT) => {
                            Some(first_decision.expected_status().to_owned())
                        }
                        (StatusCode::CONFLICT, StatusCode::OK) => {
                            Some(second_decision.expected_status().to_owned())
                        }
                        _ => None,
                    };
                    let recorded_status = if first_st == StatusCode::OK && second_st == StatusCode::OK {
                        200
                    } else if first_st == StatusCode::CONFLICT || second_st == StatusCode::CONFLICT {
                        409
                    } else {
                        second_st.as_u16()
                    };
                    let result = json!({
                        "approvalId": aid,
                        "concurrentRace": true,
                        "firstStatus": first_st.as_u16(),
                        "secondStatus": second_st.as_u16(),
                        "expectedPersistedStatus": winning_expected,
                        "observedPersistedStatus": observed_status,
                        "firstBody": first_body,
                        "secondBody": second_body,
                    });
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("POST", &second_path, recorded_status)),
                        result.clone(),
                    );
                    let Some(expected_status) = winning_expected else {
                        oracle.side_effects.denied_side_effects += 1;
                        return oracle.mismatch(
                            idx,
                            "APPROVAL_RACE_VIOLATION",
                            format!(
                                "concurrent approval race violated single-decision invariant (first={}, second={}, persisted={:?})",
                                first_st.as_u16(),
                                second_st.as_u16(),
                                observed_status
                            ),
                            elements,
                            result,
                            None,
                        );
                    };
                    if observed_status.as_deref() != Some(expected_status.as_str()) {
                        oracle.side_effects.denied_side_effects += 1;
                        return oracle.mismatch(
                            idx,
                            "APPROVAL_RACE_VIOLATION",
                            format!(
                                "real server approval race persisted {:?} != winning {expected_status}",
                                observed_status
                            ),
                            elements,
                            result,
                            None,
                        );
                    }
                    oracle.expected_approvals.insert(aid, expected_status);
                    oracle.side_effects.approval_decisions += 1;
                    oracle.side_effects.rejected_mutation_attempts += 1;
                    if let Some(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &result).await
                    {
                        return fail;
                    }
                }
            }
        }
        RunOutcome::Pass {
            steps_executed: commands.len(),
            side_effects: oracle.side_effects,
            restart_verified: oracle.restart_verified,
            server_version,
        }
    }
    .await;

    sites.shutdown();
    sb.shutdown().await;
    outcome
}

pub async fn record_live_browser_settings_bundle(
    web_dir: &Path,
    preset: &str,
    build: &BuildIdentity,
    class_b_off: bool,
    paths: &RunnerPaths,
) -> Result<(CachedUiStep, Vec<u8>), String> {
    build.validate()?;
    let app = OutOfProcessSandbox::start(start_sandbox_config(
        "c50-browser-app-rec",
        paths,
        class_b_off,
        Some(web_dir.to_path_buf()),
    ))
    .await?;
    let browser_host = OutOfProcessSandbox::start(start_sandbox_config(
        "c50-browser-ctl-rec",
        paths,
        class_b_off,
        None,
    ))
    .await?;
    let page_url = format!("{}/?token={SANDBOX_TOKEN}", app.base_url);
    let (st, created) = browser_host
        .request(
            Method::POST,
            "/api/qa/browser/sessions",
            Some(json!({ "url": page_url })),
        )
        .await?;
    if st != StatusCode::CREATED {
        browser_host.shutdown().await;
        app.shutdown().await;
        return Err(format!("open browser session failed: {st} {created}"));
    }
    let session_id = created["session"]["sessionId"]
        .as_str()
        .ok_or("missing browser sessionId")?
        .to_owned();
    let res = async {
        let live = LiveSurfaceDriver::new(
            Some(&browser_host.base_url),
            Some(&session_id),
            Some(SANDBOX_TOKEN.into()),
        );
        let mut rec = UiRecording::start_with_live_driver(
            MODEL_LEASE_ID.to_owned(),
            build.commit_sha.clone(),
            live,
        )
        .await?;
        let _ = rec
            .act(
                "@e1",
                Action::Select {
                    value: preset.to_owned(),
                },
            )
            .await?;
        let _ = rec.act("@e2", Action::Tap).await?;
        rec.assert_ref("@e1", None).await?;
        let bundle = rec.bundle()?;
        let bytes = bundle.into_bytes();
        let step = CachedUiStep {
            cache_sha256: af_redact::sha256_hex(&bytes),
            lease_id: MODEL_LEASE_ID.to_owned(),
            commit_sha: build.commit_sha.clone(),
            session_id: Some(session_id.clone()),
        };
        Ok::<_, String>((step, bytes))
    }
    .await;
    let _ = browser_host
        .request(
            Method::DELETE,
            &format!("/api/qa/browser/sessions/{session_id}"),
            None,
        )
        .await;
    browser_host.shutdown().await;
    app.shutdown().await;
    res
}

pub async fn verify_live_browser_replay_server_effect_and_restart(
    web_dir: &Path,
    cached: &CachedUiStep,
    bundle_bytes: &[u8],
    expected_preset: &str,
    expected_build: &BuildIdentity,
    class_b_off: bool,
    paths: &RunnerPaths,
) -> RunOutcome {
    if let Err(e) = expected_build.validate() {
        return RunOutcome::HarnessError(e);
    }
    let mut app = match OutOfProcessSandbox::start(start_sandbox_config(
        "c50-browser-app",
        paths,
        class_b_off,
        Some(web_dir.to_path_buf()),
    ))
    .await
    {
        Ok(sb) => sb,
        Err(e) => return RunOutcome::HarnessError(e),
    };
    let browser_host = match OutOfProcessSandbox::start(start_sandbox_config(
        "c50-browser-ctl",
        paths,
        class_b_off,
        None,
    ))
    .await
    {
        Ok(sb) => sb,
        Err(e) => {
            app.shutdown().await;
            return RunOutcome::HarnessError(e);
        }
    };
    let server_version = match fetch_server_version(&app).await {
        Ok(v) => v,
        Err(e) => {
            browser_host.shutdown().await;
            app.shutdown().await;
            return RunOutcome::HarnessError(e);
        }
    };
    let page_url = format!("{}/?token={SANDBOX_TOKEN}", app.base_url);
    let (st, created) = match browser_host
        .request(
            Method::POST,
            "/api/qa/browser/sessions",
            Some(json!({ "url": page_url })),
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            browser_host.shutdown().await;
            app.shutdown().await;
            return RunOutcome::HarnessError(e);
        }
    };
    if st != StatusCode::CREATED {
        browser_host.shutdown().await;
        app.shutdown().await;
        return RunOutcome::HarnessError(format!("open browser session failed: {st} {created}"));
    }
    let Some(session_id) = created["session"]["sessionId"].as_str().map(str::to_owned) else {
        browser_host.shutdown().await;
        app.shutdown().await;
        return RunOutcome::HarnessError("missing browser sessionId".into());
    };

    let mut driver = LiveSurfaceDriver::new(
        Some(&browser_host.base_url),
        Some(&session_id),
        Some(SANDBOX_TOKEN.into()),
    );
    let initial_live_elements = {
        use crate::ui_core::UiSurfaceDriver;
        match driver.observe().await {
            Ok(nodes) => (0..nodes.len())
                .filter_map(|i| TraceTargetDescriptor::from_nodes(nodes, i))
                .collect::<Vec<_>>(),
            Err(_) => vec![],
        }
    };
    let replay_res = cached
        .replay_with_driver(
            bundle_bytes,
            Some(&expected_build.commit_sha),
            true,
            &mut driver,
        )
        .await;
    let outcome = match replay_res {
        Err(ReplayError::Harness(msg)) if msg.contains("UI_BUILD_MISMATCH") => {
            RunOutcome::Mismatch(Box::new(
                MismatchReport {
                    step_index: 0,
                    code: "UI_BUILD_MISMATCH".into(),
                    message: msg,
                    server_version: server_version.clone(),
                    accessibility_elements: initial_live_elements,
                    server_result: json!({"clientKind": "live_browser_session"}),
                    restart_result: None,
                    side_effects: SideEffectCounts::default(),
                    trace: vec![],
                }
                .redacted(),
            ))
        }
        Err(ReplayError::Assertion(msg)) if msg.contains("UI_WRONG_ELEMENT") => {
            RunOutcome::Mismatch(Box::new(
                MismatchReport {
                    step_index: 0,
                    code: "UI_WRONG_ELEMENT".into(),
                    message: msg,
                    server_version: server_version.clone(),
                    accessibility_elements: initial_live_elements,
                    server_result: json!({"clientKind": "live_browser_session"}),
                    restart_result: None,
                    side_effects: SideEffectCounts::default(),
                    trace: vec![],
                }
                .redacted(),
            ))
        }
        Err(ReplayError::Assertion(msg)) => RunOutcome::Mismatch(Box::new(
            MismatchReport {
                step_index: 0,
                code: "UI_LIVE_REPLAY_ASSERTION_FAILED".into(),
                message: msg,
                server_version: server_version.clone(),
                accessibility_elements: initial_live_elements,
                server_result: json!({"clientKind": "live_browser_session"}),
                restart_result: None,
                side_effects: SideEffectCounts::default(),
                trace: vec![],
            }
            .redacted(),
        )),
        Err(ReplayError::Harness(msg)) => RunOutcome::HarnessError(msg),
        Ok(summary) => {
            let ops = summary.operations_executed;
            let elements = if summary.touched_targets.is_empty() {
                initial_live_elements
            } else {
                summary.touched_targets
            };
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut observed_preset = String::new();
            while Instant::now() < deadline {
                if let Ok((StatusCode::OK, snap)) =
                    app.request(Method::GET, "/api/snapshot", None).await
                {
                    observed_preset = snap
                        .pointer("/settings/responseStyle/preset")
                        .and_then(Value::as_str)
                        .unwrap_or("default")
                        .to_owned();
                    if observed_preset == expected_preset {
                        break;
                    }
                }
                sleep(Duration::from_millis(50)).await;
            }
            if observed_preset != expected_preset {
                RunOutcome::Mismatch(Box::new(
                    MismatchReport {
                        step_index: 0,
                        code: "CLIENT_UI_EFFECT_MISSING".into(),
                        message: format!(
                            "live browser UI executed {ops} ops but af-desk-server preset remained '{observed_preset}' != '{expected_preset}'"
                        ),
                        server_version: server_version.clone(),
                        accessibility_elements: elements,
                        server_result: json!({
                            "clientKind": "live_browser_session",
                            "operationsExecuted": ops,
                            "observedPreset": observed_preset,
                            "expectedPreset": expected_preset,
                        }),
                        restart_result: None,
                        side_effects: SideEffectCounts::default(),
                        trace: vec![],
                    }
                    .redacted(),
                ))
            } else if let Err(e) = app.restart_server(None).await {
                RunOutcome::HarnessError(e)
            } else {
                match app.request(Method::GET, "/api/snapshot", None).await {
                    Ok((StatusCode::OK, post_snap)) => {
                        let post_preset = post_snap
                            .pointer("/settings/responseStyle/preset")
                            .and_then(Value::as_str)
                            .unwrap_or("default")
                            .to_owned();
                        match app.read_invocations_strict() {
                            Err(e) => RunOutcome::HarnessError(e),
                            Ok(invocations) => {
                                let inv_count = invocations.len();
                                if post_preset != expected_preset {
                                    RunOutcome::Mismatch(Box::new(
                                        MismatchReport {
                                            step_index: 1,
                                            code: "RESTART_DIVERGENCE".into(),
                                            message: format!(
                                                "post-restart preset '{post_preset}' != '{expected_preset}'"
                                            ),
                                            server_version: server_version.clone(),
                                            accessibility_elements: elements,
                                            server_result: json!({"observedPreset": observed_preset}),
                                            restart_result: Some(
                                                json!({"postRestartPreset": post_preset}),
                                            ),
                                            side_effects: SideEffectCounts::default(),
                                            trace: vec![],
                                        }
                                        .redacted(),
                                    ))
                                } else if inv_count != 0 {
                                    RunOutcome::Mismatch(Box::new(
                                        MismatchReport {
                                            step_index: 1,
                                            code: "UNEXPECTED_MODEL_CALL_DURING_REPLAY".into(),
                                            message: format!(
                                                "offline UI replay triggered {inv_count} provider invocations"
                                            ),
                                            server_version: server_version.clone(),
                                            accessibility_elements: elements,
                                            server_result: json!({"providerInvocations": inv_count}),
                                            restart_result: Some(
                                                json!({"postRestartPreset": post_preset}),
                                            ),
                                            side_effects: SideEffectCounts::default(),
                                            trace: vec![],
                                        }
                                        .redacted(),
                                    ))
                                } else {
                                    RunOutcome::Pass {
                                        steps_executed: ops,
                                        side_effects: SideEffectCounts {
                                            settings_mutations: 1,
                                            ..SideEffectCounts::default()
                                        },
                                        restart_verified: true,
                                        server_version,
                                    }
                                }
                            }
                        }
                    }
                    Ok((st, body)) => RunOutcome::HarnessError(format!(
                        "post-restart GET /api/snapshot failed: {st} {body}"
                    )),
                    Err(e) => RunOutcome::HarnessError(e),
                }
            }
        }
    };

    let _ = browser_host
        .request(
            Method::DELETE,
            &format!("/api/qa/browser/sessions/{session_id}"),
            None,
        )
        .await;
    browser_host.shutdown().await;
    app.shutdown().await;
    outcome
}

pub async fn execute_and_shrink_real_server(
    cfg: &GeneratorConfig,
    guard: GuardControl,
    paths: &RunnerPaths,
    artifact_dir: Option<&Path>,
) -> Result<StateModelRunReport, String> {
    cfg.build.validate()?;
    let original = generate_sequence(cfg);
    match run_sequence_against_real_server(
        &original,
        cfg.surface,
        &cfg.build,
        cfg.class_b_off,
        guard,
        paths,
    )
    .await
    {
        RunOutcome::Pass {
            steps_executed,
            side_effects,
            restart_verified,
            ..
        } => Ok(StateModelRunReport::Passed {
            seed: format!("0x{:016x}", cfg.seed),
            surface: cfg.surface,
            provider: cfg.provider,
            build: Box::new(cfg.build.clone()),
            class_b_off: cfg.class_b_off,
            client_kind: ClientExecutionKind::ServerApiContractOnly,
            client_ui_evidence_complete: false,
            pending_platform_issues: PENDING_PLATFORM_ISSUES
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            steps_executed,
            restart_verified,
            side_effects: Box::new(side_effects),
        }),
        RunOutcome::Mismatch(initial) => {
            let shrink = shrink_sequence(&original, *initial, |cand| {
                let surface = cfg.surface;
                let build = cfg.build.clone();
                let class_b_off = cfg.class_b_off;
                let paths = paths.clone();
                async move {
                    run_sequence_against_real_server(
                        &cand,
                        surface,
                        &build,
                        class_b_off,
                        guard,
                        &paths,
                    )
                    .await
                }
            })
            .await;
            let provenance = ExecutionProvenance {
                authority: EvidenceAuthority::ClassARunner,
                client_kind: ClientExecutionKind::ServerApiContractOnly,
                server_version: shrink.minimal_mismatch.server_version.clone(),
                server_bin_sha256: cfg.build.server_bin_sha256.clone(),
                runner_bin_sha256: cfg.build.runner_bin_sha256.clone(),
                key_id: None,
            };
            let artifact = CounterexampleArtifact::from_shrink(cfg, &shrink, provenance)?;
            let artifact_path = artifact_dir
                .map(|dir| artifact.save_to_dir(dir))
                .transpose()?
                .map(|p| p.display().to_string());
            Ok(StateModelRunReport::Failed {
                artifact_path,
                shrink_attempts: shrink.shrink_attempts,
                artifact: Box::new(artifact),
            })
        }
        RunOutcome::HarnessError(err) => Err(redact_text(&err)),
    }
}

pub async fn replay_counterexample_against_real_server(
    artifact_path: &Path,
    expected_build: &BuildIdentity,
    class_b_off: bool,
    guard: GuardControl,
    paths: &RunnerPaths,
) -> Result<ReplayVerdict, String> {
    let env_key = ProvenanceSigningKey::from_env();
    replay_counterexample_with_policy(
        artifact_path,
        expected_build,
        ReplayBuildPolicy::SameBuildOnly,
        class_b_off,
        guard,
        paths,
        env_key.as_ref(),
    )
    .await
}

pub async fn replay_counterexample_with_policy(
    artifact_path: &Path,
    expected_build: &BuildIdentity,
    policy: ReplayBuildPolicy,
    class_b_off: bool,
    guard: GuardControl,
    paths: &RunnerPaths,
    signing_key: Option<&ProvenanceSigningKey>,
) -> Result<ReplayVerdict, String> {
    let (artifact, keyed_hmac_verified) = CounterexampleArtifact::load_and_verify_with_policy(
        artifact_path,
        expected_build,
        policy,
        Some(class_b_off),
        signing_key,
    )?;
    let same_build = artifact.build.matches(expected_build);
    let expected_sig = artifact.failure_signature.clone();
    let outcome = run_sequence_against_real_server(
        &artifact.minimal_commands,
        artifact.surface,
        expected_build,
        class_b_off,
        guard,
        paths,
    )
    .await;
    Ok(match outcome {
        RunOutcome::Pass {
            steps_executed,
            side_effects,
            restart_verified,
            ..
        } => {
            if same_build {
                ReplayVerdict::FlakyPass {
                    saved_class_b_off: artifact.class_b_off,
                    replay_class_b_off: class_b_off,
                    same_build,
                    keyed_hmac_verified,
                    expected_signature: expected_sig,
                    steps_executed,
                    restart_verified,
                    side_effects,
                }
            } else {
                ReplayVerdict::FixedPass {
                    saved_class_b_off: artifact.class_b_off,
                    replay_class_b_off: class_b_off,
                    same_build,
                    keyed_hmac_verified,
                    expected_signature: expected_sig,
                    steps_executed,
                    restart_verified,
                    side_effects,
                }
            }
        }
        RunOutcome::Mismatch(mismatch) => {
            let redacted = mismatch.redacted();
            let observed_sig = redacted.signature();
            if observed_sig == expected_sig {
                ReplayVerdict::Reproduced {
                    saved_class_b_off: artifact.class_b_off,
                    replay_class_b_off: class_b_off,
                    same_build,
                    keyed_hmac_verified,
                    expected_signature: expected_sig,
                    observed_mismatch: Box::new(redacted),
                }
            } else {
                ReplayVerdict::DifferentFailure {
                    saved_class_b_off: artifact.class_b_off,
                    replay_class_b_off: class_b_off,
                    same_build,
                    keyed_hmac_verified,
                    expected_signature: expected_sig,
                    observed_signature: observed_sig,
                    observed_mismatch: Box::new(redacted),
                }
            }
        }
        RunOutcome::HarnessError(err) => ReplayVerdict::HarnessError {
            error: redact_text(&err),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_build(hex_char: char) -> BuildIdentity {
        BuildIdentity {
            commit_sha: std::iter::repeat_n(hex_char, 40).collect(),
            build_id: format!("build-{hex_char}"),
            server_bin_sha256: std::iter::repeat_n(hex_char, 64).collect(),
            runner_bin_sha256: std::iter::repeat_n(hex_char, 64).collect(),
        }
    }

    fn test_provenance(build: &BuildIdentity) -> ExecutionProvenance {
        ExecutionProvenance {
            authority: EvidenceAuthority::ClassARunner,
            client_kind: ClientExecutionKind::ServerApiContractOnly,
            server_version: "0.2.0-test".into(),
            server_bin_sha256: build.server_bin_sha256.clone(),
            runner_bin_sha256: build.runner_bin_sha256.clone(),
            key_id: None,
        }
    }

    #[test]
    fn generator_is_deterministic_per_seed_and_separates_surface_and_provider() {
        let cfg = GeneratorConfig {
            seed: 0x50c50,
            surface: Surface::Ios,
            provider: ModelProvider::Agy,
            length: 12,
            build: test_build('a'),
            class_b_off: false,
        };
        let first = generate_sequence(&cfg);
        let second = generate_sequence(&cfg);
        assert_eq!(first, second);
        assert_eq!(first.len(), 12);
        assert_eq!(first.last(), Some(&JourneyCommand::CheckRestartPersistence));

        let on_web = with_surface(&first, Surface::Web);
        for cmd in &on_web {
            if let JourneyCommand::ReplayOfflineUiContract { surface, .. } = cmd {
                assert_eq!(*surface, Surface::Web);
            }
        }
        let on_codex = with_provider(&first, ModelProvider::Codex);
        for cmd in &on_codex {
            if let JourneyCommand::StartSessionTurn { provider, .. } = cmd {
                assert_eq!(*provider, ModelProvider::Codex);
            }
        }
    }

    #[tokio::test]
    async fn sync_and_async_shrink_share_exact_signature_filter_and_reject_drifted_failures() {
        let cmds = vec![
            JourneyCommand::CreateBot {
                slug: "ro-bot".into(),
                display_name: "RO".into(),
                actor: ModelActor::MobileReadonly,
            },
            JourneyCommand::UpdateTone {
                preset: "concise".into(),
                actor: ModelActor::Owner,
            },
            JourneyCommand::StartSessionTurn {
                provider: ModelProvider::Claude,
                prompt: "long-prompt-that-should-shrink".into(),
                actor: ModelActor::MobileReadonly,
            },
        ];
        let eval = |seq: &[JourneyCommand]| -> RunOutcome {
            let has_owner_tone = seq.iter().any(|c| {
                matches!(
                    c,
                    JourneyCommand::UpdateTone {
                        actor: ModelActor::Owner,
                        ..
                    }
                )
            });
            for (idx, cmd) in seq.iter().enumerate() {
                if let JourneyCommand::StartSessionTurn {
                    actor: ModelActor::MobileReadonly,
                    ..
                } = cmd
                    && has_owner_tone
                {
                    let trace = vec![StepTrace {
                        index: idx,
                        command: cmd.clone(),
                        accessibility_elements: vec![],
                        http_method: Some("POST".into()),
                        http_path: Some("/api/sessions".into()),
                        http_status: Some(201),
                        server_result: json!({"status": 201}),
                        side_effects_after: SideEffectCounts::default(),
                    }];
                    return RunOutcome::Mismatch(Box::new(MismatchReport {
                        step_index: idx,
                        code: "READONLY_MUTATION_ALLOWED".into(),
                        message: "readonly session allowed".into(),
                        server_version: "0.2.0-test".into(),
                        accessibility_elements: vec![],
                        server_result: json!({"status": 201}),
                        restart_result: None,
                        side_effects: SideEffectCounts::default(),
                        trace,
                    }));
                }
                if let JourneyCommand::CreateBot {
                    actor: ModelActor::MobileReadonly,
                    ..
                } = cmd
                    && !has_owner_tone
                {
                    let trace = vec![StepTrace {
                        index: idx,
                        command: cmd.clone(),
                        accessibility_elements: vec![],
                        http_method: Some("POST".into()),
                        http_path: Some("/api/bots".into()),
                        http_status: Some(201),
                        server_result: json!({"status": 201}),
                        side_effects_after: SideEffectCounts::default(),
                    }];
                    return RunOutcome::Mismatch(Box::new(MismatchReport {
                        step_index: idx,
                        code: "READONLY_MUTATION_ALLOWED".into(),
                        message: "different command same code".into(),
                        server_version: "0.2.0-test".into(),
                        accessibility_elements: vec![],
                        server_result: json!({"status": 201}),
                        restart_result: None,
                        side_effects: SideEffectCounts::default(),
                        trace,
                    }));
                }
            }
            RunOutcome::Pass {
                steps_executed: seq.len(),
                side_effects: SideEffectCounts::default(),
                restart_verified: false,
                server_version: "test".into(),
            }
        };
        let RunOutcome::Mismatch(initial) = eval(&cmds) else {
            panic!("expected initial mismatch");
        };
        let sync_res = shrink_sequence_sync(&cmds, (*initial).clone(), eval);
        let async_res = shrink_sequence(&cmds, *initial, |cand| async move { eval(&cand) }).await;
        assert_eq!(sync_res.minimal, async_res.minimal);
        assert_eq!(sync_res.shrink_attempts, async_res.shrink_attempts);
        assert_eq!(sync_res.minimal.len(), 2);
        assert_eq!(
            sync_res.minimal[0],
            JourneyCommand::UpdateTone {
                preset: "concise".into(),
                actor: ModelActor::Owner,
            }
        );
        assert_eq!(
            sync_res.minimal[1],
            JourneyCommand::StartSessionTurn {
                provider: ModelProvider::Claude,
                prompt: "ok".into(),
                actor: ModelActor::MobileReadonly,
            }
        );
    }

    #[test]
    fn counterexample_separates_content_from_provenance_and_redacts_commands_and_traces() {
        assert!(require_class_a_authority(EvidenceAuthority::ClassARunner).is_ok());
        assert!(
            require_class_a_authority(EvidenceAuthority::ExplorationMcp)
                .unwrap_err()
                .contains("EVIDENCE_AUTHORITY_REJECTED")
        );
        assert_eq!(
            hmac_sha256_hex(b"key", b"The quick brown fox jumps over the lazy dog"),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );

        let build_a = test_build('a');
        let build_b = test_build('b');
        let secret = ["gh", "p_", &"k".repeat(40)].concat();
        let private_body = "private-user-diary-note-99123";
        let key = ProvenanceSigningKey {
            key_id: "runner-key-v1".into(),
            secret: b"c50-test-runner-hmac-key-v1".to_vec(),
        };
        let wrong_key = ProvenanceSigningKey {
            key_id: "runner-key-v1".into(),
            secret: b"c50-other-runner-hmac-key-v2".to_vec(),
        };
        let cfg = GeneratorConfig {
            seed: 0x855,
            surface: Surface::Android,
            provider: ModelProvider::Codex,
            length: 2,
            build: build_a.clone(),
            class_b_off: true,
        };
        let cmd = JourneyCommand::StartSessionTurn {
            provider: ModelProvider::Codex,
            prompt: format!("{private_body} leak {secret} here"),
            actor: ModelActor::RevokedMobile,
        };
        let trace = vec![StepTrace {
            index: 0,
            command: cmd.clone(),
            accessibility_elements: vec![synthetic_descriptor_for(
                Surface::Android,
                "session-prompt-input",
                &format!("label {secret}"),
                "textbox",
            )],
            http_method: Some("POST".into()),
            http_path: Some("/api/sessions".into()),
            http_status: Some(201),
            server_result: json!({"echo": secret}),
            side_effects_after: SideEffectCounts::default(),
        }];
        let mismatch = MismatchReport {
            step_index: 0,
            code: "REVOKED_CREDENTIAL_ACCEPTED".into(),
            message: format!("revoked accepted {secret}"),
            server_version: "0.2.0-test".into(),
            accessibility_elements: trace[0].accessibility_elements.clone(),
            server_result: json!({"status": 201, "token": secret}),
            restart_result: None,
            side_effects: SideEffectCounts::default(),
            trace,
        };
        let shrink = ShrinkResult {
            original: vec![cmd.clone(), JourneyCommand::CheckRestartPersistence],
            minimal: vec![cmd],
            initial_mismatch: mismatch.clone(),
            minimal_mismatch: mismatch,
            shrink_attempts: 2,
        };
        let mut artifact = CounterexampleArtifact::from_shrink_with_key(
            &cfg,
            &shrink,
            test_provenance(&build_a),
            Some(&key),
        )
        .expect("artifact");
        let serialized = serde_json::to_string(&artifact).expect("json");
        assert!(!serialized.contains(&secret), "secret leaked: {serialized}");
        assert!(
            !serialized.contains(private_body),
            "private user body leaked: {serialized}"
        );
        assert!(serialized.contains("[REDACTED"), "{serialized}");
        assert!(artifact.commands_redacted);
        assert!(!artifact.client_ui_evidence_complete);
        assert!(
            artifact
                .accessibility_elements
                .iter()
                .all(is_synthetic_contract_descriptor)
        );
        assert!(
            artifact
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .expect("keyed verification")
        );
        assert!(
            artifact
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(false),
                    Some(&key)
                )
                .unwrap_err()
                .contains("CLASS_B_MODE_MISMATCH")
        );
        assert!(
            artifact
                .verify_with_policy(
                    &build_b,
                    ReplayBuildPolicy::AllowCrossBuildFixVerification,
                    Some(true),
                    Some(&key)
                )
                .expect("cross-build fix verification allowed")
        );
        assert!(
            artifact
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&wrong_key)
                )
                .unwrap_err()
                .contains("COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID")
        );

        let mut unsigned = artifact.clone();
        unsigned.provenance_mac = None;
        assert!(
            unsigned
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .unwrap_err()
                .contains("COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID")
        );

        let mut fake_complete = artifact.clone();
        fake_complete.client_ui_evidence_complete = true;
        fake_complete.content_sha256 = fake_complete.compute_content_sha256().expect("content");
        fake_complete.provenance_sha256 = fake_complete.compute_provenance_sha256().expect("prov");
        assert!(
            fake_complete
                .verify_with_policy(&build_a, ReplayBuildPolicy::SameBuildOnly, Some(true), None)
                .unwrap_err()
                .contains("COUNTEREXAMPLE_SYNTHETIC_UI_CLAIM_REJECTED")
        );

        assert!(artifact.verify_for_build(&build_a).is_ok());
        assert!(
            artifact
                .verify_for_build(&build_b)
                .unwrap_err()
                .contains("UI_BUILD_MISMATCH")
        );

        let mut bin_changed = build_a.clone();
        bin_changed.server_bin_sha256 = "f".repeat(64);
        assert!(
            artifact
                .verify_for_build(&bin_changed)
                .unwrap_err()
                .contains("UI_BUILD_MISMATCH")
        );

        let mut mcp_artifact = artifact.clone();
        mcp_artifact.provenance.authority = EvidenceAuthority::ExplorationMcp;
        mcp_artifact.provenance_sha256 = mcp_artifact.compute_provenance_sha256().expect("prov");
        assert!(
            mcp_artifact
                .verify_for_build(&build_a)
                .unwrap_err()
                .contains("EVIDENCE_AUTHORITY_REJECTED")
        );

        let mut bad_prov = artifact.clone();
        bad_prov.provenance.server_version = "forged".into();
        assert!(
            bad_prov
                .verify_for_build(&build_a)
                .unwrap_err()
                .contains("COUNTEREXAMPLE_PROVENANCE_DIGEST_MISMATCH")
        );

        artifact.mismatch_message.push_str("-tampered");
        assert!(
            artifact
                .verify_for_build(&build_a)
                .unwrap_err()
                .contains("COUNTEREXAMPLE_CONTENT_DIGEST_MISMATCH")
        );
    }

    #[test]
    fn check_denied_no_side_effect_catches_mutated_snapshot_despite_403() {
        let mut oracle = ModelOracle::with_server_version("0.2.0-test".into());
        let before = PersistedStateSnapshot {
            preset: "default".into(),
            bot_ids: BTreeSet::new(),
            approvals: BTreeMap::new(),
            provider_invocations: 0,
            external_site_effects: 0,
        };
        let mut after = before.clone();
        after.bot_ids.insert("leaked-bot".into());
        let elements = vec![synthetic_descriptor_for(
            Surface::Web,
            "bot-create-submit",
            "Create Bot",
            "button",
        )];
        let outcome = check_denied_no_side_effect(
            &mut oracle,
            0,
            &before,
            &after,
            &elements,
            &json!({"status": 403, "botIds": ["leaked-bot"]}),
        );
        assert!(
            matches!(
                outcome,
                Some(RunOutcome::Mismatch(ref m)) if m.code == "UNEXPECTED_SIDE_EFFECT"
            ),
            "403 response with mutated state must fail: {outcome:?}"
        );
        assert_eq!(oracle.side_effects.denied_side_effects, 1);
    }

    #[tokio::test]
    async fn offline_ui_recording_error_maps_to_harness_error_not_mismatch() {
        let build = test_build('a');
        let res = execute_offline_ui_contract_command(
            Surface::Web,
            "not-a-valid-hex-sha",
            "search-box",
            "search-box",
            "query",
            &build,
            GuardControl::Enforced,
        )
        .await;
        assert!(
            matches!(res, OfflineUiContractResult::HarnessError(ref e) if e.contains("UI_RECORDING_ERROR")),
            "recording error must be HarnessError, not product Mismatch"
        );
    }

    #[test]
    fn ws_reconnect_event_missing_records_step_and_preserves_signature() {
        let mut oracle = ModelOracle::with_server_version("0.2.0-test".into());
        let prev_el = vec![synthetic_descriptor_for(
            Surface::Web,
            "bot-create-submit",
            "Create Bot",
            "button",
        )];
        oracle.record_step(
            0,
            JourneyCommand::CreateBot {
                slug: "prev-bot".into(),
                display_name: "Prev".into(),
                actor: ModelActor::Owner,
            },
            prev_el,
            Some(("POST", "/api/bots", 201)),
            json!({"ok": true}),
        );
        let ws_el = vec![
            synthetic_descriptor_for(
                Surface::Web,
                "connection-status",
                "Connection Status",
                "status",
            ),
            synthetic_descriptor_for(Surface::Web, "settings-save-btn", "Save Settings", "button"),
        ];
        let detail = json!({"phase": "ws_reconnect_event", "retryStatus": 200, "error": "timeout"});
        oracle.record_step(
            1,
            JourneyCommand::OfflineDisconnectAndRetry {
                preset_after_reconnect: "friendly".into(),
            },
            ws_el.clone(),
            Some(("PATCH", "/api/settings", 200)),
            detail.clone(),
        );
        let RunOutcome::Mismatch(m) = oracle.mismatch(
            1,
            "WS_RECONNECT_EVENT_MISSING",
            "reconnected WS missed settings.updated: timeout".into(),
            ws_el,
            detail,
            None,
        ) else {
            panic!("expected mismatch");
        };
        let sig = m.signature();
        assert_eq!(sig.code, "WS_RECONNECT_EVENT_MISSING");
        assert_eq!(sig.failing_command_kind, "offline_disconnect_and_retry");
        assert_eq!(sig.http_method.as_deref(), Some("PATCH"));
        assert_eq!(sig.http_path.as_deref(), Some("/api/settings"));
        assert_eq!(sig.http_status, Some(200));
    }
}
