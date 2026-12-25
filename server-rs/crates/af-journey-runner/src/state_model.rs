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

pub const STATE_MODEL_CONTRACT_VERSION: u32 = 2;
pub const ISSUE_WEB_UI: &str = "#889";
pub const ISSUE_GPUI_UI: &str = "#891";
pub const ISSUE_ANDROID_UI: &str = "#893";
pub const ISSUE_IOS_UI: &str = "#895";
pub const PENDING_PLATFORM_ISSUES: [&str; 4] =
    [ISSUE_WEB_UI, ISSUE_GPUI_UI, ISSUE_ANDROID_UI, ISSUE_IOS_UI];
pub const SYNTHETIC_CONTRACT_CONTAINER: &str = "synthetic-api-contract";
pub const PROVENANCE_SIGNING_KEY_ENV: &str = "AF_JOURNEY_SIGNING_KEY";
pub const PROVENANCE_KEY_ID_ENV: &str = "AF_JOURNEY_SIGNING_KEY_ID";
pub const MIN_PROVENANCE_SIGNING_KEY_BYTES: usize = 16;
const PROVENANCE_MAC_DOMAIN_V2: &[u8] = b"af-journey-runner:state-model:v2:provenance-mac:";
const PROVENANCE_RUN_MAC_DOMAIN_V2: &[u8] = b"af-journey-runner:state-model:v2:current-run-mac:";
pub const FIX_CONFIRMATION_RUNS: usize = 2;
const MODEL_LEASE_ID: &str = "c50-state-model-lease";
const APPROVAL_BOT_ID: &str = "c50-approval-bot";

pub const ERR_PROVENANCE_KEY_MISSING: &str = "COUNTEREXAMPLE_PROVENANCE_KEY_MISSING";
pub const ERR_PROVENANCE_KEY_INVALID: &str = "COUNTEREXAMPLE_PROVENANCE_KEY_INVALID";
pub const ERR_PROVENANCE_KEY_MISMATCH: &str = "COUNTEREXAMPLE_PROVENANCE_KEY_MISMATCH";
pub const ERR_PROVENANCE_SIGNATURE_MISSING: &str = "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_MISSING";
pub const ERR_PROVENANCE_SIGNATURE_INVALID: &str = "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID";
pub const ERR_CONTENT_DIGEST_MISMATCH: &str = "COUNTEREXAMPLE_CONTENT_DIGEST_MISMATCH";
pub const ERR_PROVENANCE_DIGEST_MISMATCH: &str = "COUNTEREXAMPLE_PROVENANCE_DIGEST_MISMATCH";
pub const ERR_PROVENANCE_BUILD_MISMATCH: &str = "COUNTEREXAMPLE_PROVENANCE_BUILD_MISMATCH";
pub const ERR_SYNTHETIC_UI_CLAIM_REJECTED: &str = "COUNTEREXAMPLE_SYNTHETIC_UI_CLAIM_REJECTED";
pub const ERR_SURFACE_DRIVER_MISMATCH: &str = "COUNTEREXAMPLE_SURFACE_DRIVER_MISMATCH";
pub const ERR_PENDING_PLATFORMS_MISMATCH: &str = "COUNTEREXAMPLE_PENDING_PLATFORMS_MISMATCH";
pub const ERR_UI_EVIDENCE_INCONSISTENT: &str = "COUNTEREXAMPLE_UI_EVIDENCE_INCONSISTENT";
pub const ERR_INSUFFICIENT_COMPARABLE_EVIDENCE: &str =
    "COUNTEREXAMPLE_INSUFFICIENT_COMPARABLE_EVIDENCE";
pub const ERR_EVIDENCE_AUTHORITY_REJECTED: &str = "EVIDENCE_AUTHORITY_REJECTED";
pub const ERR_CLASS_B_MODE_MISMATCH: &str = "CLASS_B_MODE_MISMATCH";
pub const ERR_SERVER_BINARY_IDENTITY_MISMATCH: &str = "SERVER_BINARY_IDENTITY_MISMATCH";
pub const ERR_RUNNER_BINARY_IDENTITY_MISMATCH: &str = "RUNNER_BINARY_IDENTITY_MISMATCH";
pub const ERR_SERVER_BINARY_MISMATCH: &str = "SERVER_BINARY_MISMATCH";
pub const ERR_REPLAY_METADATA_MISMATCH: &str = "REPLAY_METADATA_MISMATCH";
pub const ERR_SCHEMA_V1_UNSUPPORTED: &str = "COUNTEREXAMPLE_SCHEMA_V1_UNSUPPORTED";
pub const ERR_SCHEMA_VERSION_UNSUPPORTED: &str = "COUNTEREXAMPLE_SCHEMA_VERSION_UNSUPPORTED";

pub const EXIT_CODE_TRUSTED_PASS: u8 = 0;
pub const EXIT_CODE_FAILURE_OR_REPRODUCED: u8 = 1;
pub const EXIT_CODE_HARNESS_OR_CONTRACT: u8 = 2;
pub const EXIT_CODE_DIFFERENT_FAILURE: u8 = 3;
pub const EXIT_CODE_FLAKY_PASS: u8 = 4;
pub const EXIT_CODE_SIGNATURE_REJECTED: u8 = 5;
pub const EXIT_CODE_UNTRUSTED_LOCAL: u8 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateModelError {
    ProvenanceRejected { code: &'static str, detail: String },
    ContractOrHarness { code: &'static str, detail: String },
}

impl StateModelError {
    pub fn provenance(code: &'static str, detail: impl Into<String>) -> Self {
        Self::ProvenanceRejected {
            code,
            detail: detail.into(),
        }
    }

    pub fn harness(code: &'static str, detail: impl Into<String>) -> Self {
        Self::ContractOrHarness {
            code,
            detail: detail.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::ProvenanceRejected { code, .. } | Self::ContractOrHarness { code, .. } => code,
        }
    }

    pub fn exit_code(&self) -> u8 {
        match self {
            Self::ProvenanceRejected { code, .. } if *code == ERR_PROVENANCE_KEY_MISSING => {
                EXIT_CODE_UNTRUSTED_LOCAL
            }
            Self::ProvenanceRejected { code, .. }
                if matches!(
                    *code,
                    ERR_PROVENANCE_KEY_INVALID
                        | ERR_PROVENANCE_KEY_MISMATCH
                        | ERR_PROVENANCE_SIGNATURE_MISSING
                        | ERR_PROVENANCE_SIGNATURE_INVALID
                        | ERR_CONTENT_DIGEST_MISMATCH
                        | ERR_PROVENANCE_DIGEST_MISMATCH
                        | ERR_PROVENANCE_BUILD_MISMATCH
                        | ERR_EVIDENCE_AUTHORITY_REJECTED
                ) =>
            {
                EXIT_CODE_SIGNATURE_REJECTED
            }
            Self::ProvenanceRejected { .. } | Self::ContractOrHarness { .. } => {
                EXIT_CODE_HARNESS_OR_CONTRACT
            }
        }
    }
}

impl std::fmt::Display for StateModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProvenanceRejected { code, detail }
            | Self::ContractOrHarness { code, detail } => write!(f, "{code}: {detail}"),
        }
    }
}

impl std::error::Error for StateModelError {}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedProvenance {
    pub authority: EvidenceAuthority,
    pub keyed_hmac_verified: bool,
}

pub fn require_class_a_authority(authority: EvidenceAuthority) -> Result<(), StateModelError> {
    match authority {
        EvidenceAuthority::ClassARunner => Ok(()),
        EvidenceAuthority::ExplorationMcp => Err(StateModelError::provenance(
            ERR_EVIDENCE_AUTHORITY_REJECTED,
            "exploration MCP cannot issue Class A verdict",
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientExecutionKind {
    LiveBrowserSession,
    NativeGpuiDriver,
    NativeAndroidDriver,
    NativeIosDriver,
    ServerApiContractOnly,
}

pub fn platform_issue_for_surface(surface: Surface) -> &'static str {
    match surface {
        Surface::Web => ISSUE_WEB_UI,
        Surface::Gpui => ISSUE_GPUI_UI,
        Surface::Android => ISSUE_ANDROID_UI,
        Surface::Ios => ISSUE_IOS_UI,
    }
}

impl ClientExecutionKind {
    pub fn expected_surface(self) -> Option<Surface> {
        match self {
            Self::LiveBrowserSession => Some(Surface::Web),
            Self::NativeGpuiDriver => Some(Surface::Gpui),
            Self::NativeAndroidDriver => Some(Surface::Android),
            Self::NativeIosDriver => Some(Surface::Ios),
            Self::ServerApiContractOnly => None,
        }
    }

    pub fn verified_platform_issue(self) -> Option<&'static str> {
        self.expected_surface().map(platform_issue_for_surface)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiEvidenceStatus {
    pub surface_ui_evidence_verified: bool,
    pub client_ui_evidence_complete: bool,
    pub pending_platform_issues: Vec<String>,
}

pub fn derive_single_surface_ui_evidence(
    surface: Surface,
    client_kind: ClientExecutionKind,
    accessibility_elements: &[TraceTargetDescriptor],
    minimal_trace: &[StepTrace],
) -> Result<UiEvidenceStatus, StateModelError> {
    if let Some(expected_surface) = client_kind.expected_surface()
        && expected_surface != surface
    {
        return Err(StateModelError::provenance(
            ERR_SURFACE_DRIVER_MISMATCH,
            format!(
                "client_kind {client_kind:?} requires surface {expected_surface:?}, got {surface:?}"
            ),
        ));
    }
    let has_synthetic = accessibility_elements
        .iter()
        .any(is_synthetic_contract_descriptor)
        || minimal_trace.iter().any(|step| {
            step.accessibility_elements
                .iter()
                .any(is_synthetic_contract_descriptor)
        });
    let surface_ui_evidence_verified = match client_kind {
        ClientExecutionKind::ServerApiContractOnly => false,
        ClientExecutionKind::LiveBrowserSession
        | ClientExecutionKind::NativeGpuiDriver
        | ClientExecutionKind::NativeAndroidDriver
        | ClientExecutionKind::NativeIosDriver => {
            if accessibility_elements.is_empty() || has_synthetic {
                return Err(StateModelError::provenance(
                    ERR_SYNTHETIC_UI_CLAIM_REJECTED,
                    "real UI driver requires non-empty non-synthetic accessibility_elements",
                ));
            }
            if accessibility_elements
                .iter()
                .any(|el| el.surface != surface)
                || minimal_trace.iter().any(|step| {
                    step.accessibility_elements
                        .iter()
                        .any(|el| el.surface != surface)
                })
            {
                return Err(StateModelError::provenance(
                    ERR_SURFACE_DRIVER_MISMATCH,
                    "accessibility_elements or minimal_trace surface disagrees with artifact surface",
                ));
            }
            true
        }
    };
    let verified_issue = if surface_ui_evidence_verified {
        client_kind.verified_platform_issue()
    } else {
        None
    };
    let pending_platform_issues: Vec<String> = PENDING_PLATFORM_ISSUES
        .iter()
        .filter(|issue| Some(**issue) != verified_issue)
        .map(|s| (*s).to_owned())
        .collect();
    let client_ui_evidence_complete = pending_platform_issues.is_empty();
    Ok(UiEvidenceStatus {
        surface_ui_evidence_verified,
        client_ui_evidence_complete,
        pending_platform_issues,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerBinaryIdentity {
    pub server_bin_sha256: String,
}

fn is_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn file_sha256_hex(path: &Path) -> Result<String, String> {
    use std::collections::VecDeque;
    use std::sync::{Mutex, OnceLock};

    const MAX_CACHE_ENTRIES: usize = 4;
    type CacheEntry = (PathBuf, Vec<u8>, String);
    static CACHE: OnceLock<Mutex<VecDeque<CacheEntry>>> = OnceLock::new();

    let bytes = fs::read(path).map_err(|e| format!("read binary '{}': {e}", path.display()))?;
    let cache = CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Ok(mut guard) = cache.lock()
        && let Some(pos) = guard.iter().position(|(cached_path, cached_bytes, _)| {
            cached_path == path && cached_bytes.as_slice() == bytes.as_slice()
        })
        && let Some(entry) = guard.remove(pos)
    {
        let hex = entry.2.clone();
        guard.push_back(entry);
        return Ok(hex);
    }
    let hex = af_redact::sha256_hex(&bytes);
    if let Ok(mut guard) = cache.lock() {
        if let Some(pos) = guard
            .iter()
            .position(|(cached_path, _, _)| cached_path == path)
        {
            guard.remove(pos);
        }
        while guard.len() >= MAX_CACHE_ENTRIES {
            guard.pop_front();
        }
        guard.push_back((path.to_path_buf(), bytes, hex.clone()));
    }
    Ok(hex)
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

impl ServerBinaryIdentity {
    pub fn from_binary_path(path: &Path) -> Result<Self, String> {
        let canonical = fs::canonicalize(path)
            .map_err(|e| format!("canonicalize server binary '{}': {e}", path.display()))?;
        let server_bin_sha256 = file_sha256_hex(&canonical)?;
        let identity = Self { server_bin_sha256 };
        identity.validate()?;
        Ok(identity)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !is_sha256_hex(&self.server_bin_sha256) {
            return Err("invalid server_bin_sha256".into());
        }
        Ok(())
    }

    pub fn same_server_binary(&self, other: &Self) -> bool {
        self.server_bin_sha256 == other.server_bin_sha256
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplayRunMetadata {
    pub commit_sha: String,
    pub build_id: String,
    pub runner_bin_sha256: String,
}

impl ReplayRunMetadata {
    pub fn from_runtime(
        paths: &RunnerPaths,
        server: &ServerBinaryIdentity,
        commit_sha: Option<&str>,
        build_id: Option<&str>,
    ) -> Result<Self, String> {
        server.validate()?;
        let canonical_runner = fs::canonicalize(&paths.runner_bin).map_err(|e| {
            format!(
                "canonicalize runner binary '{}': {e}",
                paths.runner_bin.display()
            )
        })?;
        let runner_bin_sha256 = file_sha256_hex(&canonical_runner)?;
        let commit_sha = match commit_sha.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sha) => sha.to_owned(),
            None => resolve_git_head_sha()?,
        };
        let build_id = match build_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => id.to_owned(),
            None => format!("srv-{}", &server.server_bin_sha256[..12]),
        };
        let meta = Self {
            commit_sha,
            build_id,
            runner_bin_sha256,
        };
        meta.validate()?;
        Ok(meta)
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_binding(&self.build_id, &self.commit_sha, None)
            .map_err(|e| format!("invalid replay run metadata: {e}"))?;
        if !is_sha256_hex(&self.runner_bin_sha256) {
            return Err("invalid runner_bin_sha256".into());
        }
        Ok(())
    }

    pub fn matches_metadata(&self, other: &Self) -> bool {
        self.commit_sha == other.commit_sha
            && self.build_id == other.build_id
            && self.runner_bin_sha256 == other.runner_bin_sha256
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeBuildContext {
    pub server: ServerBinaryIdentity,
    pub run_metadata: ReplayRunMetadata,
}

impl RuntimeBuildContext {
    pub fn from_runtime(
        paths: &RunnerPaths,
        commit_sha: Option<&str>,
        build_id: Option<&str>,
    ) -> Result<Self, String> {
        let server = ServerBinaryIdentity::from_binary_path(&paths.server_bin)?;
        let run_metadata = ReplayRunMetadata::from_runtime(paths, &server, commit_sha, build_id)?;
        Ok(Self {
            server,
            run_metadata,
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        self.server.validate()?;
        self.run_metadata.validate()
    }

    pub fn verify_matches_paths(&self, paths: &RunnerPaths) -> Result<(), StateModelError> {
        self.validate()
            .map_err(|e| StateModelError::harness("INVALID_RUNTIME_BUILD_CONTEXT", e))?;
        let actual_server = ServerBinaryIdentity::from_binary_path(&paths.server_bin)
            .map_err(|e| StateModelError::harness("SERVER_BINARY_READ_ERROR", e))?;
        if !self.server.same_server_binary(&actual_server) {
            return Err(StateModelError::harness(
                ERR_SERVER_BINARY_IDENTITY_MISMATCH,
                format!(
                    "claimed {} != on-disk {}",
                    &self.server.server_bin_sha256[..12],
                    &actual_server.server_bin_sha256[..12]
                ),
            ));
        }
        let canonical_runner = fs::canonicalize(&paths.runner_bin).map_err(|e| {
            StateModelError::harness(
                "RUNNER_BINARY_READ_ERROR",
                format!(
                    "canonicalize runner binary '{}': {e}",
                    paths.runner_bin.display()
                ),
            )
        })?;
        let actual_runner_sha = file_sha256_hex(&canonical_runner)
            .map_err(|e| StateModelError::harness("RUNNER_BINARY_READ_ERROR", e))?;
        if self.run_metadata.runner_bin_sha256 != actual_runner_sha {
            return Err(StateModelError::harness(
                ERR_RUNNER_BINARY_IDENTITY_MISMATCH,
                format!(
                    "claimed {} != on-disk {}",
                    &self.run_metadata.runner_bin_sha256[..12],
                    &actual_runner_sha[..12]
                ),
            ));
        }
        Ok(())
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

#[derive(Clone, Eq)]
pub struct ProvenanceSigningKey {
    key_id: String,
    secret: Vec<u8>,
}

impl std::fmt::Debug for ProvenanceSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvenanceSigningKey")
            .field("key_id", &self.key_id)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

impl PartialEq for ProvenanceSigningKey {
    fn eq(&self, other: &Self) -> bool {
        self.key_id == other.key_id && constant_time_eq_bytes(&self.secret, &other.secret)
    }
}

impl Drop for ProvenanceSigningKey {
    fn drop(&mut self) {
        for byte in &mut self.secret {
            *byte = 0;
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

fn validate_key_id(raw: &str) -> Result<String, StateModelError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed
            .bytes()
            .any(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')))
    {
        return Err(StateModelError::provenance(
            ERR_PROVENANCE_KEY_INVALID,
            "signing key_id must be 1..=128 ASCII [A-Za-z0-9._:-] chars",
        ));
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

fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl ProvenanceSigningKey {
    pub fn new(key_id: impl Into<String>, secret: Vec<u8>) -> Result<Self, StateModelError> {
        let key_id = validate_key_id(&key_id.into())?;
        if secret.len() < MIN_PROVENANCE_SIGNING_KEY_BYTES
            || secret.iter().all(|b| b.is_ascii_whitespace())
        {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_KEY_INVALID,
                format!(
                    "signing key must be at least {MIN_PROVENANCE_SIGNING_KEY_BYTES} non-whitespace bytes"
                ),
            ));
        }
        Ok(Self { key_id, secret })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn try_from_env() -> Result<Option<Self>, StateModelError> {
        let raw = match std::env::var(PROVENANCE_SIGNING_KEY_ENV) {
            Ok(v) => v,
            Err(std::env::VarError::NotPresent) => return Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(StateModelError::provenance(
                    ERR_PROVENANCE_KEY_INVALID,
                    format!("{PROVENANCE_SIGNING_KEY_ENV} must be valid UTF-8"),
                ));
            }
        };
        if raw.is_empty() {
            return Ok(None);
        }
        let key_id = match std::env::var(PROVENANCE_KEY_ID_ENV) {
            Ok(v) if !v.trim().is_empty() => v,
            Ok(_) | Err(std::env::VarError::NotPresent) => "runner-env-v1".into(),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(StateModelError::provenance(
                    ERR_PROVENANCE_KEY_INVALID,
                    format!("{PROVENANCE_KEY_ID_ENV} must be valid UTF-8"),
                ));
            }
        };
        Self::new(key_id, raw.into_bytes()).map(Some)
    }

    pub fn from_env_strict() -> Result<Self, StateModelError> {
        Self::try_from_env()?.ok_or_else(|| {
            StateModelError::provenance(
                ERR_PROVENANCE_KEY_MISSING,
                format!("{PROVENANCE_SIGNING_KEY_ENV} is required for ClassARunner trust mode"),
            )
        })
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

pub fn redact_text_with_key(raw: &str, signing_key: Option<&ProvenanceSigningKey>) -> String {
    let redacted = redact_text(raw);
    match signing_key {
        Some(key) => key.scrub_from_text(&redacted),
        None => redacted,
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
    let mut inner_hash = sha256_bytes(&inner);

    let mut outer = Vec::with_capacity(96);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    let mac = af_redact::sha256_hex(&outer);

    block_key.fill(0);
    ipad.fill(0);
    opad.fill(0);
    inner.fill(0);
    inner_hash.fill(0);
    outer.fill(0);
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    mac
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    constant_time_eq_bytes(a.as_bytes(), b.as_bytes())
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
    MutatedCommitDropRetryDuplicateRow,
    MutatedDuplicateBotServer500,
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
    pub build: RuntimeBuildContext,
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
    let alt_sha = other_build_sha(&cfg.build.run_metadata.commit_sha);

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
                    cfg.build.run_metadata.commit_sha.clone()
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
    pub commit_drop_retries: usize,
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
    if parts.len() == 7
        && parts[0].is_empty()
        && parts[1] == "api"
        && parts[2] == "bots"
        && parts[4] == "tools"
        && parts[5] == "receipts"
        && !parts[6].is_empty()
    {
        return format!("/api/bots/{}/tools/receipts/:callId", parts[3]);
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
    pub server: ServerBinaryIdentity,
    pub run_metadata: ReplayRunMetadata,
    pub surface: Surface,
    pub provider: ModelProvider,
    pub class_b_off: bool,
    pub commands_redacted: bool,
    pub surface_ui_evidence_verified: bool,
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
    server: &'a ServerBinaryIdentity,
    run_metadata: &'a ReplayRunMetadata,
    surface: Surface,
    provider: ModelProvider,
    class_b_off: bool,
    commands_redacted: bool,
    surface_ui_evidence_verified: bool,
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProvenanceMacInput<'a> {
    schema_version: u32,
    content_sha256: &'a str,
    provenance_sha256: &'a str,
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

fn redact_optional_user_body(field: &str, raw: &str) -> String {
    if raw.is_empty() {
        String::new()
    } else {
        redact_user_body(field, &redact_text(raw))
    }
}

fn redact_target(target: &TraceTargetDescriptor) -> TraceTargetDescriptor {
    let mut out = target.clone();
    out.test_id = redact_text(&out.test_id);
    out.kind = redact_text(&out.kind);
    out.label = redact_optional_user_body("label", &out.label);
    out.placeholder = redact_optional_user_body("placeholder", &out.placeholder);
    out.text = redact_optional_user_body("text", &out.text);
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyV1Inspection {
    pub schema_version: u32,
    pub seed: Option<String>,
    pub mismatch_code: Option<String>,
    pub has_server_bin_sha256: bool,
    pub has_provenance_mac: bool,
    pub eligible_for_trusted_verdict: bool,
}

pub fn inspect_legacy_v1_artifact(raw: &str) -> Result<LegacyV1Inspection, StateModelError> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| StateModelError::harness("COUNTEREXAMPLE_PARSE_ERROR", e.to_string()))?;
    let version = val
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            StateModelError::harness(
                ERR_SCHEMA_VERSION_UNSUPPORTED,
                "missing integer schemaVersion",
            )
        })?;
    if version != 1 {
        return Err(StateModelError::harness(
            ERR_SCHEMA_VERSION_UNSUPPORTED,
            format!("expected legacy schemaVersion 1, got {version}"),
        ));
    }
    let has_server_bin_sha256 = val
        .pointer("/build/serverBinSha256")
        .and_then(Value::as_str)
        .is_some_and(is_sha256_hex);
    let has_provenance_mac = val
        .get("provenanceMac")
        .and_then(Value::as_str)
        .is_some_and(is_sha256_hex);
    Ok(LegacyV1Inspection {
        schema_version: 1,
        seed: val.get("seed").and_then(Value::as_str).map(str::to_owned),
        mismatch_code: val
            .get("mismatchCode")
            .and_then(Value::as_str)
            .map(str::to_owned),
        has_server_bin_sha256,
        has_provenance_mac,
        eligible_for_trusted_verdict: false,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PassedRunMacInput<'a> {
    schema_version: u32,
    status: &'static str,
    authority: EvidenceAuthority,
    key_id: &'a str,
    keyed_hmac_verified: bool,
    seed: &'a str,
    surface: Surface,
    provider: ModelProvider,
    server: &'a ServerBinaryIdentity,
    run_metadata: &'a ReplayRunMetadata,
    class_b_off: bool,
    client_kind: ClientExecutionKind,
    surface_ui_evidence_verified: bool,
    client_ui_evidence_complete: bool,
    pending_platform_issues: &'a [String],
    steps_executed: usize,
    restart_verified: bool,
    side_effects: &'a SideEffectCounts,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum ReplayVerdictMacInput<'a> {
    Reproduced {
        schema_version: u32,
        authority: EvidenceAuthority,
        key_id: &'a str,
        artifact_content_sha256: &'a str,
        saved_server: &'a ServerBinaryIdentity,
        replay_server: &'a ServerBinaryIdentity,
        replay_run_metadata: &'a ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        expected_signature: &'a FailureSignature,
        observed_mismatch: &'a MismatchReport,
    },
    DifferentFailure {
        schema_version: u32,
        authority: EvidenceAuthority,
        key_id: &'a str,
        artifact_content_sha256: &'a str,
        saved_server: &'a ServerBinaryIdentity,
        replay_server: &'a ServerBinaryIdentity,
        replay_run_metadata: &'a ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        expected_signature: &'a FailureSignature,
        observed_signature: &'a FailureSignature,
        observed_mismatch: &'a MismatchReport,
    },
    FixedPass {
        schema_version: u32,
        authority: EvidenceAuthority,
        key_id: &'a str,
        artifact_content_sha256: &'a str,
        saved_server: &'a ServerBinaryIdentity,
        replay_server: &'a ServerBinaryIdentity,
        replay_run_metadata: &'a ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        confirmation_runs_passed: usize,
        expected_signature: &'a FailureSignature,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: &'a SideEffectCounts,
    },
    FlakyPass {
        schema_version: u32,
        authority: EvidenceAuthority,
        key_id: &'a str,
        artifact_content_sha256: &'a str,
        saved_server: &'a ServerBinaryIdentity,
        replay_server: &'a ServerBinaryIdentity,
        replay_run_metadata: &'a ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        confirmation_runs_passed: usize,
        expected_signature: &'a FailureSignature,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: &'a SideEffectCounts,
    },
}

fn sign_domain_v2_run_payload<T: Serialize>(
    key: &ProvenanceSigningKey,
    input: &T,
) -> Result<String, StateModelError> {
    let body = serde_json::to_vec(input)
        .map_err(|e| StateModelError::harness("MAC_COMPUTE_ERROR", e.to_string()))?;
    let mut payload = Vec::with_capacity(PROVENANCE_RUN_MAC_DOMAIN_V2.len() + body.len());
    payload.extend_from_slice(PROVENANCE_RUN_MAC_DOMAIN_V2);
    payload.extend_from_slice(&body);
    Ok(hmac_sha256_hex(&key.secret, &payload))
}

fn check_raw_schema_version(raw: &str) -> Result<(), StateModelError> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| StateModelError::harness("COUNTEREXAMPLE_PARSE_ERROR", e.to_string()))?;
    let version = val
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            StateModelError::harness(
                ERR_SCHEMA_VERSION_UNSUPPORTED,
                "missing integer schemaVersion",
            )
        })?;
    if version == 1 {
        return Err(StateModelError::harness(
            ERR_SCHEMA_V1_UNSUPPORTED,
            "schemaVersion 1 predates server-binary separation and mandatory keyed provenance; re-record under schemaVersion 2",
        ));
    }
    if version != u64::from(STATE_MODEL_CONTRACT_VERSION) {
        return Err(StateModelError::harness(
            ERR_SCHEMA_VERSION_UNSUPPORTED,
            format!("expected schemaVersion {STATE_MODEL_CONTRACT_VERSION}, got {version}"),
        ));
    }
    Ok(())
}

impl CounterexampleArtifact {
    pub fn from_shrink(
        cfg: &GeneratorConfig,
        shrink: &ShrinkResult,
        provenance: ExecutionProvenance,
    ) -> Result<Self, StateModelError> {
        let key = ProvenanceSigningKey::from_env_strict()?;
        Self::from_shrink_signed(cfg, shrink, provenance, &key)
    }

    pub fn from_shrink_signed(
        cfg: &GeneratorConfig,
        shrink: &ShrinkResult,
        mut provenance: ExecutionProvenance,
        signing_key: &ProvenanceSigningKey,
    ) -> Result<Self, StateModelError> {
        require_class_a_authority(provenance.authority)?;
        provenance.key_id = Some(signing_key.key_id().to_owned());
        Self::build_artifact(cfg, shrink, provenance, signing_key)
    }

    pub fn from_shrink_with_key(
        cfg: &GeneratorConfig,
        shrink: &ShrinkResult,
        provenance: ExecutionProvenance,
        signing_key: Option<&ProvenanceSigningKey>,
    ) -> Result<Self, StateModelError> {
        require_class_a_authority(provenance.authority)?;
        let Some(key) = signing_key else {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_KEY_MISSING,
                "ClassARunner artifact requires ProvenanceSigningKey",
            ));
        };
        Self::from_shrink_signed(cfg, shrink, provenance, key)
    }

    fn build_artifact(
        cfg: &GeneratorConfig,
        shrink: &ShrinkResult,
        provenance: ExecutionProvenance,
        signing_key: &ProvenanceSigningKey,
    ) -> Result<Self, StateModelError> {
        cfg.build
            .validate()
            .map_err(|e| StateModelError::harness("INVALID_RUNTIME_BUILD_CONTEXT", e))?;
        let seed = format!("0x{:016x}", cfg.seed);
        let redacted_mismatch = shrink.minimal_mismatch.redacted();
        let failure_signature = redacted_mismatch.signature();
        let original_commands = shrink.original.iter().map(redact_command).collect();
        let minimal_commands = shrink.minimal.iter().map(redact_command).collect();
        let ui_status = derive_single_surface_ui_evidence(
            cfg.surface,
            provenance.client_kind,
            &redacted_mismatch.accessibility_elements,
            &redacted_mismatch.trace,
        )?;
        let mut artifact = Self {
            schema_version: STATE_MODEL_CONTRACT_VERSION,
            seed,
            server: cfg.build.server.clone(),
            run_metadata: cfg.build.run_metadata.clone(),
            surface: cfg.surface,
            provider: cfg.provider,
            class_b_off: cfg.class_b_off,
            commands_redacted: true,
            surface_ui_evidence_verified: ui_status.surface_ui_evidence_verified,
            client_ui_evidence_complete: ui_status.client_ui_evidence_complete,
            pending_platform_issues: ui_status.pending_platform_issues,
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
        artifact.content_sha256 = artifact
            .compute_content_sha256()
            .map_err(|e| StateModelError::harness("DIGEST_COMPUTE_ERROR", e))?;
        artifact.provenance_sha256 = artifact
            .compute_provenance_sha256()
            .map_err(|e| StateModelError::harness("DIGEST_COMPUTE_ERROR", e))?;
        artifact.provenance_mac = Some(
            artifact
                .compute_provenance_mac(signing_key)
                .map_err(|e| StateModelError::harness("MAC_COMPUTE_ERROR", e))?,
        );
        Ok(artifact)
    }

    pub fn compute_content_sha256(&self) -> Result<String, String> {
        let input = ContentDigestInput {
            schema_version: self.schema_version,
            seed: &self.seed,
            server: &self.server,
            run_metadata: &self.run_metadata,
            surface: self.surface,
            provider: self.provider,
            class_b_off: self.class_b_off,
            commands_redacted: self.commands_redacted,
            surface_ui_evidence_verified: self.surface_ui_evidence_verified,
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
        let input = ProvenanceMacInput {
            schema_version: self.schema_version,
            content_sha256: &self.content_sha256,
            provenance_sha256: &self.provenance_sha256,
            provenance: &self.provenance,
        };
        let body = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        let mut payload = Vec::with_capacity(PROVENANCE_MAC_DOMAIN_V2.len() + body.len());
        payload.extend_from_slice(PROVENANCE_MAC_DOMAIN_V2);
        payload.extend_from_slice(&body);
        Ok(hmac_sha256_hex(&key.secret, &payload))
    }

    pub fn verify_for_build(
        &self,
        expected: &RuntimeBuildContext,
    ) -> Result<VerifiedProvenance, StateModelError> {
        let env_key = ProvenanceSigningKey::try_from_env()?;
        self.verify_with_policy(
            expected,
            ReplayBuildPolicy::SameBuildOnly,
            None,
            env_key.as_ref(),
        )
    }

    pub fn verify_with_policy(
        &self,
        expected: &RuntimeBuildContext,
        policy: ReplayBuildPolicy,
        expected_class_b_off: Option<bool>,
        signing_key: Option<&ProvenanceSigningKey>,
    ) -> Result<VerifiedProvenance, StateModelError> {
        if self.schema_version == 1 {
            return Err(StateModelError::harness(
                ERR_SCHEMA_V1_UNSUPPORTED,
                "schemaVersion 1 predates server-binary separation and mandatory keyed provenance; re-record under schemaVersion 2",
            ));
        }
        if self.schema_version != STATE_MODEL_CONTRACT_VERSION {
            return Err(StateModelError::harness(
                ERR_SCHEMA_VERSION_UNSUPPORTED,
                format!(
                    "unsupported counterexample schemaVersion {}",
                    self.schema_version
                ),
            ));
        }
        self.server
            .validate()
            .map_err(|e| StateModelError::harness("INVALID_SERVER_IDENTITY", e))?;
        self.run_metadata
            .validate()
            .map_err(|e| StateModelError::harness("INVALID_RUN_METADATA", e))?;
        expected
            .validate()
            .map_err(|e| StateModelError::harness("INVALID_RUNTIME_BUILD_CONTEXT", e))?;
        let expected_content_sha = self
            .compute_content_sha256()
            .map_err(|e| StateModelError::harness("DIGEST_COMPUTE_ERROR", e))?;
        if !constant_time_eq(&self.content_sha256, &expected_content_sha) {
            return Err(StateModelError::provenance(
                ERR_CONTENT_DIGEST_MISMATCH,
                "content_sha256 verification failed",
            ));
        }
        let expected_prov_sha = self
            .compute_provenance_sha256()
            .map_err(|e| StateModelError::harness("DIGEST_COMPUTE_ERROR", e))?;
        if !constant_time_eq(&self.provenance_sha256, &expected_prov_sha) {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_DIGEST_MISMATCH,
                "provenance_sha256 verification failed",
            ));
        }
        if self.provenance.server_bin_sha256 != self.server.server_bin_sha256
            || self.provenance.runner_bin_sha256 != self.run_metadata.runner_bin_sha256
        {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_BUILD_MISMATCH,
                "provenance binary hashes disagree with artifact identity",
            ));
        }
        require_class_a_authority(self.provenance.authority)?;
        let Some(key_id) = self
            .provenance
            .key_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_MISSING,
                "missing provenance.keyId",
            ));
        };
        let Some(mac) = self.provenance_mac.as_deref().filter(|s| !s.is_empty()) else {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_MISSING,
                "missing provenanceMac",
            ));
        };
        if !is_sha256_hex(mac) {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_INVALID,
                "malformed provenanceMac",
            ));
        }
        let Some(key) = signing_key else {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_KEY_MISSING,
                format!("{PROVENANCE_SIGNING_KEY_ENV} is required for ClassARunner verification"),
            ));
        };
        if key_id != key.key_id() {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_KEY_MISMATCH,
                "key_id mismatch",
            ));
        }
        let expected_mac = self
            .compute_provenance_mac(key)
            .map_err(|e| StateModelError::harness("MAC_COMPUTE_ERROR", e))?;
        if !constant_time_eq(mac, &expected_mac) {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_INVALID,
                "hmac verification failed",
            ));
        }
        if !self.commands_redacted {
            return Err(StateModelError::provenance(
                ERR_INSUFFICIENT_COMPARABLE_EVIDENCE,
                "signed artifact must have commandsRedacted=true",
            ));
        }
        if self.minimal_commands.is_empty() || self.original_commands.is_empty() {
            return Err(StateModelError::harness(
                "INVALID_COUNTEREXAMPLE_COMMANDS",
                "counterexample commands must be non-empty",
            ));
        }
        if self.minimal_commands.len() > self.original_commands.len() {
            return Err(StateModelError::harness(
                "INVALID_COUNTEREXAMPLE_COMMANDS",
                "minimal_commands cannot exceed original_commands",
            ));
        }
        if self.failure_signature.code != self.mismatch_code {
            return Err(StateModelError::harness(
                ERR_INSUFFICIENT_COMPARABLE_EVIDENCE,
                "failure_signature.code disagrees with mismatch_code",
            ));
        }
        let expected_ui = derive_single_surface_ui_evidence(
            self.surface,
            self.provenance.client_kind,
            &self.accessibility_elements,
            &self.minimal_trace,
        )?;
        if self.pending_platform_issues != expected_ui.pending_platform_issues {
            return Err(StateModelError::provenance(
                ERR_PENDING_PLATFORMS_MISMATCH,
                "pending_platform_issues disagrees with single-surface UI evidence status",
            ));
        }
        if self.surface_ui_evidence_verified != expected_ui.surface_ui_evidence_verified
            || self.client_ui_evidence_complete != expected_ui.client_ui_evidence_complete
            || self.client_ui_evidence_complete != self.pending_platform_issues.is_empty()
        {
            return Err(StateModelError::provenance(
                ERR_UI_EVIDENCE_INCONSISTENT,
                "single-surface artifact UI evidence flags are inconsistent",
            ));
        }
        if let Some(replay_class_b_off) = expected_class_b_off
            && self.class_b_off != replay_class_b_off
        {
            return Err(StateModelError::harness(
                ERR_CLASS_B_MODE_MISMATCH,
                format!(
                    "artifact class_b_off={} != replay class_b_off={replay_class_b_off}",
                    self.class_b_off
                ),
            ));
        }
        if policy == ReplayBuildPolicy::SameBuildOnly {
            if !self.server.same_server_binary(&expected.server)
                || self.provenance.server_bin_sha256 != expected.server.server_bin_sha256
            {
                return Err(StateModelError::harness(
                    ERR_SERVER_BINARY_MISMATCH,
                    format!(
                        "artifact server_bin_sha256={} != expected {}",
                        &self.server.server_bin_sha256[..12],
                        &expected.server.server_bin_sha256[..12]
                    ),
                ));
            }
            if !self.run_metadata.matches_metadata(&expected.run_metadata)
                || self.provenance.runner_bin_sha256 != expected.run_metadata.runner_bin_sha256
            {
                return Err(StateModelError::harness(
                    ERR_REPLAY_METADATA_MISMATCH,
                    format!(
                        "artifact metadata {}:{} (runner={}) != expected {}:{} (runner={})",
                        self.run_metadata.build_id,
                        self.run_metadata.commit_sha,
                        &self.run_metadata.runner_bin_sha256[..12],
                        expected.run_metadata.build_id,
                        expected.run_metadata.commit_sha,
                        &expected.run_metadata.runner_bin_sha256[..12]
                    ),
                ));
            }
        }
        Ok(VerifiedProvenance {
            authority: EvidenceAuthority::ClassARunner,
            keyed_hmac_verified: true,
        })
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

    pub fn load_and_verify(
        path: &Path,
        expected: &RuntimeBuildContext,
    ) -> Result<Self, StateModelError> {
        let env_key = ProvenanceSigningKey::try_from_env()?;
        Self::load_and_verify_with_policy(
            path,
            expected,
            ReplayBuildPolicy::SameBuildOnly,
            None,
            env_key.as_ref(),
        )
        .map(|(artifact, _)| artifact)
    }

    pub fn load_and_verify_with_policy(
        path: &Path,
        expected: &RuntimeBuildContext,
        policy: ReplayBuildPolicy,
        expected_class_b_off: Option<bool>,
        signing_key: Option<&ProvenanceSigningKey>,
    ) -> Result<(Self, VerifiedProvenance), StateModelError> {
        let raw = fs::read_to_string(path).map_err(|e| {
            StateModelError::harness(
                "COUNTEREXAMPLE_READ_ERROR",
                format!("read counterexample: {e}"),
            )
        })?;
        check_raw_schema_version(&raw)?;
        let artifact: Self = serde_json::from_str(&raw).map_err(|e| {
            StateModelError::harness(
                "COUNTEREXAMPLE_PARSE_ERROR",
                format!("parse counterexample: {e}"),
            )
        })?;
        let verified =
            artifact.verify_with_policy(expected, policy, expected_class_b_off, signing_key)?;
        Ok((artifact, verified))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StateModelRunReport {
    Passed {
        authority: EvidenceAuthority,
        key_id: String,
        keyed_hmac_verified: bool,
        current_run_mac: String,
        seed: String,
        surface: Surface,
        provider: ModelProvider,
        server: ServerBinaryIdentity,
        run_metadata: ReplayRunMetadata,
        class_b_off: bool,
        client_kind: ClientExecutionKind,
        surface_ui_evidence_verified: bool,
        client_ui_evidence_complete: bool,
        pending_platform_issues: Vec<String>,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: Box<SideEffectCounts>,
    },
    Failed {
        authority: EvidenceAuthority,
        keyed_hmac_verified: bool,
        artifact_path: Option<String>,
        shrink_attempts: usize,
        artifact: Box<CounterexampleArtifact>,
    },
}

impl StateModelRunReport {
    pub fn compute_current_run_mac(
        &self,
        key: &ProvenanceSigningKey,
    ) -> Result<Option<String>, StateModelError> {
        match self {
            Self::Passed {
                authority,
                key_id,
                keyed_hmac_verified,
                seed,
                surface,
                provider,
                server,
                run_metadata,
                class_b_off,
                client_kind,
                surface_ui_evidence_verified,
                client_ui_evidence_complete,
                pending_platform_issues,
                steps_executed,
                restart_verified,
                side_effects,
                ..
            } => {
                let input = PassedRunMacInput {
                    schema_version: STATE_MODEL_CONTRACT_VERSION,
                    status: "passed",
                    authority: *authority,
                    key_id,
                    keyed_hmac_verified: *keyed_hmac_verified,
                    seed,
                    surface: *surface,
                    provider: *provider,
                    server,
                    run_metadata,
                    class_b_off: *class_b_off,
                    client_kind: *client_kind,
                    surface_ui_evidence_verified: *surface_ui_evidence_verified,
                    client_ui_evidence_complete: *client_ui_evidence_complete,
                    pending_platform_issues,
                    steps_executed: *steps_executed,
                    restart_verified: *restart_verified,
                    side_effects,
                };
                sign_domain_v2_run_payload(key, &input).map(Some)
            }
            Self::Failed { .. } => Ok(None),
        }
    }

    pub fn verify_current_run_mac(
        &self,
        key: &ProvenanceSigningKey,
    ) -> Result<(), StateModelError> {
        match self {
            Self::Passed {
                authority,
                key_id,
                keyed_hmac_verified,
                current_run_mac,
                ..
            } => {
                require_class_a_authority(*authority)?;
                if !*keyed_hmac_verified {
                    return Err(StateModelError::provenance(
                        ERR_PROVENANCE_SIGNATURE_INVALID,
                        "passed report has keyed_hmac_verified=false",
                    ));
                }
                if key_id != key.key_id() {
                    return Err(StateModelError::provenance(
                        ERR_PROVENANCE_KEY_MISMATCH,
                        "passed report key_id mismatch",
                    ));
                }
                if !is_sha256_hex(current_run_mac) {
                    return Err(StateModelError::provenance(
                        ERR_PROVENANCE_SIGNATURE_INVALID,
                        "malformed passed report current_run_mac",
                    ));
                }
                let expected = self.compute_current_run_mac(key)?.ok_or_else(|| {
                    StateModelError::provenance(
                        ERR_PROVENANCE_SIGNATURE_MISSING,
                        "missing passed report current_run_mac",
                    )
                })?;
                if !constant_time_eq(current_run_mac, &expected) {
                    return Err(StateModelError::provenance(
                        ERR_PROVENANCE_SIGNATURE_INVALID,
                        "passed report current_run_mac verification failed",
                    ));
                }
                Ok(())
            }
            Self::Failed { artifact, .. } => {
                let build = RuntimeBuildContext {
                    server: artifact.server.clone(),
                    run_metadata: artifact.run_metadata.clone(),
                };
                artifact
                    .verify_with_policy(
                        &build,
                        ReplayBuildPolicy::SameBuildOnly,
                        Some(artifact.class_b_off),
                        Some(key),
                    )
                    .map(|_| ())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReplayVerdict {
    Reproduced {
        authority: EvidenceAuthority,
        key_id: String,
        artifact_content_sha256: String,
        saved_server: ServerBinaryIdentity,
        replay_server: ServerBinaryIdentity,
        replay_run_metadata: ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        current_run_mac: String,
        expected_signature: FailureSignature,
        observed_mismatch: Box<MismatchReport>,
    },
    DifferentFailure {
        authority: EvidenceAuthority,
        key_id: String,
        artifact_content_sha256: String,
        saved_server: ServerBinaryIdentity,
        replay_server: ServerBinaryIdentity,
        replay_run_metadata: ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        current_run_mac: String,
        expected_signature: FailureSignature,
        observed_signature: FailureSignature,
        observed_mismatch: Box<MismatchReport>,
    },
    FixedPass {
        authority: EvidenceAuthority,
        key_id: String,
        artifact_content_sha256: String,
        saved_server: ServerBinaryIdentity,
        replay_server: ServerBinaryIdentity,
        replay_run_metadata: ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        current_run_mac: String,
        confirmation_runs_passed: usize,
        expected_signature: FailureSignature,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: SideEffectCounts,
    },
    FlakyPass {
        authority: EvidenceAuthority,
        key_id: String,
        artifact_content_sha256: String,
        saved_server: ServerBinaryIdentity,
        replay_server: ServerBinaryIdentity,
        replay_run_metadata: ReplayRunMetadata,
        saved_class_b_off: bool,
        replay_class_b_off: bool,
        same_server_binary: bool,
        same_run_metadata: bool,
        keyed_hmac_verified: bool,
        current_run_mac: String,
        confirmation_runs_passed: usize,
        expected_signature: FailureSignature,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: SideEffectCounts,
    },
    HarnessError {
        error: String,
    },
}

impl ReplayVerdict {
    pub fn compute_current_run_mac(
        &self,
        key: &ProvenanceSigningKey,
    ) -> Result<Option<String>, StateModelError> {
        let input = match self {
            Self::Reproduced {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off,
                replay_class_b_off,
                same_server_binary,
                same_run_metadata,
                keyed_hmac_verified,
                expected_signature,
                observed_mismatch,
                ..
            } => ReplayVerdictMacInput::Reproduced {
                schema_version: STATE_MODEL_CONTRACT_VERSION,
                authority: *authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off: *saved_class_b_off,
                replay_class_b_off: *replay_class_b_off,
                same_server_binary: *same_server_binary,
                same_run_metadata: *same_run_metadata,
                keyed_hmac_verified: *keyed_hmac_verified,
                expected_signature,
                observed_mismatch,
            },
            Self::DifferentFailure {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off,
                replay_class_b_off,
                same_server_binary,
                same_run_metadata,
                keyed_hmac_verified,
                expected_signature,
                observed_signature,
                observed_mismatch,
                ..
            } => ReplayVerdictMacInput::DifferentFailure {
                schema_version: STATE_MODEL_CONTRACT_VERSION,
                authority: *authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off: *saved_class_b_off,
                replay_class_b_off: *replay_class_b_off,
                same_server_binary: *same_server_binary,
                same_run_metadata: *same_run_metadata,
                keyed_hmac_verified: *keyed_hmac_verified,
                expected_signature,
                observed_signature,
                observed_mismatch,
            },
            Self::FixedPass {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off,
                replay_class_b_off,
                same_server_binary,
                same_run_metadata,
                keyed_hmac_verified,
                confirmation_runs_passed,
                expected_signature,
                steps_executed,
                restart_verified,
                side_effects,
                ..
            } => ReplayVerdictMacInput::FixedPass {
                schema_version: STATE_MODEL_CONTRACT_VERSION,
                authority: *authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off: *saved_class_b_off,
                replay_class_b_off: *replay_class_b_off,
                same_server_binary: *same_server_binary,
                same_run_metadata: *same_run_metadata,
                keyed_hmac_verified: *keyed_hmac_verified,
                confirmation_runs_passed: *confirmation_runs_passed,
                expected_signature,
                steps_executed: *steps_executed,
                restart_verified: *restart_verified,
                side_effects,
            },
            Self::FlakyPass {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off,
                replay_class_b_off,
                same_server_binary,
                same_run_metadata,
                keyed_hmac_verified,
                confirmation_runs_passed,
                expected_signature,
                steps_executed,
                restart_verified,
                side_effects,
                ..
            } => ReplayVerdictMacInput::FlakyPass {
                schema_version: STATE_MODEL_CONTRACT_VERSION,
                authority: *authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                replay_run_metadata,
                saved_class_b_off: *saved_class_b_off,
                replay_class_b_off: *replay_class_b_off,
                same_server_binary: *same_server_binary,
                same_run_metadata: *same_run_metadata,
                keyed_hmac_verified: *keyed_hmac_verified,
                confirmation_runs_passed: *confirmation_runs_passed,
                expected_signature,
                steps_executed: *steps_executed,
                restart_verified: *restart_verified,
                side_effects,
            },
            Self::HarnessError { .. } => return Ok(None),
        };
        sign_domain_v2_run_payload(key, &input).map(Some)
    }

    pub fn sign_current_run(&mut self, key: &ProvenanceSigningKey) -> Result<(), StateModelError> {
        match self {
            Self::Reproduced { key_id, .. }
            | Self::DifferentFailure { key_id, .. }
            | Self::FixedPass { key_id, .. }
            | Self::FlakyPass { key_id, .. } => {
                *key_id = key.key_id().to_owned();
            }
            Self::HarnessError { .. } => return Ok(()),
        }
        let mac = self.compute_current_run_mac(key)?.ok_or_else(|| {
            StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_MISSING,
                "cannot compute current_run_mac for harness_error",
            )
        })?;
        match self {
            Self::Reproduced {
                current_run_mac, ..
            }
            | Self::DifferentFailure {
                current_run_mac, ..
            }
            | Self::FixedPass {
                current_run_mac, ..
            }
            | Self::FlakyPass {
                current_run_mac, ..
            } => {
                *current_run_mac = mac;
            }
            Self::HarnessError { .. } => {}
        }
        Ok(())
    }

    pub fn verify_current_run_mac(
        &self,
        key: &ProvenanceSigningKey,
    ) -> Result<(), StateModelError> {
        let (
            authority,
            key_id,
            artifact_content_sha256,
            saved_server,
            replay_server,
            same_server_binary,
            keyed_hmac_verified,
            current_run_mac,
        ) = match self {
            Self::Reproduced {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                same_server_binary,
                keyed_hmac_verified,
                current_run_mac,
                ..
            }
            | Self::DifferentFailure {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                same_server_binary,
                keyed_hmac_verified,
                current_run_mac,
                ..
            }
            | Self::FixedPass {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                same_server_binary,
                keyed_hmac_verified,
                current_run_mac,
                ..
            }
            | Self::FlakyPass {
                authority,
                key_id,
                artifact_content_sha256,
                saved_server,
                replay_server,
                same_server_binary,
                keyed_hmac_verified,
                current_run_mac,
                ..
            } => (
                *authority,
                key_id.as_str(),
                artifact_content_sha256.as_str(),
                saved_server,
                replay_server,
                *same_server_binary,
                *keyed_hmac_verified,
                current_run_mac.as_str(),
            ),
            Self::HarnessError { .. } => {
                return Err(StateModelError::provenance(
                    ERR_PROVENANCE_SIGNATURE_MISSING,
                    "harness_error verdict carries no current_run_mac",
                ));
            }
        };
        require_class_a_authority(authority)?;
        if !keyed_hmac_verified {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_INVALID,
                "verdict has keyed_hmac_verified=false",
            ));
        }
        if !is_sha256_hex(artifact_content_sha256) {
            return Err(StateModelError::provenance(
                ERR_CONTENT_DIGEST_MISMATCH,
                "malformed artifact_content_sha256 in verdict",
            ));
        }
        if same_server_binary != saved_server.same_server_binary(replay_server) {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_INVALID,
                "verdict same_server_binary disagrees with saved_server and replay_server",
            ));
        }
        if let Self::FixedPass {
            confirmation_runs_passed,
            ..
        } = self
            && (same_server_binary || *confirmation_runs_passed < FIX_CONFIRMATION_RUNS)
        {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_INVALID,
                "fixed_pass violates server binary change or repeat consistency invariant",
            ));
        }
        if key_id != key.key_id() {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_KEY_MISMATCH,
                "verdict key_id mismatch",
            ));
        }
        if !is_sha256_hex(current_run_mac) {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_INVALID,
                "malformed verdict current_run_mac",
            ));
        }
        let expected = self.compute_current_run_mac(key)?.ok_or_else(|| {
            StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_MISSING,
                "missing verdict current_run_mac",
            )
        })?;
        if !constant_time_eq(current_run_mac, &expected) {
            return Err(StateModelError::provenance(
                ERR_PROVENANCE_SIGNATURE_INVALID,
                "verdict current_run_mac verification failed",
            ));
        }
        Ok(())
    }
}

pub struct ReplayOutcomeContext<'a> {
    pub policy: ReplayBuildPolicy,
    pub artifact_content_sha256: &'a str,
    pub saved_server: &'a ServerBinaryIdentity,
    pub replay_server: &'a ServerBinaryIdentity,
    pub saved_meta: &'a ReplayRunMetadata,
    pub replay_meta: &'a ReplayRunMetadata,
    pub saved_class_b_off: bool,
    pub replay_class_b_off: bool,
    pub verified: VerifiedProvenance,
    pub signing_key: Option<&'a ProvenanceSigningKey>,
    pub confirmation_runs_passed: usize,
    pub confirmation_runs_required: usize,
    pub expected_signature: FailureSignature,
}

pub fn classify_replay_outcome(
    ctx: ReplayOutcomeContext<'_>,
    outcome: RunOutcome,
) -> ReplayVerdict {
    let same_server_binary = ctx.saved_server.same_server_binary(ctx.replay_server);
    let same_run_metadata = ctx.saved_meta.matches_metadata(ctx.replay_meta);
    let authority = ctx.verified.authority;
    let keyed_hmac_verified = ctx.verified.keyed_hmac_verified;
    let saved_class_b_off = ctx.saved_class_b_off;
    let replay_class_b_off = ctx.replay_class_b_off;
    let expected_signature = ctx.expected_signature;
    let mut verdict = match outcome {
        RunOutcome::Pass {
            steps_executed,
            side_effects,
            restart_verified,
            ..
        } => {
            if !keyed_hmac_verified
                || authority != EvidenceAuthority::ClassARunner
                || ctx.signing_key.is_none()
            {
                return ReplayVerdict::HarnessError {
                    error: format!(
                        "{ERR_PROVENANCE_SIGNATURE_INVALID}: trusted verdict requires verified past and current HMAC"
                    ),
                };
            } else if !same_server_binary
                && ctx.policy == ReplayBuildPolicy::AllowCrossBuildFixVerification
                && ctx.confirmation_runs_passed >= ctx.confirmation_runs_required
            {
                ReplayVerdict::FixedPass {
                    authority: EvidenceAuthority::ClassARunner,
                    key_id: String::new(),
                    artifact_content_sha256: ctx.artifact_content_sha256.to_owned(),
                    saved_server: ctx.saved_server.clone(),
                    replay_server: ctx.replay_server.clone(),
                    replay_run_metadata: ctx.replay_meta.clone(),
                    saved_class_b_off,
                    replay_class_b_off,
                    same_server_binary,
                    same_run_metadata,
                    keyed_hmac_verified: true,
                    current_run_mac: String::new(),
                    confirmation_runs_passed: ctx.confirmation_runs_passed,
                    expected_signature,
                    steps_executed,
                    restart_verified,
                    side_effects,
                }
            } else {
                ReplayVerdict::FlakyPass {
                    authority,
                    key_id: String::new(),
                    artifact_content_sha256: ctx.artifact_content_sha256.to_owned(),
                    saved_server: ctx.saved_server.clone(),
                    replay_server: ctx.replay_server.clone(),
                    replay_run_metadata: ctx.replay_meta.clone(),
                    saved_class_b_off,
                    replay_class_b_off,
                    same_server_binary,
                    same_run_metadata,
                    keyed_hmac_verified,
                    current_run_mac: String::new(),
                    confirmation_runs_passed: ctx.confirmation_runs_passed,
                    expected_signature,
                    steps_executed,
                    restart_verified,
                    side_effects,
                }
            }
        }
        RunOutcome::Mismatch(mismatch) => {
            let redacted = mismatch.redacted();
            let observed_signature = redacted.signature();
            if observed_signature == expected_signature {
                ReplayVerdict::Reproduced {
                    authority,
                    key_id: String::new(),
                    artifact_content_sha256: ctx.artifact_content_sha256.to_owned(),
                    saved_server: ctx.saved_server.clone(),
                    replay_server: ctx.replay_server.clone(),
                    replay_run_metadata: ctx.replay_meta.clone(),
                    saved_class_b_off,
                    replay_class_b_off,
                    same_server_binary,
                    same_run_metadata,
                    keyed_hmac_verified,
                    current_run_mac: String::new(),
                    expected_signature,
                    observed_mismatch: Box::new(redacted),
                }
            } else {
                ReplayVerdict::DifferentFailure {
                    authority,
                    key_id: String::new(),
                    artifact_content_sha256: ctx.artifact_content_sha256.to_owned(),
                    saved_server: ctx.saved_server.clone(),
                    replay_server: ctx.replay_server.clone(),
                    replay_run_metadata: ctx.replay_meta.clone(),
                    saved_class_b_off,
                    replay_class_b_off,
                    same_server_binary,
                    same_run_metadata,
                    keyed_hmac_verified,
                    current_run_mac: String::new(),
                    expected_signature,
                    observed_signature,
                    observed_mismatch: Box::new(redacted),
                }
            }
        }
        RunOutcome::HarnessError(err) => {
            return ReplayVerdict::HarnessError {
                error: redact_text_with_key(&err, ctx.signing_key),
            };
        }
    };
    let Some(key) = ctx.signing_key else {
        return ReplayVerdict::HarnessError {
            error: format!(
                "{ERR_PROVENANCE_KEY_MISSING}: signing key required to sign replay verdict"
            ),
        };
    };
    if let Err(err) = verdict
        .sign_current_run(key)
        .and_then(|()| verdict.verify_current_run_mac(key))
    {
        return ReplayVerdict::HarnessError {
            error: redact_text_with_key(&err.to_string(), Some(key)),
        };
    }
    verdict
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

struct PendingStepRecord<'a> {
    command: &'a JourneyCommand,
    http: Option<(&'a str, &'a str, u16)>,
}

fn check_denied_no_side_effect(
    oracle: &mut ModelOracle,
    step_index: usize,
    pending_step: Option<PendingStepRecord<'_>>,
    before: &PersistedStateSnapshot,
    after: &PersistedStateSnapshot,
    elements: &[TraceTargetDescriptor],
    after_summary: &Value,
) -> Option<RunOutcome> {
    if after != before {
        oracle.side_effects.denied_side_effects += 1;
        let already_recorded = oracle.trace.last().is_some_and(|s| s.index == step_index);
        if !already_recorded && let Some(step) = pending_step {
            oracle.record_step(
                step_index,
                step.command.clone(),
                elements.to_vec(),
                step.http,
                after_summary.clone(),
            );
        }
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropAfterCommitReport {
    pub upstream_status: u16,
    pub dropped_before_client_bytes: bool,
}

pub async fn send_post_with_drop_after_commit(
    upstream_port: u16,
    path: &str,
    auth_token: &str,
    body: &Value,
) -> Result<
    (
        Result<(StatusCode, Value), crate::sandbox::SandboxError>,
        DropAfterCommitReport,
    ),
    String,
> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::oneshot;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("bind drop-after-commit proxy: {e}"))?;
    let proxy_port = listener
        .local_addr()
        .map_err(|e| format!("proxy local_addr: {e}"))?
        .port();
    let (tx, rx) = oneshot::channel::<Result<DropAfterCommitReport, String>>();

    let proxy_task = tokio::spawn(async move {
        let res = async {
            let (mut client, _) = listener
                .accept()
                .await
                .map_err(|e| format!("proxy accept: {e}"))?;
            let mut upstream = TcpStream::connect(("127.0.0.1", upstream_port))
                .await
                .map_err(|e| format!("proxy connect upstream: {e}"))?;

            let mut req_buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                let n = client
                    .read(&mut tmp)
                    .await
                    .map_err(|e| format!("proxy read req: {e}"))?;
                if n == 0 {
                    return Err("client closed before sending full request".into());
                }
                req_buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let headers_str = String::from_utf8_lossy(&req_buf[..header_end]);
            let content_len = headers_str
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            while req_buf.len() < header_end + content_len {
                let n = client
                    .read(&mut tmp)
                    .await
                    .map_err(|e| format!("proxy read req body: {e}"))?;
                if n == 0 {
                    return Err("client closed mid-body".into());
                }
                req_buf.extend_from_slice(&tmp[..n]);
            }
            upstream
                .write_all(&req_buf)
                .await
                .map_err(|e| format!("proxy write upstream: {e}"))?;
            upstream
                .flush()
                .await
                .map_err(|e| format!("proxy flush upstream: {e}"))?;

            let mut resp_buf = Vec::new();
            let resp_header_end = loop {
                let n = upstream
                    .read(&mut tmp)
                    .await
                    .map_err(|e| format!("proxy read upstream resp: {e}"))?;
                if n == 0 {
                    return Err("upstream closed before sending status line".into());
                }
                resp_buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = resp_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let status_line = String::from_utf8_lossy(&resp_buf[..resp_header_end])
                .lines()
                .next()
                .unwrap_or("")
                .to_owned();
            let upstream_status = status_line
                .split_whitespace()
                .nth(1)
                .and_then(|code| code.parse::<u16>().ok())
                .ok_or_else(|| format!("unparseable upstream status line: {status_line}"))?;

            drop(client);
            drop(upstream);
            Ok(DropAfterCommitReport {
                upstream_status,
                dropped_before_client_bytes: true,
            })
        }
        .await;
        let _ = tx.send(res);
    });

    let proxy_url = format!("http://127.0.0.1:{proxy_port}{path}");
    let client_res = loopback_http(
        Method::POST,
        &proxy_url,
        Some(auth_token),
        Some(body.clone()),
    )
    .await;
    let _ = proxy_task.await;
    let report = rx
        .await
        .map_err(|_| "drop-after-commit proxy channel closed".to_owned())??;
    Ok((client_res, report))
}

pub fn count_sqlite_rows(db_path: &Path, sql: &str, key: &str) -> Result<i64, String> {
    let conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("open sqlite '{}': {e}", db_path.display()))?;
    conn.query_row(sql, [key], |row| row.get(0))
        .map_err(|e| format!("query sqlite row count: {e}"))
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
    expected_build: &RuntimeBuildContext,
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
            Some(expected_build.run_metadata.commit_sha.as_str())
        };
    let strict_binding = guard != GuardControl::ObserveFault(ObservationFault::AllowWrongUiElement);
    let replay_res = step
        .replay_with_driver(bundle.as_bytes(), check_commit, strict_binding, &mut driver)
        .await;

    let build_differs = cache_commit_sha != expected_build.run_metadata.commit_sha;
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
                expected_build.run_metadata.commit_sha
            ),
            elements: vec![expected_el, live_el],
            result: json!({"offlineCacheContract": true, "replay": "unexpected_pass", "cacheCommitSha": cache_commit_sha, "expectedCommitSha": expected_build.run_metadata.commit_sha}),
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
    build: &RuntimeBuildContext,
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
                            Some(PendingStepRecord {
                                command: cmd,
                                http: Some(("PATCH", "/api/settings", code)),
                            }),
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
                    let already_exists = oracle.created_bots.contains(slug);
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
                        (
                            ModelActor::Owner | ModelActor::MobileStandard,
                            GuardControl::ObserveFault(
                                ObservationFault::MutatedDuplicateBotServer500,
                            ),
                        ) if already_exists => StatusCode::INTERNAL_SERVER_ERROR,
                        _ => raw_st,
                    };
                    let code = st.as_u16();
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
                            Some(PendingStepRecord {
                                command: cmd,
                                http: Some(("POST", "/api/bots", code)),
                            }),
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
                            Some(PendingStepRecord {
                                command: cmd,
                                http: Some(("POST", "/api/sessions", code)),
                            }),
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
                        Some(PendingStepRecord {
                            command: cmd,
                            http: Some(("GET", "/api/secrets", code)),
                        }),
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
                        Some(PendingStepRecord {
                            command: cmd,
                            http: Some(("GET", "/api/bots", code)),
                        }),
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
                    let bot_rows = match count_sqlite_rows(
                        &sb.db_path(),
                        "SELECT COUNT(*) FROM bots WHERE bot_id = ?1",
                        &offline_bot_slug,
                    ) {
                        Ok(n) => n,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if bot_rows != 1 {
                        oracle.side_effects.denied_side_effects += 1;
                        let detail = json!({
                            "phase": "post_offline_retry_bot_row_count",
                            "botId": offline_bot_slug,
                            "observedBotRows": bot_rows,
                        });
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("POST", "/api/bots", retry_bot_st.as_u16())),
                            detail.clone(),
                        );
                        return oracle.mismatch(
                            idx,
                            "RETRY_DUPLICATE_ROW_CREATED",
                            format!(
                                "retry POST /api/bots persisted {bot_rows} rows instead of 1"
                            ),
                            elements,
                            detail,
                            None,
                        );
                    }
                    oracle.created_bots.insert(offline_bot_slug);
                    oracle.side_effects.persisted_bot_count = oracle.created_bots.len();
                    oracle.expected_preset = preset_after_reconnect.clone();
                    oracle.side_effects.settings_mutations += 1;
                    if let Err(e) = oracle.ensure_approval_bot(&sb).await {
                        return RunOutcome::HarnessError(e);
                    }
                    let eval_path = format!("/api/bots/{APPROVAL_BOT_ID}/tools/evaluate");
                    let (eval_st, eval_resp) = match sb
                        .request(
                            Method::POST,
                            &eval_path,
                            Some(json!({
                                "tool": "list_bots",
                                "turnKey": format!("c50-commit-drop-{idx}"),
                                "slot": 0,
                                "route": "host",
                                "target": { "kind": "path", "value": "bots" },
                                "args": {}
                            })),
                        )
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if eval_st != StatusCode::OK {
                        return RunOutcome::HarnessError(format!(
                            "POST {eval_path} failed: {eval_st} {eval_resp}"
                        ));
                    }
                    let Some(call_id) = eval_resp["callId"].as_str().map(str::to_owned) else {
                        return RunOutcome::HarnessError(format!(
                            "POST {eval_path} missing callId: {eval_resp}"
                        ));
                    };
                    let expected_result_sha =
                        af_redact::sha256_hex(format!("c50-receipt-{idx}").as_bytes());
                    let expected_result_ref = format!("c50-ref-{idx}");
                    let receipt_path = format!("/api/bots/{APPROVAL_BOT_ID}/tools/receipts");
                    let receipt_body = json!({
                        "callId": call_id,
                        "outcome": "succeeded",
                        "resultSha256": expected_result_sha,
                        "resultRef": expected_result_ref
                    });
                    let (drop_client_res, drop_report) = match send_post_with_drop_after_commit(
                        sb.port,
                        &receipt_path,
                        SANDBOX_TOKEN,
                        &receipt_body,
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    match drop_client_res {
                        Err(_) => oracle.side_effects.offline_disconnects += 1,
                        Ok((st, body)) => {
                            return RunOutcome::HarnessError(format!(
                                "commit-drop proxy unexpectedly delivered response {st} {body}"
                            ));
                        }
                    }
                    if drop_report.upstream_status != 201
                        || !drop_report.dropped_before_client_bytes
                    {
                        return RunOutcome::HarnessError(format!(
                            "commit-drop proxy expected upstream 201 and drop, got {drop_report:?}"
                        ));
                    }
                    let reconcile_path =
                        format!("/api/bots/{APPROVAL_BOT_ID}/tools/receipts/{call_id}");
                    let (reconcile_st, reconcile_resp) = match sb
                        .request(Method::GET, &reconcile_path, None)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if reconcile_st != StatusCode::OK
                        || reconcile_resp["callId"].as_str() != Some(call_id.as_str())
                        || reconcile_resp["outcome"].as_str() != Some("succeeded")
                        || reconcile_resp["resultSha256"].as_str()
                            != Some(expected_result_sha.as_str())
                        || reconcile_resp["resultRef"].as_str()
                            != Some(expected_result_ref.as_str())
                    {
                        oracle.side_effects.denied_side_effects += 1;
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("GET", &reconcile_path, reconcile_st.as_u16())),
                            reconcile_resp.clone(),
                        );
                        return oracle.mismatch(
                            idx,
                            "RETRY_RECONCILE_RESULT_MISMATCH",
                            format!(
                                "storage-boundary GET {reconcile_path} disagreed with committed callId/result: {} {}",
                                reconcile_st.as_u16(),
                                reconcile_resp
                            ),
                            elements,
                            reconcile_resp,
                            None,
                        );
                    }
                    let committed_before_retry = match count_sqlite_rows(
                        &sb.db_path(),
                        "SELECT COUNT(*) FROM bot_tool_receipts WHERE call_id = ?1",
                        &call_id,
                    ) {
                        Ok(n) => n,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if committed_before_retry != 1 {
                        return RunOutcome::HarnessError(format!(
                            "commit-drop expected 1 committed bot_tool_receipts row before retry, got {committed_before_retry}"
                        ));
                    }
                    let (retry_a_res, retry_b_res) = tokio::join!(
                        sb.request(Method::POST, &receipt_path, Some(receipt_body.clone())),
                        sb.request(Method::POST, &receipt_path, Some(receipt_body))
                    );
                    let (retry_rcpt_st, retry_rcpt_resp) = match retry_a_res {
                        Ok(r) => {
                            oracle.side_effects.retry_attempts += 1;
                            oracle.side_effects.commit_drop_retries += 1;
                            r
                        }
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (retry_rcpt_st_b, retry_rcpt_resp_b) = match retry_b_res {
                        Ok(r) => {
                            oracle.side_effects.retry_attempts += 1;
                            oracle.side_effects.commit_drop_retries += 1;
                            r
                        }
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let retry_matches_original = |st: StatusCode, resp: &Value| {
                        st == StatusCode::OK
                            && resp["idempotent"].as_bool() == Some(true)
                            && resp["callId"].as_str() == Some(call_id.as_str())
                            && resp["outcome"].as_str() == Some("succeeded")
                            && resp["resultSha256"].as_str()
                                == Some(expected_result_sha.as_str())
                            && resp["resultRef"].as_str() == Some(expected_result_ref.as_str())
                    };
                    if !retry_matches_original(retry_rcpt_st, &retry_rcpt_resp)
                        || !retry_matches_original(retry_rcpt_st_b, &retry_rcpt_resp_b)
                    {
                        oracle.side_effects.denied_side_effects += 1;
                        let detail = json!({
                            "phase": "commit_drop_concurrent_retry",
                            "callId": call_id,
                            "retryAStatus": retry_rcpt_st.as_u16(),
                            "retryBStatus": retry_rcpt_st_b.as_u16(),
                            "retryABody": retry_rcpt_resp,
                            "retryBBody": retry_rcpt_resp_b,
                        });
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("POST", &receipt_path, retry_rcpt_st.as_u16())),
                            detail.clone(),
                        );
                        return oracle.mismatch(
                            idx,
                            "RETRY_NON_IDEMPOTENT_DUPLICATE_OR_FAILURE",
                            format!(
                                "concurrent commit-drop retry POST {receipt_path} failed idempotent original-result check: a={} b={}",
                                retry_rcpt_st.as_u16(),
                                retry_rcpt_st_b.as_u16()
                            ),
                            elements,
                            detail,
                            None,
                        );
                    }
                    let mut receipt_rows = match count_sqlite_rows(
                        &sb.db_path(),
                        "SELECT COUNT(*) FROM bot_tool_receipts WHERE call_id = ?1",
                        &call_id,
                    ) {
                        Ok(n) => n,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let event_rows = match count_sqlite_rows(
                        &sb.db_path(),
                        "SELECT COUNT(*) FROM events WHERE type = 'bot.tool.recorded' AND json_extract(payload, '$.callId') = ?1",
                        &call_id,
                    ) {
                        Ok(n) => n,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if guard
                        == GuardControl::ObserveFault(
                            ObservationFault::MutatedCommitDropRetryDuplicateRow,
                        )
                    {
                        receipt_rows = 2;
                    }
                    if receipt_rows != 1 || event_rows != 1 {
                        oracle.side_effects.denied_side_effects += 1;
                        let detail = json!({
                            "phase": "commit_drop_retry_sqlite_check",
                            "callId": call_id,
                            "upstreamStatus": drop_report.upstream_status,
                            "retryStatus": retry_rcpt_st.as_u16(),
                            "receiptRows": receipt_rows,
                            "eventRows": event_rows,
                        });
                        oracle.record_step(
                            idx,
                            cmd.clone(),
                            elements.clone(),
                            Some(("POST", &receipt_path, retry_rcpt_st.as_u16())),
                            detail.clone(),
                        );
                        return oracle.mismatch(
                            idx,
                            "RETRY_DUPLICATE_ROW_CREATED",
                            format!(
                                "commit-drop retry persisted receipt_rows={receipt_rows}, event_rows={event_rows} (expected 1 each)"
                            ),
                            elements,
                            detail,
                            None,
                        );
                    }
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
                            "retryBotRows": bot_rows,
                            "commitDropUpstreamStatus": drop_report.upstream_status,
                            "commitDropRetryStatus": retry_rcpt_st.as_u16(),
                            "commitDropReceiptRows": receipt_rows,
                            "commitDropEventRows": event_rows,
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
                        Some(PendingStepRecord {
                            command: cmd,
                            http: Some(("POST", &first_path, ro_st.as_u16())),
                        }),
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

pub async fn observe_live_elements<D: crate::ui_core::UiSurfaceDriver>(
    driver: &mut D,
) -> Result<Vec<TraceTargetDescriptor>, String> {
    let nodes = driver
        .observe()
        .await
        .map_err(|e| format!("LIVE_UI_OBSERVE_ERROR: {e}"))?;
    Ok((0..nodes.len())
        .filter_map(|i| TraceTargetDescriptor::from_nodes(nodes, i))
        .collect())
}

pub async fn record_live_browser_settings_bundle(
    web_dir: &Path,
    preset: &str,
    build: &RuntimeBuildContext,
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
            build.run_metadata.commit_sha.clone(),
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
            commit_sha: build.run_metadata.commit_sha.clone(),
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
    expected_build: &RuntimeBuildContext,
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
    let outcome = match observe_live_elements(&mut driver).await {
        Err(err) => RunOutcome::HarnessError(err),
        Ok(initial_live_elements) => {
            let replay_res = cached
                .replay_with_driver(
                    bundle_bytes,
                    Some(&expected_build.run_metadata.commit_sha),
                    true,
                    &mut driver,
                )
                .await;
            match replay_res {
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
) -> Result<StateModelRunReport, StateModelError> {
    let env_key = ProvenanceSigningKey::try_from_env()?;
    execute_and_shrink_real_server_with_key(cfg, guard, paths, artifact_dir, env_key.as_ref()).await
}

pub async fn execute_and_shrink_real_server_with_key(
    cfg: &GeneratorConfig,
    guard: GuardControl,
    paths: &RunnerPaths,
    artifact_dir: Option<&Path>,
    signing_key: Option<&ProvenanceSigningKey>,
) -> Result<StateModelRunReport, StateModelError> {
    let Some(key) = signing_key else {
        return Err(StateModelError::provenance(
            ERR_PROVENANCE_KEY_MISSING,
            format!("{PROVENANCE_SIGNING_KEY_ENV} is required for ClassARunner execution"),
        ));
    };
    cfg.build.verify_matches_paths(paths)?;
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
        } => {
            let seed = format!("0x{:016x}", cfg.seed);
            let pending_platform_issues = PENDING_PLATFORM_ISSUES
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
            let mut report = StateModelRunReport::Passed {
                authority: EvidenceAuthority::ClassARunner,
                key_id: key.key_id().to_owned(),
                keyed_hmac_verified: true,
                current_run_mac: String::new(),
                seed,
                surface: cfg.surface,
                provider: cfg.provider,
                server: cfg.build.server.clone(),
                run_metadata: cfg.build.run_metadata.clone(),
                class_b_off: cfg.class_b_off,
                client_kind: ClientExecutionKind::ServerApiContractOnly,
                surface_ui_evidence_verified: false,
                client_ui_evidence_complete: false,
                pending_platform_issues,
                steps_executed,
                restart_verified,
                side_effects: Box::new(side_effects),
            };
            let mac = report.compute_current_run_mac(key)?.ok_or_else(|| {
                StateModelError::provenance(
                    ERR_PROVENANCE_SIGNATURE_MISSING,
                    "missing passed report current_run_mac",
                )
            })?;
            if let StateModelRunReport::Passed {
                current_run_mac, ..
            } = &mut report
            {
                *current_run_mac = mac;
            }
            report.verify_current_run_mac(key)?;
            Ok(report)
        }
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
                server_bin_sha256: cfg.build.server.server_bin_sha256.clone(),
                runner_bin_sha256: cfg.build.run_metadata.runner_bin_sha256.clone(),
                key_id: None,
            };
            let artifact =
                CounterexampleArtifact::from_shrink_signed(cfg, &shrink, provenance, key)?;
            let artifact_path = artifact_dir
                .map(|dir| artifact.save_to_dir(dir))
                .transpose()
                .map_err(|e| StateModelError::harness("ARTIFACT_WRITE_ERROR", e))?
                .map(|p| p.display().to_string());
            Ok(StateModelRunReport::Failed {
                authority: EvidenceAuthority::ClassARunner,
                keyed_hmac_verified: true,
                artifact_path,
                shrink_attempts: shrink.shrink_attempts,
                artifact: Box::new(artifact),
            })
        }
        RunOutcome::HarnessError(err) => Err(StateModelError::harness(
            "HARNESS_EXECUTION_ERROR",
            redact_text_with_key(&err, Some(key)),
        )),
    }
}

pub async fn replay_counterexample_against_real_server(
    artifact_path: &Path,
    expected: &RuntimeBuildContext,
    class_b_off: bool,
    guard: GuardControl,
    paths: &RunnerPaths,
) -> Result<ReplayVerdict, StateModelError> {
    let env_key = ProvenanceSigningKey::try_from_env()?;
    replay_counterexample_with_options(
        artifact_path,
        expected,
        paths,
        ReplayExecutionOptions {
            policy: ReplayBuildPolicy::SameBuildOnly,
            class_b_off,
            guard,
            signing_key: env_key.as_ref(),
        },
    )
    .await
}

#[derive(Clone, Copy)]
pub struct ReplayExecutionOptions<'a> {
    pub policy: ReplayBuildPolicy,
    pub class_b_off: bool,
    pub guard: GuardControl,
    pub signing_key: Option<&'a ProvenanceSigningKey>,
}

pub async fn replay_counterexample_with_options(
    artifact_path: &Path,
    expected: &RuntimeBuildContext,
    paths: &RunnerPaths,
    options: ReplayExecutionOptions<'_>,
) -> Result<ReplayVerdict, StateModelError> {
    expected.verify_matches_paths(paths)?;
    let (artifact, verified) = CounterexampleArtifact::load_and_verify_with_policy(
        artifact_path,
        expected,
        options.policy,
        Some(options.class_b_off),
        options.signing_key,
    )?;
    let Some(key) = options.signing_key else {
        return Err(StateModelError::provenance(
            ERR_PROVENANCE_KEY_MISSING,
            format!("{PROVENANCE_SIGNING_KEY_ENV} is required to authenticate current replay run"),
        ));
    };
    if artifact.provenance.client_kind != ClientExecutionKind::ServerApiContractOnly {
        return Err(StateModelError::harness(
            ERR_INSUFFICIENT_COMPARABLE_EVIDENCE,
            format!(
                "cannot replay {:?} artifact through server-API-only runner without matching platform driver",
                artifact.provenance.client_kind
            ),
        ));
    }
    let same_server_binary = artifact.server.same_server_binary(&expected.server);
    let expected_signature = artifact.failure_signature.clone();
    let first_outcome = run_sequence_against_real_server(
        &artifact.minimal_commands,
        artifact.surface,
        expected,
        options.class_b_off,
        options.guard,
        paths,
    )
    .await;

    let (final_outcome, confirmation_runs_passed, confirmation_runs_required) =
        if !same_server_binary
            && options.policy == ReplayBuildPolicy::AllowCrossBuildFixVerification
            && matches!(first_outcome, RunOutcome::Pass { .. })
        {
            let mut passed = 1usize;
            let mut consistent_outcome = first_outcome;
            for _ in 1..FIX_CONFIRMATION_RUNS {
                let repeat_outcome = run_sequence_against_real_server(
                    &artifact.minimal_commands,
                    artifact.surface,
                    expected,
                    options.class_b_off,
                    options.guard,
                    paths,
                )
                .await;
                match repeat_outcome {
                    RunOutcome::Pass { .. } => {
                        passed += 1;
                        consistent_outcome = repeat_outcome;
                    }
                    RunOutcome::Mismatch(_) => {
                        break;
                    }
                    RunOutcome::HarnessError(err) => {
                        return Ok(ReplayVerdict::HarnessError {
                            error: redact_text_with_key(&err, Some(key)),
                        });
                    }
                }
            }
            (consistent_outcome, passed, FIX_CONFIRMATION_RUNS)
        } else {
            let passed = usize::from(matches!(first_outcome, RunOutcome::Pass { .. }));
            (first_outcome, passed, FIX_CONFIRMATION_RUNS)
        };

    Ok(classify_replay_outcome(
        ReplayOutcomeContext {
            policy: options.policy,
            artifact_content_sha256: &artifact.content_sha256,
            saved_server: &artifact.server,
            replay_server: &expected.server,
            saved_meta: &artifact.run_metadata,
            replay_meta: &expected.run_metadata,
            saved_class_b_off: artifact.class_b_off,
            replay_class_b_off: options.class_b_off,
            verified,
            signing_key: Some(key),
            confirmation_runs_passed,
            confirmation_runs_required,
            expected_signature,
        },
        final_outcome,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_build(hex_char: char) -> RuntimeBuildContext {
        RuntimeBuildContext {
            server: ServerBinaryIdentity {
                server_bin_sha256: std::iter::repeat_n(hex_char, 64).collect(),
            },
            run_metadata: ReplayRunMetadata {
                commit_sha: std::iter::repeat_n(hex_char, 40).collect(),
                build_id: format!("build-{hex_char}"),
                runner_bin_sha256: std::iter::repeat_n(hex_char, 64).collect(),
            },
        }
    }

    fn test_provenance(build: &RuntimeBuildContext) -> ExecutionProvenance {
        ExecutionProvenance {
            authority: EvidenceAuthority::ClassARunner,
            client_kind: ClientExecutionKind::ServerApiContractOnly,
            server_version: "0.2.0-test".into(),
            server_bin_sha256: build.server.server_bin_sha256.clone(),
            runner_bin_sha256: build.run_metadata.runner_bin_sha256.clone(),
            key_id: None,
        }
    }

    fn flip_one_hex_char(hex: &str) -> String {
        let mut chars: Vec<char> = hex.chars().collect();
        let last = chars.last_mut().expect("non-empty hex");
        *last = if *last == '0' { '1' } else { '0' };
        chars.into_iter().collect()
    }

    fn real_ui_descriptor(surface: Surface, test_id: &str) -> TraceTargetDescriptor {
        TraceTargetDescriptor {
            surface,
            test_id: test_id.into(),
            kind: "button".into(),
            label: "Save".into(),
            placeholder: String::new(),
            text: "Save".into(),
            container: Some("settings-panel".into()),
            position: None,
        }
    }

    fn sample_shrink(
        surface: Surface,
        cmd: JourneyCommand,
        elements: Vec<TraceTargetDescriptor>,
        code: &str,
        message: String,
        server_result: Value,
    ) -> ShrinkResult {
        let trace = vec![StepTrace {
            index: 0,
            command: cmd.clone(),
            accessibility_elements: elements.clone(),
            http_method: Some("POST".into()),
            http_path: Some("/api/sessions".into()),
            http_status: Some(201),
            server_result: server_result.clone(),
            side_effects_after: SideEffectCounts::default(),
        }];
        let mismatch = MismatchReport {
            step_index: 0,
            code: code.into(),
            message,
            server_version: "0.2.0-test".into(),
            accessibility_elements: elements,
            server_result,
            restart_result: None,
            side_effects: SideEffectCounts::default(),
            trace,
        };
        let _ = surface;
        ShrinkResult {
            original: vec![cmd.clone(), JourneyCommand::CheckRestartPersistence],
            minimal: vec![cmd],
            initial_mismatch: mismatch.clone(),
            minimal_mismatch: mismatch,
            shrink_attempts: 1,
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
    fn provenance_signing_key_debug_masks_secret_and_validates_inputs() {
        let raw_secret = "c50-debug-secret-canary-99887766";
        let key = ProvenanceSigningKey::new("runner-k1", raw_secret.as_bytes().to_vec())
            .expect("valid key");
        let lower_hex = encode_lower_hex(raw_secret.as_bytes());
        let upper_hex = lower_hex.to_ascii_uppercase();
        let dbg_compact = format!("{key:?}");
        let dbg_pretty = format!("{key:#?}");

        for dbg in [&dbg_compact, &dbg_pretty] {
            assert!(dbg.contains("[REDACTED]"), "Debug must mask secret: {dbg}");
            assert!(dbg.contains("runner-k1"), "Debug must retain key_id: {dbg}");
            assert!(!dbg.contains(raw_secret), "Debug leaked raw secret: {dbg}");
            assert!(!dbg.contains(&lower_hex), "Debug leaked lower hex: {dbg}");
            assert!(!dbg.contains(&upper_hex), "Debug leaked upper hex: {dbg}");
            assert!(
                !dbg.contains("99, 53, 48"),
                "Debug leaked decimal byte slice: {dbg}"
            );
        }

        let empty_id = ProvenanceSigningKey::new("   ", raw_secret.as_bytes().to_vec())
            .expect_err("blank key_id rejected");
        assert_eq!(empty_id.code(), ERR_PROVENANCE_KEY_INVALID);
        assert_eq!(empty_id.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let short_secret = "too-short-15byt";
        let short_err = ProvenanceSigningKey::new("runner-k1", short_secret.as_bytes().to_vec())
            .expect_err("short secret rejected");
        assert_eq!(short_err.code(), ERR_PROVENANCE_KEY_INVALID);
        assert!(!short_err.to_string().contains(short_secret));

        let ws_err = ProvenanceSigningKey::new("runner-k1", vec![b' '; 24])
            .expect_err("whitespace secret rejected");
        assert_eq!(ws_err.code(), ERR_PROVENANCE_KEY_INVALID);

        let same_key = ProvenanceSigningKey::new("runner-k1", raw_secret.as_bytes().to_vec())
            .expect("same key");
        let diff_key =
            ProvenanceSigningKey::new("runner-k1", b"c50-debug-secret-canary-00000000".to_vec())
                .expect("diff key");
        assert_eq!(key, same_key);
        assert_ne!(key, diff_key);

        let leaked_line = format!("prefix {raw_secret} mid {lower_hex} end {upper_hex}");
        let scrubbed = redact_text_with_key(&leaked_line, Some(&key));
        assert!(!scrubbed.contains(raw_secret));
        assert!(!scrubbed.contains(&lower_hex));
        assert!(!scrubbed.contains(&upper_hex));
        assert!(scrubbed.contains("[REDACTED]"));
    }

    #[test]
    fn provenance_verification_blocks_all_four_forgery_counterexamples_and_accepts_valid_hmac() {
        assert!(require_class_a_authority(EvidenceAuthority::ClassARunner).is_ok());
        assert_eq!(
            require_class_a_authority(EvidenceAuthority::ExplorationMcp)
                .unwrap_err()
                .code(),
            ERR_EVIDENCE_AUTHORITY_REJECTED
        );
        assert_eq!(
            hmac_sha256_hex(b"key", b"The quick brown fox jumps over the lazy dog"),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );

        let build_a = test_build('a');
        let build_b = test_build('b');
        let secret = ["gh", "p_", &"k".repeat(40)].concat();
        let private_body = "private-user-diary-note-99123";
        let key_primary = ProvenanceSigningKey::new(
            "runner-key-v1",
            b"c50-primary-runner-hmac-secret-v1".to_vec(),
        )
        .expect("primary key");
        let key_other_id = ProvenanceSigningKey::new(
            "runner-key-v2",
            b"c50-otherid-runner-hmac-secret-v2".to_vec(),
        )
        .expect("other id key");
        let key_wrong_secret = ProvenanceSigningKey::new(
            "runner-key-v1",
            b"c50-wrongsc-runner-hmac-secret-v9".to_vec(),
        )
        .expect("wrong secret key");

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
        let shrink = sample_shrink(
            Surface::Android,
            cmd,
            vec![synthetic_descriptor_for(
                Surface::Android,
                "session-prompt-input",
                &format!("label {secret}"),
                "textbox",
            )],
            "REVOKED_CREDENTIAL_ACCEPTED",
            format!("revoked accepted {secret}"),
            json!({"status": 201, "token": secret}),
        );

        let unsigned_create = CounterexampleArtifact::from_shrink_with_key(
            &cfg,
            &shrink,
            test_provenance(&build_a),
            None,
        )
        .expect_err("ClassARunner creation without key must fail closed");
        assert_eq!(unsigned_create.code(), ERR_PROVENANCE_KEY_MISSING);
        assert_eq!(unsigned_create.exit_code(), EXIT_CODE_UNTRUSTED_LOCAL);

        let artifact = CounterexampleArtifact::from_shrink_signed(
            &cfg,
            &shrink,
            test_provenance(&build_a),
            &key_primary,
        )
        .expect("signed artifact");
        assert_eq!(artifact.schema_version, STATE_MODEL_CONTRACT_VERSION);
        assert_eq!(
            artifact.provenance.authority,
            EvidenceAuthority::ClassARunner
        );
        assert_eq!(artifact.provenance.key_id.as_deref(), Some("runner-key-v1"));
        assert!(artifact.provenance_mac.is_some());
        let serialized = serde_json::to_string(&artifact).expect("json");
        assert!(!serialized.contains(&secret), "secret leaked: {serialized}");
        assert!(
            !serialized.contains(private_body),
            "private user body leaked: {serialized}"
        );
        assert!(artifact.commands_redacted);
        assert!(!artifact.client_ui_evidence_complete);

        let ok_same = artifact
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect("positive control same build");
        assert_eq!(
            ok_same,
            VerifiedProvenance {
                authority: EvidenceAuthority::ClassARunner,
                keyed_hmac_verified: true,
            }
        );

        let ok_cross = artifact
            .verify_with_policy(
                &build_b,
                ReplayBuildPolicy::AllowCrossBuildFixVerification,
                Some(true),
                Some(&key_primary),
            )
            .expect("positive control cross build");
        assert!(ok_cross.keyed_hmac_verified);

        let err_missing_key = artifact
            .verify_with_policy(
                &build_b,
                ReplayBuildPolicy::AllowCrossBuildFixVerification,
                Some(true),
                None,
            )
            .expect_err("counterexample 1: missing signing key must fail closed");
        assert_eq!(err_missing_key.code(), ERR_PROVENANCE_KEY_MISSING);
        assert_eq!(err_missing_key.exit_code(), EXIT_CODE_UNTRUSTED_LOCAL);

        let err_other_id = artifact
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_other_id),
            )
            .expect_err("counterexample 2a: mismatched key_id must fail closed");
        assert_eq!(err_other_id.code(), ERR_PROVENANCE_KEY_MISMATCH);
        assert_eq!(err_other_id.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let err_wrong_secret = artifact
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_wrong_secret),
            )
            .expect_err("counterexample 2b: wrong secret same key_id must fail closed");
        assert_eq!(err_wrong_secret.code(), ERR_PROVENANCE_SIGNATURE_INVALID);
        assert_eq!(err_wrong_secret.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut forged_unsigned = artifact.clone();
        forged_unsigned.provenance_mac = None;
        forged_unsigned.provenance.key_id = None;
        forged_unsigned.provenance_sha256 = forged_unsigned
            .compute_provenance_sha256()
            .expect("recomputed prov sha");
        for key_opt in [None, Some(&key_primary)] {
            let err_forged = forged_unsigned
                .verify_with_policy(
                    &build_b,
                    ReplayBuildPolicy::AllowCrossBuildFixVerification,
                    Some(true),
                    key_opt,
                )
                .expect_err("counterexample 3: stripped mac/key_id forgery must fail closed");
            assert_eq!(err_forged.code(), ERR_PROVENANCE_SIGNATURE_MISSING);
            assert_eq!(err_forged.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);
        }

        let mut tamper_body = artifact.clone();
        tamper_body.mismatch_message.push('x');
        let err_body = tamper_body
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("counterexample 4a: 1-byte body tamper");
        assert_eq!(err_body.code(), ERR_CONTENT_DIGEST_MISMATCH);
        assert_eq!(err_body.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut tamper_content_sha = artifact.clone();
        tamper_content_sha.content_sha256 = flip_one_hex_char(&tamper_content_sha.content_sha256);
        let err_csha = tamper_content_sha
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("counterexample 4b: 1-byte content_sha256 tamper");
        assert_eq!(err_csha.code(), ERR_CONTENT_DIGEST_MISMATCH);
        assert_eq!(err_csha.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut tamper_prov_sha = artifact.clone();
        tamper_prov_sha.provenance_sha256 = flip_one_hex_char(&tamper_prov_sha.provenance_sha256);
        let err_psha = tamper_prov_sha
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("counterexample 4c: 1-byte provenance_sha256 tamper");
        assert_eq!(err_psha.code(), ERR_PROVENANCE_DIGEST_MISMATCH);
        assert_eq!(err_psha.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut tamper_mac = artifact.clone();
        tamper_mac.provenance_mac = tamper_mac.provenance_mac.as_deref().map(flip_one_hex_char);
        let err_mac = tamper_mac
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("counterexample 4d: 1-byte provenance_mac tamper");
        assert_eq!(err_mac.code(), ERR_PROVENANCE_SIGNATURE_INVALID);
        assert_eq!(err_mac.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut tamper_body_rehashed = artifact.clone();
        tamper_body_rehashed.mismatch_message.push('y');
        tamper_body_rehashed.content_sha256 = tamper_body_rehashed
            .compute_content_sha256()
            .expect("rehash content");
        tamper_body_rehashed.provenance_sha256 = tamper_body_rehashed
            .compute_provenance_sha256()
            .expect("rehash prov");
        let err_rehashed = tamper_body_rehashed
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("counterexample 4e: 1-byte body tamper + recomputed hashes");
        assert_eq!(err_rehashed.code(), ERR_PROVENANCE_SIGNATURE_INVALID);
        assert_eq!(err_rehashed.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut downgrade_v1 = artifact.clone();
        downgrade_v1.schema_version = 1;
        let err_v1 = downgrade_v1
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("v1 schema downgrade must be rejected");
        assert_eq!(err_v1.code(), ERR_SCHEMA_V1_UNSUPPORTED);
        assert_eq!(err_v1.exit_code(), EXIT_CODE_HARNESS_OR_CONTRACT);

        let raw_v1 = json!({
            "schemaVersion": 1,
            "seed": "0x855",
            "mismatchCode": "READONLY_MUTATION_ALLOWED",
            "build": { "commitSha": "a".repeat(40), "buildId": "b1", "serverBinSha256": "a".repeat(64) }
        })
        .to_string();
        let legacy_info = inspect_legacy_v1_artifact(&raw_v1).expect("read-only v1 inspect");
        assert_eq!(legacy_info.schema_version, 1);
        assert_eq!(legacy_info.seed.as_deref(), Some("0x855"));
        assert!(legacy_info.has_server_bin_sha256);
        assert!(!legacy_info.has_provenance_mac);
        assert!(!legacy_info.eligible_for_trusted_verdict);
        let err_raw_v1 = check_raw_schema_version(&raw_v1).expect_err("raw v1 rejected");
        assert_eq!(err_raw_v1.code(), ERR_SCHEMA_V1_UNSUPPORTED);
        let raw_v99 = json!({ "schemaVersion": 99 }).to_string();
        let err_raw_v99 = check_raw_schema_version(&raw_v99).expect_err("raw v99 rejected");
        assert_eq!(err_raw_v99.code(), ERR_SCHEMA_VERSION_UNSUPPORTED);

        let mut meta_changed = build_a.clone();
        meta_changed.run_metadata.commit_sha = other_build_sha(&build_a.run_metadata.commit_sha);
        let err_meta = artifact
            .verify_with_policy(
                &meta_changed,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("SameBuildOnly must reject metadata mismatch");
        assert_eq!(err_meta.code(), ERR_REPLAY_METADATA_MISMATCH);
        assert_eq!(err_meta.exit_code(), EXIT_CODE_HARNESS_OR_CONTRACT);

        let err_srv = artifact
            .verify_with_policy(
                &build_b,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("SameBuildOnly must reject server binary mismatch");
        assert_eq!(err_srv.code(), ERR_SERVER_BINARY_MISMATCH);
        assert_eq!(err_srv.exit_code(), EXIT_CODE_HARNESS_OR_CONTRACT);

        let mut mcp_art = artifact.clone();
        mcp_art.provenance.authority = EvidenceAuthority::ExplorationMcp;
        mcp_art.provenance_sha256 = mcp_art.compute_provenance_sha256().expect("mcp sha");
        mcp_art.provenance_mac = Some(mcp_art.compute_provenance_mac(&key_primary).expect("mac"));
        let err_mcp = mcp_art
            .verify_with_policy(
                &build_a,
                ReplayBuildPolicy::SameBuildOnly,
                Some(true),
                Some(&key_primary),
            )
            .expect_err("ExplorationMcp authority must be rejected");
        assert_eq!(err_mcp.code(), ERR_EVIDENCE_AUTHORITY_REJECTED);
        assert_eq!(err_mcp.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);
    }

    #[test]
    fn classify_replay_outcome_separates_server_binary_from_metadata_and_requires_consistent_repeats()
     {
        let build_a = test_build('a');
        let build_b = test_build('b');
        let key = ProvenanceSigningKey::new(
            "runner-classify-v1",
            b"c50-classify-signing-key-v1".to_vec(),
        )
        .expect("key");
        let wrong_key =
            ProvenanceSigningKey::new("runner-classify-v1", b"c50-classify-wrong-key-v9".to_vec())
                .expect("wrong key");
        let artifact_sha = "d".repeat(64);
        let mut meta_only_changed = build_a.clone();
        meta_only_changed.run_metadata.commit_sha =
            other_build_sha(&build_a.run_metadata.commit_sha);
        meta_only_changed.run_metadata.build_id = "build-meta-only".into();
        meta_only_changed.run_metadata.runner_bin_sha256 = "f".repeat(64);
        let sig = FailureSignature {
            code: "READONLY_MUTATION_ALLOWED".into(),
            failing_command_kind: "update_tone:mobile_readonly".into(),
            http_method: Some("PATCH".into()),
            http_path: Some("/api/settings".into()),
            http_status: Some(200),
            target_test_ids: vec!["settings-save-btn".into()],
            has_restart_result: false,
        };
        let pass = || RunOutcome::Pass {
            steps_executed: 1,
            side_effects: SideEffectCounts::default(),
            restart_verified: false,
            server_version: "0.2.0-test".into(),
        };
        let trusted = VerifiedProvenance {
            authority: EvidenceAuthority::ClassARunner,
            keyed_hmac_verified: true,
        };
        let unverified = VerifiedProvenance {
            authority: EvidenceAuthority::ClassARunner,
            keyed_hmac_verified: false,
        };

        let same_srv_diff_meta = classify_replay_outcome(
            ReplayOutcomeContext {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                artifact_content_sha256: &artifact_sha,
                saved_server: &build_a.server,
                replay_server: &meta_only_changed.server,
                saved_meta: &build_a.run_metadata,
                replay_meta: &meta_only_changed.run_metadata,
                saved_class_b_off: true,
                replay_class_b_off: true,
                verified: trusted,
                signing_key: Some(&key),
                confirmation_runs_passed: 2,
                confirmation_runs_required: FIX_CONFIRMATION_RUNS,
                expected_signature: sig.clone(),
            },
            pass(),
        );
        assert!(matches!(
            same_srv_diff_meta,
            ReplayVerdict::FlakyPass {
                same_server_binary: true,
                same_run_metadata: false,
                keyed_hmac_verified: true,
                ..
            }
        ));
        assert!(same_srv_diff_meta.verify_current_run_mac(&key).is_ok());

        let diff_srv_inconsistent = classify_replay_outcome(
            ReplayOutcomeContext {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                artifact_content_sha256: &artifact_sha,
                saved_server: &build_a.server,
                replay_server: &build_b.server,
                saved_meta: &build_a.run_metadata,
                replay_meta: &build_b.run_metadata,
                saved_class_b_off: true,
                replay_class_b_off: true,
                verified: trusted,
                signing_key: Some(&key),
                confirmation_runs_passed: 1,
                confirmation_runs_required: FIX_CONFIRMATION_RUNS,
                expected_signature: sig.clone(),
            },
            pass(),
        );
        assert!(matches!(
            diff_srv_inconsistent,
            ReplayVerdict::FlakyPass {
                same_server_binary: false,
                confirmation_runs_passed: 1,
                ..
            }
        ));
        assert!(diff_srv_inconsistent.verify_current_run_mac(&key).is_ok());

        let diff_srv_consistent = classify_replay_outcome(
            ReplayOutcomeContext {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                artifact_content_sha256: &artifact_sha,
                saved_server: &build_a.server,
                replay_server: &build_b.server,
                saved_meta: &build_a.run_metadata,
                replay_meta: &build_b.run_metadata,
                saved_class_b_off: true,
                replay_class_b_off: true,
                verified: trusted,
                signing_key: Some(&key),
                confirmation_runs_passed: 2,
                confirmation_runs_required: FIX_CONFIRMATION_RUNS,
                expected_signature: sig.clone(),
            },
            pass(),
        );
        assert!(matches!(
            diff_srv_consistent,
            ReplayVerdict::FixedPass {
                authority: EvidenceAuthority::ClassARunner,
                same_server_binary: false,
                keyed_hmac_verified: true,
                confirmation_runs_passed: 2,
                ..
            }
        ));
        assert!(diff_srv_consistent.verify_current_run_mac(&key).is_ok());
        assert_eq!(
            diff_srv_consistent
                .verify_current_run_mac(&wrong_key)
                .unwrap_err()
                .exit_code(),
            EXIT_CODE_SIGNATURE_REJECTED
        );

        let mut tamper_confirm = diff_srv_consistent.clone();
        if let ReplayVerdict::FixedPass {
            confirmation_runs_passed,
            ..
        } = &mut tamper_confirm
        {
            *confirmation_runs_passed = 3;
        }
        let err_confirm = tamper_confirm
            .verify_current_run_mac(&key)
            .expect_err("1-byte confirmation_runs_passed tamper must fail MAC");
        assert_eq!(err_confirm.code(), ERR_PROVENANCE_SIGNATURE_INVALID);
        assert_eq!(err_confirm.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut tamper_same_bin = diff_srv_consistent.clone();
        if let ReplayVerdict::FixedPass {
            same_server_binary, ..
        } = &mut tamper_same_bin
        {
            *same_server_binary = true;
        }
        let err_same_bin = tamper_same_bin
            .verify_current_run_mac(&key)
            .expect_err("same_server_binary tamper must fail MAC");
        assert_eq!(err_same_bin.code(), ERR_PROVENANCE_SIGNATURE_INVALID);
        assert_eq!(err_same_bin.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let mut tamper_steps = diff_srv_consistent.clone();
        if let ReplayVerdict::FixedPass { steps_executed, .. } = &mut tamper_steps {
            *steps_executed = 9;
        }
        assert_eq!(
            tamper_steps
                .verify_current_run_mac(&key)
                .unwrap_err()
                .code(),
            ERR_PROVENANCE_SIGNATURE_INVALID
        );

        let mut tamper_mac = diff_srv_consistent.clone();
        if let ReplayVerdict::FixedPass {
            current_run_mac, ..
        } = &mut tamper_mac
        {
            *current_run_mac = flip_one_hex_char(current_run_mac);
        }
        assert_eq!(
            tamper_mac.verify_current_run_mac(&key).unwrap_err().code(),
            ERR_PROVENANCE_SIGNATURE_INVALID
        );

        let mut passed_report = StateModelRunReport::Passed {
            authority: EvidenceAuthority::ClassARunner,
            key_id: key.key_id().to_owned(),
            keyed_hmac_verified: true,
            current_run_mac: String::new(),
            seed: "0x0000000000000855".into(),
            surface: Surface::Web,
            provider: ModelProvider::Claude,
            server: build_a.server.clone(),
            run_metadata: build_a.run_metadata.clone(),
            class_b_off: true,
            client_kind: ClientExecutionKind::ServerApiContractOnly,
            surface_ui_evidence_verified: false,
            client_ui_evidence_complete: false,
            pending_platform_issues: PENDING_PLATFORM_ISSUES
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            steps_executed: 6,
            restart_verified: true,
            side_effects: Box::new(SideEffectCounts::default()),
        };
        let passed_mac = passed_report
            .compute_current_run_mac(&key)
            .expect("compute passed mac")
            .expect("some mac");
        if let StateModelRunReport::Passed {
            current_run_mac, ..
        } = &mut passed_report
        {
            *current_run_mac = passed_mac;
        }
        assert!(passed_report.verify_current_run_mac(&key).is_ok());
        let mut tampered_passed = passed_report.clone();
        if let StateModelRunReport::Passed { steps_executed, .. } = &mut tampered_passed {
            *steps_executed = 7;
        }
        let err_passed = tampered_passed
            .verify_current_run_mac(&key)
            .expect_err("tampered Passed steps_executed must fail MAC");
        assert_eq!(err_passed.code(), ERR_PROVENANCE_SIGNATURE_INVALID);
        assert_eq!(err_passed.exit_code(), EXIT_CODE_SIGNATURE_REJECTED);

        let diff_srv_unverified = classify_replay_outcome(
            ReplayOutcomeContext {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                artifact_content_sha256: &artifact_sha,
                saved_server: &build_a.server,
                replay_server: &build_b.server,
                saved_meta: &build_a.run_metadata,
                replay_meta: &build_b.run_metadata,
                saved_class_b_off: true,
                replay_class_b_off: true,
                verified: unverified,
                signing_key: None,
                confirmation_runs_passed: 2,
                confirmation_runs_required: FIX_CONFIRMATION_RUNS,
                expected_signature: sig,
            },
            pass(),
        );
        assert!(matches!(
            diff_srv_unverified,
            ReplayVerdict::HarnessError { .. }
        ));
    }

    #[test]
    fn single_surface_ui_evidence_enforces_platform_symmetry_and_blocks_all_8_counterexamples() {
        let build_a = test_build('a');
        let key =
            ProvenanceSigningKey::new("runner-ui-v1", b"c50-ui-evidence-signing-key-v1".to_vec())
                .expect("key");
        let cmd = JourneyCommand::UpdateTone {
            preset: "concise".into(),
            actor: ModelActor::MobileReadonly,
        };
        let web_cfg = GeneratorConfig {
            seed: 0x101,
            surface: Surface::Web,
            provider: ModelProvider::Claude,
            length: 1,
            build: build_a.clone(),
            class_b_off: true,
        };
        let web_shrink = sample_shrink(
            Surface::Web,
            cmd.clone(),
            vec![real_ui_descriptor(Surface::Web, "settings-save-btn")],
            "CLIENT_UI_EFFECT_MISSING",
            "missing effect".into(),
            json!({"ok": false}),
        );
        let mut web_prov = test_provenance(&build_a);
        web_prov.client_kind = ClientExecutionKind::LiveBrowserSession;
        let web_art = CounterexampleArtifact::from_shrink_signed(
            &web_cfg,
            &web_shrink,
            web_prov.clone(),
            &key,
        )
        .expect("case 1: live browser web artifact");
        assert!(web_art.surface_ui_evidence_verified);
        assert!(!web_art.client_ui_evidence_complete);
        assert_eq!(
            web_art.pending_platform_issues,
            vec!["#891", "#893", "#895"]
        );
        assert!(
            web_art
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .is_ok()
        );

        let mut case2 = web_art.clone();
        case2.client_ui_evidence_complete = true;
        case2.content_sha256 = case2.compute_content_sha256().expect("c");
        case2.provenance_sha256 = case2.compute_provenance_sha256().expect("p");
        case2.provenance_mac = Some(case2.compute_provenance_mac(&key).expect("m"));
        assert_eq!(
            case2
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .unwrap_err()
                .code(),
            ERR_UI_EVIDENCE_INCONSISTENT
        );

        let mut case3 = web_art.clone();
        case3.pending_platform_issues = vec!["#891".into()];
        case3.content_sha256 = case3.compute_content_sha256().expect("c");
        case3.provenance_sha256 = case3.compute_provenance_sha256().expect("p");
        case3.provenance_mac = Some(case3.compute_provenance_mac(&key).expect("m"));
        assert_eq!(
            case3
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .unwrap_err()
                .code(),
            ERR_PENDING_PLATFORMS_MISMATCH
        );

        let android_cfg = GeneratorConfig {
            surface: Surface::Android,
            ..web_cfg.clone()
        };
        assert_eq!(
            CounterexampleArtifact::from_shrink_signed(&android_cfg, &web_shrink, web_prov, &key)
                .unwrap_err()
                .code(),
            ERR_SURFACE_DRIVER_MISMATCH
        );

        let gpui_cfg = GeneratorConfig {
            surface: Surface::Gpui,
            ..web_cfg.clone()
        };
        let gpui_shrink = sample_shrink(
            Surface::Gpui,
            cmd.clone(),
            vec![real_ui_descriptor(Surface::Gpui, "gpui-save-btn")],
            "CLIENT_UI_EFFECT_MISSING",
            "missing gpui effect".into(),
            json!({"ok": false}),
        );
        let mut gpui_prov = test_provenance(&build_a);
        gpui_prov.client_kind = ClientExecutionKind::NativeGpuiDriver;
        let gpui_art =
            CounterexampleArtifact::from_shrink_signed(&gpui_cfg, &gpui_shrink, gpui_prov, &key)
                .expect("case 5: gpui artifact");
        assert!(gpui_art.surface_ui_evidence_verified);
        assert!(!gpui_art.client_ui_evidence_complete);
        assert_eq!(
            gpui_art.pending_platform_issues,
            vec!["#889", "#893", "#895"]
        );
        let mut case5_tamper = gpui_art.clone();
        case5_tamper.client_ui_evidence_complete = true;
        case5_tamper.pending_platform_issues = vec![];
        case5_tamper.content_sha256 = case5_tamper.compute_content_sha256().expect("c");
        case5_tamper.provenance_sha256 = case5_tamper.compute_provenance_sha256().expect("p");
        case5_tamper.provenance_mac = Some(case5_tamper.compute_provenance_mac(&key).expect("m"));
        assert_eq!(
            case5_tamper
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .unwrap_err()
                .code(),
            ERR_PENDING_PLATFORMS_MISMATCH
        );

        let ios_cfg = GeneratorConfig {
            surface: Surface::Ios,
            ..web_cfg.clone()
        };
        let mut android_prov = test_provenance(&build_a);
        android_prov.client_kind = ClientExecutionKind::NativeAndroidDriver;
        assert_eq!(
            CounterexampleArtifact::from_shrink_signed(&ios_cfg, &gpui_shrink, android_prov, &key)
                .unwrap_err()
                .code(),
            ERR_SURFACE_DRIVER_MISMATCH
        );

        let mut ios_prov = test_provenance(&build_a);
        ios_prov.client_kind = ClientExecutionKind::NativeIosDriver;
        let empty_ios = sample_shrink(
            Surface::Ios,
            cmd.clone(),
            vec![],
            "CLIENT_UI_EFFECT_MISSING",
            "empty".into(),
            json!({}),
        );
        assert_eq!(
            CounterexampleArtifact::from_shrink_signed(
                &ios_cfg,
                &empty_ios,
                ios_prov.clone(),
                &key
            )
            .unwrap_err()
            .code(),
            ERR_SYNTHETIC_UI_CLAIM_REJECTED
        );
        let synth_ios = sample_shrink(
            Surface::Ios,
            cmd.clone(),
            vec![synthetic_descriptor_for(
                Surface::Ios,
                "ios-save-btn",
                "Save",
                "button",
            )],
            "CLIENT_UI_EFFECT_MISSING",
            "synthetic".into(),
            json!({}),
        );
        assert_eq!(
            CounterexampleArtifact::from_shrink_signed(&ios_cfg, &synth_ios, ios_prov, &key)
                .unwrap_err()
                .code(),
            ERR_SYNTHETIC_UI_CLAIM_REJECTED
        );

        let api_shrink = sample_shrink(
            Surface::Web,
            cmd,
            vec![synthetic_descriptor_for(
                Surface::Web,
                "settings-save-btn",
                "Save",
                "button",
            )],
            "READONLY_MUTATION_ALLOWED",
            "api".into(),
            json!({}),
        );
        let mut case8 = CounterexampleArtifact::from_shrink_signed(
            &web_cfg,
            &api_shrink,
            test_provenance(&build_a),
            &key,
        )
        .expect("api art");
        case8.pending_platform_issues = vec![];
        case8.content_sha256 = case8.compute_content_sha256().expect("c");
        case8.provenance_sha256 = case8.compute_provenance_sha256().expect("p");
        case8.provenance_mac = Some(case8.compute_provenance_mac(&key).expect("m"));
        assert_eq!(
            case8
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .unwrap_err()
                .code(),
            ERR_PENDING_PLATFORMS_MISMATCH
        );

        let mut case9_cross_trace = web_art.clone();
        case9_cross_trace.minimal_trace[0].accessibility_elements =
            vec![real_ui_descriptor(Surface::Ios, "ios-save-btn")];
        case9_cross_trace.content_sha256 = case9_cross_trace.compute_content_sha256().expect("c");
        case9_cross_trace.provenance_sha256 =
            case9_cross_trace.compute_provenance_sha256().expect("p");
        case9_cross_trace.provenance_mac =
            Some(case9_cross_trace.compute_provenance_mac(&key).expect("m"));
        assert_eq!(
            case9_cross_trace
                .verify_with_policy(
                    &build_a,
                    ReplayBuildPolicy::SameBuildOnly,
                    Some(true),
                    Some(&key)
                )
                .unwrap_err()
                .code(),
            ERR_SURFACE_DRIVER_MISMATCH
        );
    }

    #[test]
    fn receipt_reconcile_mismatch_normalizes_call_id_for_stable_shrink_signature() {
        let cmd = JourneyCommand::OfflineDisconnectAndRetry {
            preset_after_reconnect: "friendly".into(),
        };
        let elements = vec![synthetic_descriptor_for(
            Surface::Web,
            "connection-status",
            "Connection Status",
            "status",
        )];
        let mut oracle_a = ModelOracle::with_server_version("0.2.0-test".into());
        oracle_a.record_step(
            0,
            cmd.clone(),
            elements.clone(),
            Some((
                "GET",
                "/api/bots/c50-approval-bot/tools/receipts/call-uuid-1111",
                404,
            )),
            json!({"error": "not_found"}),
        );
        let RunOutcome::Mismatch(m_a) = oracle_a.mismatch(
            0,
            "RETRY_RECONCILE_RESULT_MISMATCH",
            "missing receipt a".into(),
            elements.clone(),
            json!({"error": "not_found"}),
            None,
        ) else {
            panic!("expected mismatch a");
        };

        let mut oracle_b = ModelOracle::with_server_version("0.2.0-test".into());
        oracle_b.record_step(
            0,
            cmd,
            elements.clone(),
            Some((
                "GET",
                "/api/bots/c50-approval-bot/tools/receipts/call-uuid-9999",
                404,
            )),
            json!({"error": "not_found"}),
        );
        let RunOutcome::Mismatch(m_b) = oracle_b.mismatch(
            0,
            "RETRY_RECONCILE_RESULT_MISMATCH",
            "missing receipt b".into(),
            elements,
            json!({"error": "not_found"}),
            None,
        ) else {
            panic!("expected mismatch b");
        };

        let sig_a = m_a.signature();
        let sig_b = m_b.signature();
        assert_eq!(sig_a, sig_b);
        assert_eq!(
            sig_a.http_path.as_deref(),
            Some("/api/bots/c50-approval-bot/tools/receipts/:callId")
        );
    }

    #[test]
    fn approval_readonly_denied_side_effect_records_step_and_preserves_shrink_signature() {
        let mut oracle = ModelOracle::with_server_version("0.2.0-test".into());
        let prev_el = vec![synthetic_descriptor_for(
            Surface::Web,
            "settings-save-btn",
            "Save Settings",
            "button",
        )];
        oracle.record_step(
            0,
            JourneyCommand::UpdateTone {
                preset: "concise".into(),
                actor: ModelActor::Owner,
            },
            prev_el,
            Some(("PATCH", "/api/settings", 200)),
            json!({"ok": true}),
        );
        let apr_cmd = JourneyCommand::DecideApprovalRace {
            request_key: "apr-ro-leak".into(),
            first_decision: ApprovalDecision::Deny,
            second_decision: ApprovalDecision::Approve,
        };
        let apr_el = vec![
            synthetic_descriptor_for(Surface::Web, "approval-approve-btn", "Approve", "button"),
            synthetic_descriptor_for(Surface::Web, "approval-deny-btn", "Deny", "button"),
        ];
        let before = PersistedStateSnapshot {
            preset: "concise".into(),
            bot_ids: BTreeSet::from([APPROVAL_BOT_ID.to_owned()]),
            approvals: BTreeMap::from([("apr-uuid-1".into(), "pending".into())]),
            provider_invocations: 0,
            external_site_effects: 0,
        };
        let mut after = before.clone();
        after
            .approvals
            .insert("apr-uuid-1".into(), "approved".into());

        let RunOutcome::Mismatch(full_mismatch) = check_denied_no_side_effect(
            &mut oracle,
            1,
            Some(PendingStepRecord {
                command: &apr_cmd,
                http: Some((
                    "POST",
                    "/api/bots/c50-approval-bot/approvals/apr-uuid-1/deny",
                    403,
                )),
            }),
            &before,
            &after,
            &apr_el,
            &json!({"status": 403}),
        )
        .expect("must report UNEXPECTED_SIDE_EFFECT") else {
            panic!("expected Mismatch");
        };

        let mut shrunk_oracle = ModelOracle::with_server_version("0.2.0-test".into());
        let RunOutcome::Mismatch(shrunk_mismatch) = check_denied_no_side_effect(
            &mut shrunk_oracle,
            0,
            Some(PendingStepRecord {
                command: &apr_cmd,
                http: Some((
                    "POST",
                    "/api/bots/c50-approval-bot/approvals/apr-uuid-2/deny",
                    403,
                )),
            }),
            &before,
            &after,
            &apr_el,
            &json!({"status": 403}),
        )
        .expect("must report UNEXPECTED_SIDE_EFFECT on shrunk sequence") else {
            panic!("expected Mismatch");
        };

        let sig_full = full_mismatch.signature();
        let sig_shrunk = shrunk_mismatch.signature();
        assert_eq!(sig_full, sig_shrunk);
        assert_eq!(sig_full.code, "UNEXPECTED_SIDE_EFFECT");
        assert_eq!(sig_full.failing_command_kind, "decide_approval_race");
        assert_eq!(sig_full.http_method.as_deref(), Some("POST"));
        assert_eq!(
            sig_full.http_path.as_deref(),
            Some("/api/bots/c50-approval-bot/approvals/:id/:decision")
        );
        assert_eq!(sig_full.http_status, Some(403));
    }

    #[test]
    fn redact_target_masks_private_user_body_in_dom_text_label_and_placeholder_idempotently() {
        let secret = ["gh", "p_", &"m".repeat(40)].concat();
        let private_text = "private-patient-note-44109";
        let private_label = "Delete Private Workspace Alpha";
        let private_placeholder = "Enter secret memo 8812";
        let raw = TraceTargetDescriptor {
            surface: Surface::Web,
            test_id: "chat-message-item".into(),
            kind: "listitem".into(),
            label: format!("{private_label} {secret}"),
            placeholder: private_placeholder.into(),
            text: format!("{private_text} {secret}"),
            container: Some("chat-timeline".into()),
            position: None,
        };
        let once = redact_target(&raw);
        let twice = redact_target(&once);
        assert_eq!(once, twice);
        assert_eq!(once.test_id, "chat-message-item");
        assert_eq!(once.container.as_deref(), Some("chat-timeline"));
        let json = serde_json::to_string(&once).expect("json");
        assert!(!json.contains(&secret));
        assert!(!json.contains(private_text));
        assert!(!json.contains(private_label));
        assert!(!json.contains(private_placeholder));
        assert!(once.label.starts_with("redacted-label-"));
        assert!(once.placeholder.starts_with("redacted-placeholder-"));
        assert!(once.text.starts_with("redacted-text-"));
    }

    #[tokio::test]
    async fn observe_live_elements_returns_harness_error_instead_of_swallowing_to_empty() {
        struct FailingObserveDriver;
        impl crate::ui_core::UiSurfaceDriver for FailingObserveDriver {
            async fn observe(&mut self) -> Result<&[SemanticNode], ReplayError> {
                Err(ReplayError::Harness("chrome target disconnected".into()))
            }
            async fn apply(&mut self, _index: usize, _action: &Action) -> Result<(), ReplayError> {
                Err(ReplayError::Harness("unreachable".into()))
            }
        }
        let mut driver = FailingObserveDriver;
        let err = observe_live_elements(&mut driver)
            .await
            .expect_err("observe failure must never swallow into Ok(vec![])");
        assert!(err.contains("LIVE_UI_OBSERVE_ERROR"), "{err}");
        assert!(err.contains("chrome target disconnected"), "{err}");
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
            None,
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

    #[test]
    fn file_sha256_hex_detects_in_place_same_length_overwrite() {
        use std::io::{Seek, SeekFrom, Write};
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("af-sha256-cache-{}-{nanos}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let server_bin = dir.join("fake-server");
        let runner_bin = dir.join("fake-runner");
        let original = b"#!/bin/sh\necho original\n";
        let tampered = b"#!/bin/sh\necho tampered\n";
        assert_eq!(original.len(), tampered.len());
        fs::write(&server_bin, original).expect("write server");
        fs::write(&runner_bin, b"#!/bin/sh\nexit 0\n").expect("write runner");
        let paths = RunnerPaths {
            server_bin: server_bin.clone(),
            runner_bin,
            migrations_dir: dir.clone(),
            ui_cache_dir: None,
            fixtures_dir: None,
        };
        let orig_sha = file_sha256_hex(&server_bin).expect("orig sha");
        assert_eq!(orig_sha, af_redact::sha256_hex(original));
        assert_eq!(file_sha256_hex(&server_bin).expect("cached sha"), orig_sha);
        let build =
            RuntimeBuildContext::from_runtime(&paths, Some(&"a".repeat(40)), Some("cache-test"))
                .expect("build");

        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&server_bin)
            .expect("open server rw");
        file.seek(SeekFrom::Start(0)).expect("seek");
        file.write_all(tampered).expect("overwrite");
        file.sync_all().expect("sync");
        drop(file);

        let new_sha = file_sha256_hex(&server_bin).expect("new sha");
        assert_eq!(new_sha, af_redact::sha256_hex(tampered));
        assert_ne!(new_sha, orig_sha);
        let err = build
            .verify_matches_paths(&paths)
            .expect_err("tampered binary must fail verification");
        assert_eq!(err.code(), ERR_SERVER_BINARY_IDENTITY_MISMATCH);
        let _ = fs::remove_dir_all(&dir);
    }
}
