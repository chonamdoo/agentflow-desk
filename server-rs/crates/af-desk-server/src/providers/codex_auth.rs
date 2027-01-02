use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use af_desk_db::write::{new_uuid, now_iso};
use af_redact::redact_sensitive_text;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock, watch};

pub use crate::model_discovery::{non_empty_str, read_json_line_matching, terminate_child};
pub use crate::provider_secrets_store::{AccountProbeSnapshot, read_probes_map};
use crate::providers::drivers::{apply_isolated_env_clear, isolated_bin_dir_from_env};
use crate::providers::{ProfileDirEnv, SupportedProvider};
use crate::setup_status::{
    CommandRun, SetupProbeEnv, contains_ascii_ci, format_run_detail, parse_codex_login,
};

const CODEX_APP_SERVER_PROBE_TIMEOUT: Duration = Duration::from_secs(6);
const CODEX_LOGOUT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexCredentialsStoreMode {
    File,
    Keyring,
    Auto,
    Ephemeral,
    Unknown,
}

impl CodexCredentialsStoreMode {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("file") => Self::File,
            Some("keyring") => Self::Keyring,
            Some("auto") => Self::Auto,
            Some("ephemeral") => Self::Ephemeral,
            _ => Self::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Keyring => "keyring",
            Self::Auto => "auto",
            Self::Ephemeral => "ephemeral",
            Self::Unknown => "unknown",
        }
    }

    pub const fn config_toml_value(self) -> Option<&'static str> {
        match self {
            Self::File => Some("file"),
            Self::Keyring => Some("keyring"),
            Self::Auto => Some("auto"),
            Self::Ephemeral | Self::Unknown => None,
        }
    }

    pub const fn uses_os_store_candidate(self) -> bool {
        matches!(self, Self::Keyring | Self::Auto)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexIsolationStatus {
    IsolatedVerified,
    HostShared,
    Unsupported,
    Unverified,
}

impl CodexIsolationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IsolatedVerified => "isolated_verified",
            Self::HostShared => "host_shared",
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexVerificationState {
    Verified,
    Unverified,
    NeedsLogin,
    Unsupported,
}

impl CodexVerificationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unverified => "unverified",
            Self::NeedsLogin => "needs_login",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexIdentitySource {
    CliStatus,
    None,
}

impl CodexIdentitySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CliStatus => "cli_status",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexAuthFailureClass {
    CliAuthExpired,
    AuthCheckDelayed,
    NetworkError,
    OsKeychainLocked,
    AccountOrgMismatch,
    ModelRestricted,
    WorkspacePermissionDenied,
    SubscriptionLimitExhausted,
    UsageApiFailed,
}

impl CodexAuthFailureClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CliAuthExpired => "cli_auth_expired",
            Self::AuthCheckDelayed => "auth_check_delayed",
            Self::NetworkError => "network_error",
            Self::OsKeychainLocked => "os_keychain_locked",
            Self::AccountOrgMismatch => "account_org_mismatch",
            Self::ModelRestricted => "model_restricted",
            Self::WorkspacePermissionDenied => "workspace_permission_denied",
            Self::SubscriptionLimitExhausted => "subscription_limit_exhausted",
            Self::UsageApiFailed => "usage_api_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexAccountIdentity {
    pub account_type: String,
    pub email: Option<String>,
    pub user_id: Option<String>,
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    pub plan_type: Option<String>,
}

impl CodexAccountIdentity {
    pub fn subject(&self) -> Option<String> {
        if let Some(ref uid) = self.user_id {
            let trimmed = uid.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        self.email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
    }

    pub fn org(&self) -> Option<String> {
        if let Some(ref wid) = self.workspace_id {
            let trimmed = wid.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        self.workspace_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    }

    pub fn is_chatgpt_subscription(&self) -> bool {
        self.account_type.eq_ignore_ascii_case("chatgpt")
    }

    pub fn is_api_key(&self) -> bool {
        self.account_type.eq_ignore_ascii_case("apikey")
            || self.account_type.eq_ignore_ascii_case("api_key")
    }

    pub fn has_non_secret_identity(&self) -> bool {
        self.is_chatgpt_subscription()
            && (self.user_id.is_some() || self.email.is_some() || self.workspace_id.is_some())
    }

    pub fn matches_bound(&self, bound: &CodexBoundIdentity) -> bool {
        let has_expected = bound.subject.is_some() || bound.org.is_some();
        if !has_expected {
            return false;
        }
        if let Some(ref expected_sub) = bound.subject {
            let expected_lower = expected_sub.to_ascii_lowercase();
            let current_sub_matches = self
                .subject()
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(expected_sub));
            let current_email_matches = expected_sub.contains('@')
                && self
                    .email
                    .as_deref()
                    .is_some_and(|e| e.trim().to_ascii_lowercase() == expected_lower);
            if !current_sub_matches && !current_email_matches {
                return false;
            }
        }
        match (bound.org.as_deref(), self.org().as_deref()) {
            (Some(expected_org), Some(current_org)) => {
                if !expected_org.eq_ignore_ascii_case(current_org) {
                    return false;
                }
            }
            (Some(_), None) => return false,
            (None, _) => {}
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexBoundIdentity {
    pub subject: Option<String>,
    pub email: Option<String>,
    pub org: Option<String>,
    pub auth_generation: i64,
}

impl CodexBoundIdentity {
    pub(crate) fn from_snapshot(snap: &AccountProbeSnapshot) -> Option<Self> {
        let is_verified = snap.verification_state.as_deref() == Some("verified");
        let explicit_subject = snap
            .bound_subject
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let explicit_org = snap
            .bound_org
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let subject = explicit_subject.or_else(|| {
            if !is_verified {
                return None;
            }
            snap.identity_subject
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .or_else(|| {
                    snap.account_email
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_ascii_lowercase)
                })
        });
        let org = explicit_org.or_else(|| {
            if !is_verified {
                return None;
            }
            snap.identity_org
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        });
        if subject.is_none() && org.is_none() {
            return None;
        }
        let email = if is_verified {
            snap.account_email.clone()
        } else {
            None
        };
        Some(Self {
            subject,
            email,
            org,
            auth_generation: snap.auth_generation.unwrap_or(1).max(1),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexAccountProbeResult {
    pub auth_state: String,
    pub verification_state: CodexVerificationState,
    pub isolation_status: CodexIsolationStatus,
    pub identity_source: CodexIdentitySource,
    pub credentials_store: CodexCredentialsStoreMode,
    pub identity: Option<CodexAccountIdentity>,
    pub bound_subject: Option<String>,
    pub bound_org: Option<String>,
    pub failure_class: Option<CodexAuthFailureClass>,
    pub auth_generation: i64,
    pub error_message: Option<String>,
    pub multi_account_supported: bool,
    pub individual_logout_supported: bool,
    pub status_checks_executed: u64,
    pub stale_discarded: bool,
}

impl CodexAccountProbeResult {
    pub(crate) fn to_probe_snapshot(&self, quota_status: Option<&str>) -> AccountProbeSnapshot {
        let observed_subject = self
            .identity
            .as_ref()
            .and_then(CodexAccountIdentity::subject);
        let observed_org = self.identity.as_ref().and_then(CodexAccountIdentity::org);
        AccountProbeSnapshot {
            auth_state: self.auth_state.clone(),
            account_email: self.identity.as_ref().and_then(|id| id.email.clone()),
            login_expires_at: None,
            last_checked_at: now_iso(),
            error_message: self.error_message.clone(),
            quota_status: quota_status.map(ToString::to_string),
            verification_state: Some(self.verification_state.as_str().to_string()),
            isolation_status: Some(self.isolation_status.as_str().to_string()),
            identity_source: Some(self.identity_source.as_str().to_string()),
            identity_subject: observed_subject,
            identity_org: observed_org,
            bound_subject: self.bound_subject.clone(),
            bound_org: self.bound_org.clone(),
            auth_generation: Some(self.auth_generation),
            failure_class: self.failure_class.map(|c| c.as_str().to_string()),
            recheck_attempt: None,
            next_retry_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexLogoutResult {
    pub account_id: String,
    pub auth_generation: i64,
    pub verification_state: CodexVerificationState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexLogoutError {
    Unsupported(String),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexRuntimeAuthDecision {
    IgnoreStaleGeneration,
    TransientPreserveLogin(CodexAuthFailureClass),
    NotAuthExpiry(CodexAuthFailureClass),
    RequiresReauth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexReauthRecoveryOutcome {
    Recovered {
        auth_generation: i64,
        identity: CodexAccountIdentity,
        isolation_status: CodexIsolationStatus,
        credentials_store: CodexCredentialsStoreMode,
    },
    IdentityMismatch {
        expected_subject: Option<String>,
        observed_subject: Option<String>,
        expected_org: Option<String>,
        observed_org: Option<String>,
    },
    StillNeedsLogin,
    CheckFailed {
        failure_class: CodexAuthFailureClass,
        message: String,
    },
}

#[derive(Debug)]
pub struct CodexTurnPreflight {
    pub started_generation: i64,
}

pub struct CodexTurnErrorReconciliation {
    pub code: &'static str,
    pub message: String,
    pub persist_needs_login: bool,
    pub updated_snapshot: Option<AccountProbeSnapshot>,
}

struct InflightWatch {
    started_gen: i64,
    rx: watch::Receiver<Option<CodexAccountProbeResult>>,
}

struct CodexAccountSlot {
    auth_generation: AtomicI64,
    bound_identity: Mutex<Option<CodexBoundIdentity>>,
    last_result: Mutex<Option<(i64, CodexAccountProbeResult)>>,
    inflight_probe: tokio::sync::Mutex<Option<InflightWatch>>,
    inflight_refresh: tokio::sync::Mutex<Option<InflightWatch>>,
    op_lock: Arc<RwLock<()>>,
    logout_in_progress: Arc<AtomicBool>,
    logout_seq: AtomicU64,
}

impl Default for CodexAccountSlot {
    fn default() -> Self {
        Self {
            auth_generation: AtomicI64::new(1),
            bound_identity: Mutex::new(None),
            last_result: Mutex::new(None),
            inflight_probe: tokio::sync::Mutex::new(None),
            inflight_refresh: tokio::sync::Mutex::new(None),
            op_lock: Arc::new(RwLock::new(())),
            logout_in_progress: Arc::new(AtomicBool::new(false)),
            logout_seq: AtomicU64::new(0),
        }
    }
}

pub struct CodexAccountExclusiveGuard {
    slot_key: String,
    logout_flag: Option<Arc<AtomicBool>>,
    _write_guard: OwnedRwLockWriteGuard<()>,
}

impl Drop for CodexAccountExclusiveGuard {
    fn drop(&mut self) {
        if let Some(flag) = &self.logout_flag {
            flag.store(false, Ordering::Release);
        }
    }
}

struct InflightResetGuard {
    slot: Arc<CodexAccountSlot>,
    is_refresh: bool,
    started_gen: i64,
    disarmed: bool,
}

impl InflightResetGuard {
    pub fn new(slot: Arc<CodexAccountSlot>, is_refresh: bool, started_gen: i64) -> Self {
        Self {
            slot,
            is_refresh,
            started_gen,
            disarmed: false,
        }
    }

    pub fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for InflightResetGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let slot = Arc::clone(&self.slot);
        let is_refresh = self.is_refresh;
        let started_gen = self.started_gen;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let target = if is_refresh {
                    &slot.inflight_refresh
                } else {
                    &slot.inflight_probe
                };
                let mut guard = target.lock().await;
                if guard.as_ref().is_some_and(|w| w.started_gen == started_gen) {
                    *guard = None;
                }
            });
        }
    }
}

struct CanaryDirGuard(PathBuf);

impl CanaryDirGuard {
    fn create_for_store_mode(
        data_dir: &Path,
        store_mode: CodexCredentialsStoreMode,
    ) -> Result<Self, String> {
        let base = if data_dir.is_dir() {
            data_dir.to_path_buf()
        } else {
            std::env::temp_dir()
        };
        let path = base.join(format!(".codex-isolation-canary-{}", new_uuid()));
        fs::create_dir(&path).map_err(|err| format!("격리 검증 임시 디렉터리 생성 실패: {err}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
        }
        let guard = Self(path);
        if let Some(store_str) = store_mode.config_toml_value() {
            let cfg_path = guard.0.join("config.toml");
            fs::write(
                &cfg_path,
                format!("cli_auth_credentials_store = \"{store_str}\"\n"),
            )
            .map_err(|err| format!("격리 검증 config.toml 생성 실패: {err}"))?;
        }
        Ok(guard)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for CanaryDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub struct CodexAccountCoordinator {
    slots: Mutex<HashMap<String, Arc<CodexAccountSlot>>>,
}

static GLOBAL_CODEX_COORDINATOR: OnceLock<CodexAccountCoordinator> = OnceLock::new();

pub fn global_codex_coordinator() -> &'static CodexAccountCoordinator {
    GLOBAL_CODEX_COORDINATOR.get_or_init(CodexAccountCoordinator::default)
}

pub struct CodexProbeRequest<'a> {
    pub bin: &'a Path,
    pub data_dir: &'a Path,
    pub account_id: &'a str,
    pub isolated: bool,
    pub profile_dir: Option<&'a Path>,
    pub probe_env: &'a SetupProbeEnv,
    pub previous_bound: Option<CodexBoundIdentity>,
}

impl CodexAccountCoordinator {
    fn slot_key(data_dir: &Path, account_id: &str) -> String {
        let canon = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
        format!("{}::{}", canon.display(), account_id.trim())
    }

    fn get_slot(&self, data_dir: &Path, account_id: &str) -> Arc<CodexAccountSlot> {
        let key = Self::slot_key(data_dir, account_id);
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(map.entry(key).or_default())
    }

    pub fn current_generation(&self, data_dir: &Path, account_id: &str) -> i64 {
        self.get_slot(data_dir, account_id)
            .auth_generation
            .load(Ordering::Acquire)
    }

    pub fn bump_generation(&self, data_dir: &Path, account_id: &str) -> i64 {
        let slot = self.get_slot(data_dir, account_id);
        slot.auth_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn sync_generation(&self, data_dir: &Path, account_id: &str, generation: i64) {
        let target = generation.max(1);
        let slot = self.get_slot(data_dir, account_id);
        slot.auth_generation.fetch_max(target, Ordering::AcqRel);
        if let Ok(mut bound) = slot.bound_identity.lock()
            && let Some(ref mut b) = *bound
            && b.auth_generation < target
        {
            b.auth_generation = target;
        }
        if let Ok(mut last) = slot.last_result.lock()
            && let Some((ref mut cached_gen, ref mut res)) = *last
            && *cached_gen < target
        {
            *cached_gen = target;
            res.auth_generation = target;
        }
    }

    pub fn clear_account_state(&self, data_dir: &Path, account_id: &str) {
        let slot = self.get_slot(data_dir, account_id);
        slot.auth_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut bound) = slot.bound_identity.lock() {
            *bound = None;
        }
        if let Ok(mut last) = slot.last_result.lock() {
            *last = None;
        }
    }

    pub async fn lock_account_for_logout(
        &self,
        data_dir: &Path,
        account_id: &str,
    ) -> CodexAccountExclusiveGuard {
        let slot_key = Self::slot_key(data_dir, account_id);
        let slot = self.get_slot(data_dir, account_id);
        let write_guard = Arc::clone(&slot.op_lock).write_owned().await;
        slot.logout_seq.fetch_add(1, Ordering::AcqRel);
        slot.logout_in_progress.store(true, Ordering::SeqCst);
        CodexAccountExclusiveGuard {
            slot_key,
            logout_flag: Some(Arc::clone(&slot.logout_in_progress)),
            _write_guard: write_guard,
        }
    }

    pub(crate) fn seed_bound_identity_from_snapshot(
        &self,
        data_dir: &Path,
        account_id: &str,
        snapshot: &AccountProbeSnapshot,
    ) {
        let slot = self.get_slot(data_dir, account_id);
        if let Some(gen_val) = snapshot.auth_generation {
            slot.auth_generation
                .fetch_max(gen_val.max(1), Ordering::AcqRel);
        }
        if let Some(bound) = CodexBoundIdentity::from_snapshot(snapshot)
            && let Ok(mut guard) = slot.bound_identity.lock()
            && guard.is_none()
        {
            *guard = Some(bound);
        }
    }

    pub fn seed_bound_identity(
        &self,
        data_dir: &Path,
        account_id: &str,
        bound: &CodexBoundIdentity,
    ) {
        let slot = self.get_slot(data_dir, account_id);
        slot.auth_generation
            .fetch_max(bound.auth_generation.max(1), Ordering::AcqRel);
        if let Ok(mut guard) = slot.bound_identity.lock()
            && guard.is_none()
        {
            *guard = Some(bound.clone());
        }
    }

    pub fn bound_identity(&self, data_dir: &Path, account_id: &str) -> Option<CodexBoundIdentity> {
        let slot = self.get_slot(data_dir, account_id);
        slot.bound_identity.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_verified_state_for_generation(
        &self,
        data_dir: &Path,
        account_id: &str,
        identity: CodexAccountIdentity,
        isolation_status: CodexIsolationStatus,
        credentials_store: CodexCredentialsStoreMode,
    ) -> i64 {
        let slot = self.get_slot(data_dir, account_id);
        let next_gen = slot.auth_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let subject = identity.subject();
        let org = identity.org();
        let bound = CodexBoundIdentity {
            subject: subject.clone(),
            email: identity.email.clone(),
            org: org.clone(),
            auth_generation: next_gen,
        };
        if let Ok(mut g) = slot.bound_identity.lock() {
            *g = Some(bound);
        }
        let multi = isolation_status == CodexIsolationStatus::IsolatedVerified
            && identity.has_non_secret_identity();
        let verified_result = CodexAccountProbeResult {
            auth_state: "ready".to_string(),
            verification_state: CodexVerificationState::Verified,
            isolation_status,
            identity_source: CodexIdentitySource::CliStatus,
            credentials_store,
            identity: Some(identity),
            bound_subject: subject,
            bound_org: org,
            failure_class: None,
            auth_generation: next_gen,
            error_message: None,
            multi_account_supported: multi,
            individual_logout_supported: multi,
            status_checks_executed: 0,
            stale_discarded: false,
        };
        if let Ok(mut last) = slot.last_result.lock() {
            *last = Some((next_gen, verified_result));
        }
        next_gen
    }

    pub async fn probe_account(&self, req: &CodexProbeRequest<'_>) -> CodexAccountProbeResult {
        self.run_coalesced_check(req, false).await
    }

    pub async fn refresh_account_token(
        &self,
        req: &CodexProbeRequest<'_>,
    ) -> CodexAccountProbeResult {
        self.run_coalesced_check(req, true).await
    }

    async fn run_coalesced_check(
        &self,
        req: &CodexProbeRequest<'_>,
        refresh_token: bool,
    ) -> CodexAccountProbeResult {
        let slot = self.get_slot(req.data_dir, req.account_id);
        if let Some(ref prev) = req.previous_bound {
            self.seed_bound_identity(req.data_dir, req.account_id, prev);
        }

        let started_gen = slot.auth_generation.load(Ordering::Acquire);
        let (tx, mut reset_guard) = {
            let target = if refresh_token {
                &slot.inflight_refresh
            } else {
                &slot.inflight_probe
            };
            let mut inflight = target.lock().await;
            if let Some(existing) = inflight.as_ref()
                && existing.started_gen == started_gen
            {
                let mut rx = existing.rx.clone();
                drop(inflight);
                if let Ok(res) = rx.wait_for(|v| v.is_some()).await
                    && let Some(mut shared) = res.clone()
                {
                    shared.status_checks_executed = 0;
                    return shared;
                }
                return self.fallback_after_wait(&slot, started_gen);
            }
            let (tx, rx) = watch::channel(None);
            *inflight = Some(InflightWatch { started_gen, rx });
            (
                tx,
                InflightResetGuard::new(Arc::clone(&slot), refresh_token, started_gen),
            )
        };

        let raw_result = if refresh_token {
            let _exclusive_guard = slot.op_lock.write().await;
            let previous_bound = slot.bound_identity.lock().ok().and_then(|g| g.clone());
            execute_codex_probe(req, true, started_gen, previous_bound.as_ref()).await
        } else {
            let _shared_guard = slot.op_lock.read().await;
            let previous_bound = slot.bound_identity.lock().ok().and_then(|g| g.clone());
            execute_codex_probe(req, false, started_gen, previous_bound.as_ref()).await
        };

        let final_result = self.commit_probe_result(&slot, started_gen, refresh_token, raw_result);

        let target = if refresh_token {
            &slot.inflight_refresh
        } else {
            &slot.inflight_probe
        };
        {
            let mut inflight = target.lock().await;
            if inflight
                .as_ref()
                .is_some_and(|w| w.started_gen == started_gen)
            {
                *inflight = None;
            }
        }
        reset_guard.disarm();
        let _ = tx.send(Some(final_result.clone()));
        final_result
    }

    fn fallback_after_wait(
        &self,
        slot: &CodexAccountSlot,
        started_gen: i64,
    ) -> CodexAccountProbeResult {
        let current_gen = slot.auth_generation.load(Ordering::Acquire);
        if let Ok(last) = slot.last_result.lock()
            && let Some((cached_gen, cached)) = last.as_ref()
            && *cached_gen >= current_gen
        {
            let mut cloned = cached.clone();
            cloned.status_checks_executed = 0;
            return cloned;
        }
        let bound = slot.bound_identity.lock().ok().and_then(|g| g.clone());
        CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: CodexIsolationStatus::Unverified,
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Unknown,
            identity: None,
            bound_subject: bound.as_ref().and_then(|b| b.subject.clone()),
            bound_org: bound.as_ref().and_then(|b| b.org.clone()),
            failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
            auth_generation: current_gen.max(started_gen),
            error_message: Some(
                "Codex 로그인 상태 확인이 중단되었습니다. 다시 확인해 주세요".to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: 0,
            stale_discarded: started_gen < current_gen,
        }
    }

    fn commit_probe_result(
        &self,
        slot: &CodexAccountSlot,
        started_gen: i64,
        refresh_token: bool,
        mut result: CodexAccountProbeResult,
    ) -> CodexAccountProbeResult {
        let current_gen = slot.auth_generation.load(Ordering::Acquire);
        if started_gen < current_gen {
            if let Ok(last) = slot.last_result.lock()
                && let Some((last_gen, cached)) = last.as_ref()
                && *last_gen >= current_gen
            {
                let mut newer = cached.clone();
                newer.stale_discarded = true;
                newer.status_checks_executed = result.status_checks_executed;
                return newer;
            }
            let bound = slot.bound_identity.lock().ok().and_then(|g| g.clone());
            return CodexAccountProbeResult {
                auth_state: "unknown".to_string(),
                verification_state: CodexVerificationState::Unverified,
                isolation_status: CodexIsolationStatus::Unverified,
                identity_source: CodexIdentitySource::None,
                credentials_store: result.credentials_store,
                identity: None,
                bound_subject: bound.as_ref().and_then(|b| b.subject.clone()),
                bound_org: bound.as_ref().and_then(|b| b.org.clone()),
                failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
                auth_generation: started_gen,
                error_message: None,
                multi_account_supported: false,
                individual_logout_supported: false,
                status_checks_executed: result.status_checks_executed,
                stale_discarded: true,
            };
        }

        if refresh_token && result.verification_state == CodexVerificationState::Verified {
            let bumped = slot.auth_generation.fetch_add(1, Ordering::AcqRel) + 1;
            result.auth_generation = bumped;
        } else {
            result.auth_generation = current_gen;
        }

        if result.verification_state == CodexVerificationState::Verified
            && let Some(ref id) = result.identity
            && id.has_non_secret_identity()
            && let Ok(mut bound_guard) = slot.bound_identity.lock()
        {
            let sub = id.subject();
            let org = id.org();
            result.bound_subject = sub.clone();
            result.bound_org = org.clone();
            *bound_guard = Some(CodexBoundIdentity {
                subject: sub,
                email: id.email.clone(),
                org,
                auth_generation: result.auth_generation,
            });
        } else if let Ok(bound_guard) = slot.bound_identity.lock()
            && let Some(ref bound) = *bound_guard
        {
            if result.bound_subject.is_none() {
                result.bound_subject = bound.subject.clone();
            }
            if result.bound_org.is_none() {
                result.bound_org = bound.org.clone();
            }
        }

        if let Ok(mut last_guard) = slot.last_result.lock() {
            *last_guard = Some((result.auth_generation, result.clone()));
        }
        result
    }

    pub async fn logout_account(
        &self,
        req: &CodexProbeRequest<'_>,
    ) -> Result<CodexLogoutResult, CodexLogoutError> {
        let guard = self
            .lock_account_for_logout(req.data_dir, req.account_id)
            .await;
        self.logout_account_with_lock(req, &guard).await
    }

    pub async fn logout_account_with_lock(
        &self,
        req: &CodexProbeRequest<'_>,
        exclusive_guard: &CodexAccountExclusiveGuard,
    ) -> Result<CodexLogoutResult, CodexLogoutError> {
        let expected_slot_key = Self::slot_key(req.data_dir, req.account_id);
        if exclusive_guard.slot_key != expected_slot_key || exclusive_guard.logout_flag.is_none() {
            return Err(CodexLogoutError::Failed(
                "로그아웃 잠금 소유권이 요청한 Codex 계정과 일치하지 않습니다".to_string(),
            ));
        }
        if !req.isolated {
            return Err(CodexLogoutError::Unsupported(
                "단일 호스트 로그인 프로필은 개별 로그아웃을 지원하지 않습니다".to_string(),
            ));
        }
        let Some(profile_dir) = req.profile_dir else {
            return Err(CodexLogoutError::Unsupported(
                "격리된 CODEX_HOME 경로가 없어 개별 로그아웃을 실행할 수 없습니다".to_string(),
            ));
        };

        let slot = self.get_slot(req.data_dir, req.account_id);

        let persisted_map = read_probes_map(req.data_dir);
        if let Some(persisted) = persisted_map.get(req.account_id) {
            if let Some(gen_val) = persisted.auth_generation {
                slot.auth_generation
                    .fetch_max(gen_val.max(1), Ordering::AcqRel);
            }
            if matches!(
                persisted.isolation_status.as_deref(),
                Some("host_shared" | "unsupported")
            ) {
                return Err(CodexLogoutError::Unsupported(
                    "저장된 격리 검증 결과 공유 OS 자격 증명 저장소가 감지되어 개별 로그아웃을 차단했습니다"
                        .to_string(),
                ));
            }
        }

        let previous_isolation = slot
            .last_result
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|(_, r)| r.isolation_status));
        if matches!(
            previous_isolation,
            Some(CodexIsolationStatus::HostShared | CodexIsolationStatus::Unsupported)
        ) {
            return Err(CodexLogoutError::Unsupported(
                "공유 OS 자격 증명 저장소가 감지되어 개별 로그아웃을 차단했습니다".to_string(),
            ));
        }

        let (extra_env, env_remove) = build_codex_subscription_env(Some(profile_dir));
        let pre_probe =
            run_codex_app_server_probe(req.bin, req.probe_env, &extra_env, &env_remove, false)
                .await;
        let observed_store = match pre_probe {
            AppServerProbeOutcome::Ok(probe) => {
                if probe.credentials_store == CodexCredentialsStoreMode::Ephemeral {
                    return Err(CodexLogoutError::Unsupported(
                        "임시(ephemeral) 저장소는 개별 로그아웃을 지원하지 않습니다".to_string(),
                    ));
                }
                let Some(reported) = probe.reported_codex_home.as_deref() else {
                    return Err(CodexLogoutError::Unsupported(
                        "Codex CLI가 codexHome을 확인하지 않아 개별 로그아웃을 차단했습니다"
                            .to_string(),
                    ));
                };
                if !canonical_paths_match(reported, profile_dir) {
                    return Err(CodexLogoutError::Unsupported(
                        "Codex CLI가 격리된 CODEX_HOME과 다른 경로를 사용하여 개별 로그아웃을 차단했습니다"
                            .to_string(),
                    ));
                }
                probe.credentials_store
            }
            AppServerProbeOutcome::RpcError(msg) if is_keychain_locked_error(&msg) => {
                return Err(CodexLogoutError::Failed(redact_sensitive_text(&msg)));
            }
            AppServerProbeOutcome::RpcError(msg) | AppServerProbeOutcome::Unavailable(msg) => {
                return Err(CodexLogoutError::Unsupported(format!(
                    "로그아웃 전 Codex 프로필 격리를 확인할 수 없어 차단했습니다: {}",
                    redact_sensitive_text(&msg)
                )));
            }
        };

        let canary =
            verify_canary_isolation(req.bin, req.data_dir, req.probe_env, observed_store, true)
                .await;
        match canary {
            CanaryIsolationVerdict::SharedStoreDetected => {
                return Err(CodexLogoutError::Unsupported(
                    "다른 프로필과 OS 자격 증명 저장소를 공유하고 있어 개별 로그아웃을 차단했습니다"
                        .to_string(),
                ));
            }
            CanaryIsolationVerdict::KeychainLocked(msg) => {
                return Err(CodexLogoutError::Failed(redact_sensitive_text(&msg)));
            }
            CanaryIsolationVerdict::CheckFailed(msg) => {
                return Err(CodexLogoutError::Unsupported(format!(
                    "프로필 격리를 확인할 수 없어 개별 로그아웃을 차단했습니다: {}",
                    redact_sensitive_text(&msg)
                )));
            }
            CanaryIsolationVerdict::Isolated => {}
        }

        slot.auth_generation.fetch_add(1, Ordering::AcqRel);

        let logout_run = run_codex_cli_subcommand(
            req.bin,
            &["logout"],
            req.probe_env,
            &extra_env,
            &env_remove,
            CODEX_LOGOUT_TIMEOUT,
        )
        .await;

        let cli_succeeded =
            !logout_run.timed_out && logout_run.spawn_error.is_none() && logout_run.code == Some(0);
        if !cli_succeeded {
            let rpc_result = run_codex_app_server_logout(
                req.bin,
                req.probe_env,
                &extra_env,
                &env_remove,
                profile_dir,
            )
            .await;
            if let Err(rpc_err) = rpc_result {
                let detail = format!(
                    "{} / {}",
                    format_run_detail("codex logout", &logout_run),
                    redact_sensitive_text(&rpc_err)
                );
                return Err(CodexLogoutError::Failed(detail));
            }
        }

        let verify_run = run_codex_cli_subcommand(
            req.bin,
            &["login", "status"],
            req.probe_env,
            &extra_env,
            &env_remove,
            req.probe_env.command_timeout,
        )
        .await;
        if verify_run.timed_out {
            return Err(CodexLogoutError::Failed(
                "codex logout 후 로그인 상태 확인 시간이 초과되었습니다".to_string(),
            ));
        }
        if verify_run.spawn_error.is_some() {
            return Err(CodexLogoutError::Failed(redact_sensitive_text(
                &format_run_detail("codex login status", &verify_run),
            )));
        }
        let verify_combined = format!("{}\n{}", verify_run.stdout, verify_run.stderr);
        if is_keychain_locked_error(&verify_combined) {
            return Err(CodexLogoutError::Failed(redact_sensitive_text(
                &verify_combined,
            )));
        }
        if is_transient_network_or_refresh_error(&verify_combined) {
            return Err(CodexLogoutError::Failed(redact_sensitive_text(
                &verify_combined,
            )));
        }
        if parse_codex_login(verify_run.code, &verify_combined).logged_in {
            return Err(CodexLogoutError::Failed(
                "codex logout 후에도 이 프로필의 로그인이 유지되고 있습니다".to_string(),
            ));
        }

        let post_gen = slot.auth_generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(mut bound) = slot.bound_identity.lock() {
            *bound = None;
        }
        let logged_out_snapshot = CodexAccountProbeResult {
            auth_state: "needs_login".to_string(),
            verification_state: CodexVerificationState::NeedsLogin,
            isolation_status: CodexIsolationStatus::IsolatedVerified,
            identity_source: CodexIdentitySource::None,
            credentials_store: observed_store,
            identity: None,
            bound_subject: None,
            bound_org: None,
            failure_class: Some(CodexAuthFailureClass::CliAuthExpired),
            auth_generation: post_gen,
            error_message: Some("Codex 로그아웃이 완료되었습니다. 다시 로그인하세요".to_string()),
            multi_account_supported: false,
            individual_logout_supported: true,
            status_checks_executed: 0,
            stale_discarded: false,
        };
        if let Ok(mut last) = slot.last_result.lock() {
            *last = Some((post_gen, logged_out_snapshot));
        }

        Ok(CodexLogoutResult {
            account_id: req.account_id.to_string(),
            auth_generation: post_gen,
            verification_state: CodexVerificationState::NeedsLogin,
        })
    }

    pub async fn verify_reauth_recovery(
        &self,
        req: &CodexProbeRequest<'_>,
        expected_bound: &CodexBoundIdentity,
    ) -> CodexReauthRecoveryOutcome {
        let slot = self.get_slot(req.data_dir, req.account_id);
        let _exclusive_guard = slot.op_lock.write().await;
        let started_gen = slot.auth_generation.load(Ordering::Acquire);
        let raw = execute_codex_probe(req, false, started_gen, None).await;

        if let Some(ref id) = raw.identity {
            if !id.is_chatgpt_subscription() {
                return CodexReauthRecoveryOutcome::IdentityMismatch {
                    expected_subject: expected_bound.subject.clone(),
                    observed_subject: id.subject(),
                    expected_org: expected_bound.org.clone(),
                    observed_org: id.org(),
                };
            }
            if !id.matches_bound(expected_bound) {
                return CodexReauthRecoveryOutcome::IdentityMismatch {
                    expected_subject: expected_bound.subject.clone(),
                    observed_subject: id.subject(),
                    expected_org: expected_bound.org.clone(),
                    observed_org: id.org(),
                };
            }
            if raw.verification_state == CodexVerificationState::Verified {
                let next_gen = self.set_verified_state_for_generation(
                    req.data_dir,
                    req.account_id,
                    id.clone(),
                    raw.isolation_status,
                    raw.credentials_store,
                );
                return CodexReauthRecoveryOutcome::Recovered {
                    auth_generation: next_gen,
                    identity: id.clone(),
                    isolation_status: raw.isolation_status,
                    credentials_store: raw.credentials_store,
                };
            }
        }

        if raw.verification_state == CodexVerificationState::NeedsLogin {
            return CodexReauthRecoveryOutcome::StillNeedsLogin;
        }

        CodexReauthRecoveryOutcome::CheckFailed {
            failure_class: raw
                .failure_class
                .unwrap_or(CodexAuthFailureClass::AuthCheckDelayed),
            message: raw
                .error_message
                .unwrap_or_else(|| "재인증 후 계정 신원을 확인하지 못했습니다".to_string()),
        }
    }
}

pub async fn preflight_codex_turn_account(
    data_dir: &Path,
    account_id: Option<&str>,
) -> Result<CodexTurnPreflight, (&'static str, String)> {
    let Some(acct_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(CodexTurnPreflight {
            started_generation: 1,
        });
    };
    let coordinator = global_codex_coordinator();
    let slot = coordinator.get_slot(data_dir, acct_id);
    let logout_seq_before = slot.logout_seq.load(Ordering::Acquire);
    let _op_read_guard = match slot.op_lock.try_read() {
        Ok(guard) => {
            if slot.logout_in_progress.load(Ordering::Acquire) {
                return Err((
                    "account_logout_in_progress",
                    "이 Codex 계정의 로그아웃이 진행 중이라 새 작업을 시작할 수 없습니다"
                        .to_string(),
                ));
            }
            guard
        }
        Err(_) => {
            if slot.logout_in_progress.load(Ordering::Acquire) {
                return Err((
                    "account_logout_in_progress",
                    "이 Codex 계정의 로그아웃이 진행 중이라 새 작업을 시작할 수 없습니다"
                        .to_string(),
                ));
            }
            let guard = slot.op_lock.read().await;
            if slot.logout_in_progress.load(Ordering::Acquire)
                || slot.logout_seq.load(Ordering::Acquire) != logout_seq_before
            {
                return Err((
                    "account_logout_in_progress",
                    "이 Codex 계정의 로그아웃이 진행 중이라 새 작업을 시작할 수 없습니다"
                        .to_string(),
                ));
            }
            guard
        }
    };
    let probes = read_probes_map(data_dir);
    if let Some(snap) = probes.get(acct_id) {
        coordinator.seed_bound_identity_from_snapshot(data_dir, acct_id, snap);
        if snap.verification_state.as_deref() == Some("unsupported") {
            return Err((
                "account_multi_login_unsupported",
                snap.error_message.clone().unwrap_or_else(|| {
                    "프로필 격리가 지원되지 않아 이 Codex 계정으로 실행할 수 없습니다".to_string()
                }),
            ));
        }
        if snap.failure_class.as_deref() == Some("account_org_mismatch") {
            return Err((
                "account_identity_unverified",
                snap.error_message.clone().unwrap_or_else(|| {
                    "이 Codex 프로필의 계정 또는 조직이 기존 연결과 다릅니다. 다시 확인하세요"
                        .to_string()
                }),
            ));
        }
    }
    let started_generation = coordinator.current_generation(data_dir, acct_id);
    Ok(CodexTurnPreflight { started_generation })
}

pub fn reconcile_codex_turn_error(
    data_dir: &Path,
    account_id: Option<&str>,
    started_generation: i64,
    error_code: &'static str,
    error_message: &str,
) -> CodexTurnErrorReconciliation {
    if error_code != "auth_required" {
        return CodexTurnErrorReconciliation {
            code: error_code,
            message: error_message.to_string(),
            persist_needs_login: false,
            updated_snapshot: None,
        };
    }
    let current_generation = account_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|id| global_codex_coordinator().current_generation(data_dir, id))
        .unwrap_or(started_generation);

    match classify_codex_runtime_auth_error(error_message, started_generation, current_generation) {
        CodexRuntimeAuthDecision::IgnoreStaleGeneration => CodexTurnErrorReconciliation {
            code: "auth_generation_stale",
            message: "이전 인증 세대에서 발생한 오류입니다. 현재 연결은 유지되며 사용자가 다시 시도할 때 새 인증을 사용합니다"
                .to_string(),
            persist_needs_login: false,
            updated_snapshot: None,
        },
        CodexRuntimeAuthDecision::TransientPreserveLogin(class) => {
            let msg = match class {
                CodexAuthFailureClass::OsKeychainLocked => {
                    "OS 자격 증명 저장소가 잠겨 있어 인증을 확인하지 못했습니다. 잠금을 해제한 뒤 다시 시도하세요"
                        .to_string()
                }
                CodexAuthFailureClass::NetworkError => {
                    "일시적인 네트워크 또는 갱신 오류입니다. 로그인은 유지되며 잠시 후 다시 시도하세요"
                        .to_string()
                }
                CodexAuthFailureClass::CliAuthExpired
                | CodexAuthFailureClass::AuthCheckDelayed
                | CodexAuthFailureClass::AccountOrgMismatch
                | CodexAuthFailureClass::ModelRestricted
                | CodexAuthFailureClass::WorkspacePermissionDenied
                | CodexAuthFailureClass::SubscriptionLimitExhausted
                | CodexAuthFailureClass::UsageApiFailed => error_message.to_string(),
            };
            CodexTurnErrorReconciliation {
                code: "auth_check_transient",
                message: msg,
                persist_needs_login: false,
                updated_snapshot: None,
            }
        }
        CodexRuntimeAuthDecision::NotAuthExpiry(class) => {
            let mapped = match class {
                CodexAuthFailureClass::ModelRestricted => "unsupported_model",
                CodexAuthFailureClass::WorkspacePermissionDenied => "workspace_permission_denied",
                CodexAuthFailureClass::SubscriptionLimitExhausted => "usage_limit_reached",
                CodexAuthFailureClass::UsageApiFailed => "usage_api_failed",
                CodexAuthFailureClass::CliAuthExpired
                | CodexAuthFailureClass::AuthCheckDelayed
                | CodexAuthFailureClass::NetworkError
                | CodexAuthFailureClass::OsKeychainLocked
                | CodexAuthFailureClass::AccountOrgMismatch => "cli_error",
            };
            CodexTurnErrorReconciliation {
                code: mapped,
                message: error_message.to_string(),
                persist_needs_login: false,
                updated_snapshot: None,
            }
        }
        CodexRuntimeAuthDecision::RequiresReauth => {
            let updated_snapshot = account_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|id| {
                    let prev_map = read_probes_map(data_dir);
                    let prev = prev_map.get(id);
                    let bound = global_codex_coordinator()
                        .bound_identity(data_dir, id)
                        .or_else(|| prev.and_then(CodexBoundIdentity::from_snapshot));
                    AccountProbeSnapshot {
                        auth_state: "needs_login".to_string(),
                        account_email: prev.and_then(|p| p.account_email.clone()),
                        login_expires_at: None,
                        last_checked_at: now_iso(),
                        error_message: Some(
                            "Codex 인증이 만료되었습니다. 같은 계정으로 다시 로그인한 뒤 재시도하세요"
                                .to_string(),
                        ),
                        quota_status: None,
                        verification_state: Some(
                            CodexVerificationState::NeedsLogin.as_str().to_string(),
                        ),
                        isolation_status: prev.and_then(|p| p.isolation_status.clone()),
                        identity_source: Some(CodexIdentitySource::None.as_str().to_string()),
                        identity_subject: None,
                        identity_org: None,
                        bound_subject: bound.as_ref().and_then(|b| b.subject.clone()),
                        bound_org: bound.as_ref().and_then(|b| b.org.clone()),
                        auth_generation: Some(current_generation),
                        failure_class: Some(
                            CodexAuthFailureClass::CliAuthExpired.as_str().to_string(),
                        ),
                        recheck_attempt: None,
                        next_retry_at: None,
                    }
                });
            CodexTurnErrorReconciliation {
                code: "auth_required",
                message: error_message.to_string(),
                persist_needs_login: true,
                updated_snapshot,
            }
        }
    }
}

pub fn classify_codex_runtime_auth_error(
    output: &str,
    started_generation: i64,
    current_generation: i64,
) -> CodexRuntimeAuthDecision {
    if started_generation < current_generation {
        return CodexRuntimeAuthDecision::IgnoreStaleGeneration;
    }
    if is_keychain_locked_error(output) {
        return CodexRuntimeAuthDecision::TransientPreserveLogin(
            CodexAuthFailureClass::OsKeychainLocked,
        );
    }
    if is_rate_limit_error(output) {
        return CodexRuntimeAuthDecision::NotAuthExpiry(
            CodexAuthFailureClass::SubscriptionLimitExhausted,
        );
    }
    if is_model_restricted_error(output) {
        return CodexRuntimeAuthDecision::NotAuthExpiry(CodexAuthFailureClass::ModelRestricted);
    }
    if is_workspace_permission_error(output) {
        return CodexRuntimeAuthDecision::NotAuthExpiry(
            CodexAuthFailureClass::WorkspacePermissionDenied,
        );
    }
    if is_usage_api_error(output) {
        return CodexRuntimeAuthDecision::NotAuthExpiry(CodexAuthFailureClass::UsageApiFailed);
    }
    if is_transient_network_or_refresh_error(output) {
        return CodexRuntimeAuthDecision::TransientPreserveLogin(
            CodexAuthFailureClass::NetworkError,
        );
    }
    if is_explicit_auth_expiry_error(output) {
        return CodexRuntimeAuthDecision::RequiresReauth;
    }
    CodexRuntimeAuthDecision::TransientPreserveLogin(CodexAuthFailureClass::AuthCheckDelayed)
}

pub fn format_codex_isolated_login_command(profile_dir: &Path, login_command: &str) -> String {
    let dir = profile_dir.display().to_string();
    let escaped = dir.replace('\'', "'\\''");
    format!(
        "{}='{}' {}",
        ProfileDirEnv::CodexHome.env_var_name(),
        escaped,
        login_command
    )
}

pub fn build_codex_subscription_env(
    profile_dir: Option<&Path>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut extra_env = BTreeMap::new();
    let isolated = profile_dir.is_some();
    if let Some(dir) = profile_dir {
        extra_env.insert(
            ProfileDirEnv::CodexHome.env_var_name().to_string(),
            dir.display().to_string(),
        );
    }
    let env_remove = SupportedProvider::Codex
        .descriptor()
        .account_env
        .subscription_removals(isolated);
    (extra_env, env_remove)
}

pub fn canonical_paths_match(a: &Path, b: &Path) -> bool {
    let ca = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb
}

pub fn is_keychain_locked_error(output: &str) -> bool {
    contains_ascii_ci(output, "keychain is locked")
        || contains_ascii_ci(output, "user interaction is not allowed")
        || contains_ascii_ci(output, "errsecinteractionnotallowed")
        || contains_ascii_ci(output, "keyring locked")
        || contains_ascii_ci(output, "secret service error")
        || contains_ascii_ci(output, "secret service unavailable")
        || contains_ascii_ci(output, "dbus error")
        || contains_ascii_ci(output, "credential store locked")
        || contains_ascii_ci(output, "cannot unlock keychain")
        || contains_ascii_ci(output, "cannot unlock keyring")
        || contains_ascii_ci(output, "keyring error")
        || contains_ascii_ci(output, "os credential store is locked")
}

pub fn is_transient_network_or_refresh_error(output: &str) -> bool {
    contains_ascii_ci(output, "timed out")
        || contains_ascii_ci(output, "request timeout")
        || contains_ascii_ci(output, "connection refused")
        || contains_ascii_ci(output, "connection reset")
        || contains_ascii_ci(output, "network is unreachable")
        || contains_ascii_ci(output, "temporary failure in name resolution")
        || contains_ascii_ci(output, "dns lookup failed")
        || contains_ascii_ci(output, "dns error")
        || contains_ascii_ci(output, "temporarily unavailable")
        || contains_ascii_ci(output, "service unavailable")
        || contains_ascii_ci(output, "bad gateway")
        || contains_ascii_ci(output, "http 502")
        || contains_ascii_ci(output, "http 503")
        || contains_ascii_ci(output, "http 504")
        || contains_ascii_ci(output, "status 502")
        || contains_ascii_ci(output, "status 503")
        || contains_ascii_ci(output, "status 504")
        || contains_ascii_ci(output, "econnreset")
        || contains_ascii_ci(output, "etimedout")
        || contains_ascii_ci(output, "refresh in progress")
        || contains_ascii_ci(output, "token refresh retry")
}

fn is_rate_limit_error(output: &str) -> bool {
    contains_ascii_ci(output, "rate limit")
        || contains_ascii_ci(output, "usage limit")
        || contains_ascii_ci(output, "too many requests")
        || contains_ascii_ci(output, "http 429")
        || contains_ascii_ci(output, "status 429")
        || contains_ascii_ci(output, "429 too many")
}

fn is_model_restricted_error(output: &str) -> bool {
    contains_ascii_ci(output, "model not found")
        || contains_ascii_ci(output, "model_not_found")
        || contains_ascii_ci(output, "unsupported_model")
        || contains_ascii_ci(output, "not available on your plan")
        || contains_ascii_ci(output, "model restricted")
}

fn is_workspace_permission_error(output: &str) -> bool {
    contains_ascii_ci(output, "insufficient_permissions")
        || contains_ascii_ci(output, "workspace permission")
        || contains_ascii_ci(output, "forbidden for workspace")
        || contains_ascii_ci(output, "403 forbidden")
        || contains_ascii_ci(output, "organization policy denied")
}

fn is_usage_api_error(output: &str) -> bool {
    contains_ascii_ci(output, "ratelimits/read")
        || contains_ascii_ci(output, "usage api")
        || contains_ascii_ci(output, "quota endpoint")
}

pub fn is_explicit_auth_expiry_error(output: &str) -> bool {
    contains_ascii_ci(output, "not logged in")
        || contains_ascii_ci(output, "logged out")
        || contains_ascii_ci(output, "login required")
        || contains_ascii_ci(output, "please login")
        || contains_ascii_ci(output, "unauthenticated")
        || contains_ascii_ci(output, "unauthorized")
        || contains_ascii_ci(output, "http 401")
        || contains_ascii_ci(output, "status 401")
        || contains_ascii_ci(output, "401 unauthorized")
        || contains_ascii_ci(output, "auth expired")
        || contains_ascii_ci(output, "token expired")
        || contains_ascii_ci(output, "refresh_token_reused")
        || contains_ascii_ci(output, "invalid_grant")
        || contains_ascii_ci(output, "token_revoked")
        || contains_ascii_ci(output, "re-authenticate")
        || contains_ascii_ci(output, "authentication required")
}

#[derive(Debug, Clone)]
struct AppServerAccountProbe {
    reported_codex_home: Option<PathBuf>,
    credentials_store: CodexCredentialsStoreMode,
    identity: Option<CodexAccountIdentity>,
    requires_openai_auth: bool,
}

#[derive(Debug, Clone)]
enum AppServerProbeOutcome {
    Ok(AppServerAccountProbe),
    RpcError(String),
    Unavailable(String),
}

#[derive(Debug, Clone)]
enum CanaryIsolationVerdict {
    Isolated,
    SharedStoreDetected,
    KeychainLocked(String),
    CheckFailed(String),
}

async fn run_codex_cli_subcommand(
    program: &Path,
    args: &[&str],
    env: &SetupProbeEnv,
    extra_env: &BTreeMap<String, String>,
    env_remove: &[String],
    timeout: Duration,
) -> CommandRun {
    let mut cmd = crate::git_env::command_tokio_without_git_env(program);
    if isolated_bin_dir_from_env().is_some() || !env.use_enriched_home_dirs {
        apply_isolated_env_clear(&mut cmd);
    }
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    crate::providers::drivers::strip_parent_session_env(&mut cmd);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    let profile_env_key = ProfileDirEnv::CodexHome.env_var_name();
    if !extra_env.contains_key(profile_env_key) {
        cmd.env_remove(profile_env_key);
    }
    for key in env_remove {
        cmd.env_remove(key);
    }
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PATH", env.effective_search_path())
        .env("HOME", &env.home)
        .envs(extra_env);

    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return CommandRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_error: Some(err.to_string()),
            };
        }
    };

    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => CommandRun {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            timed_out: false,
            spawn_error: None,
        },
        Ok(Err(err)) => CommandRun {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            spawn_error: Some(err.to_string()),
        },
        Err(_) => CommandRun {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            spawn_error: None,
        },
    }
}

async fn run_codex_app_server_probe(
    bin: &Path,
    env: &SetupProbeEnv,
    extra_env: &BTreeMap<String, String>,
    env_remove: &[String],
    refresh_token: bool,
) -> AppServerProbeOutcome {
    let timeout = env.command_timeout.max(CODEX_APP_SERVER_PROBE_TIMEOUT);
    let mut cmd = crate::git_env::command_tokio_without_git_env(bin);
    if isolated_bin_dir_from_env().is_some() || !env.use_enriched_home_dirs {
        apply_isolated_env_clear(&mut cmd);
    }
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    crate::providers::drivers::strip_parent_session_env(&mut cmd);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    let profile_env_key = ProfileDirEnv::CodexHome.env_var_name();
    if !extra_env.contains_key(profile_env_key) {
        cmd.env_remove(profile_env_key);
    }
    for key in env_remove {
        cmd.env_remove(key);
    }
    cmd.arg("app-server")
        .args([
            "-c",
            "mcp_servers={}",
            "-c",
            "check_for_update_on_startup=false",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PATH", env.effective_search_path())
        .env("HOME", &env.home)
        .envs(extra_env);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => return AppServerProbeOutcome::Unavailable(err.to_string()),
    };
    let Some(mut stdin) = child.stdin.take() else {
        terminate_child(&mut child).await;
        return AppServerProbeOutcome::Unavailable("stdin unavailable".to_string());
    };
    let Some(stdout) = child.stdout.take() else {
        terminate_child(&mut child).await;
        return AppServerProbeOutcome::Unavailable("stdout unavailable".to_string());
    };
    let stderr_task = tokio::spawn(crate::model_discovery::read_stderr_string(
        child.stderr.take(),
    ));

    let outcome = tokio::time::timeout(timeout, async {
        let mut lines = BufReader::new(stdout).lines();
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"af-desk\",\"version\":\"0.1\"}}}\n")
            .await
            .map_err(|e| AppServerProbeOutcome::Unavailable(e.to_string()))?;
        stdin
            .flush()
            .await
            .map_err(|e| AppServerProbeOutcome::Unavailable(e.to_string()))?;
        let init_resp = read_json_line_matching(&mut lines, |v| v["id"] == 1)
            .await
            .map_err(AppServerProbeOutcome::Unavailable)?;
        if let Some(err) = init_resp.get("error") {
            let msg = non_empty_str(err.get("message")).unwrap_or("Codex initialize failed");
            return Err(AppServerProbeOutcome::RpcError(msg.to_string()));
        }
        let reported_codex_home = init_resp
            .pointer("/result/codexHome")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n")
            .await
            .map_err(|e| AppServerProbeOutcome::Unavailable(e.to_string()))?;
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"config/read\",\"params\":{}}\n")
            .await
            .map_err(|e| AppServerProbeOutcome::Unavailable(e.to_string()))?;
        let account_req = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "account/read",
            "params": { "refreshToken": refresh_token },
        });
        stdin
            .write_all(format!("{account_req}\n").as_bytes())
            .await
            .map_err(|e| AppServerProbeOutcome::Unavailable(e.to_string()))?;
        stdin
            .flush()
            .await
            .map_err(|e| AppServerProbeOutcome::Unavailable(e.to_string()))?;

        let mut credentials_store = CodexCredentialsStoreMode::Unknown;
        let mut account_reply: Option<Value> = None;
        let mut saw_config = false;

        for _ in 0..64 {
            let line = match lines.next_line().await {
                Ok(Some(l)) => l,
                Ok(None) => break,
                Err(e) => return Err(AppServerProbeOutcome::Unavailable(e.to_string())),
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if val.get("id") == Some(&json!(2)) {
                saw_config = true;
                if let Some(store_raw) = val
                    .pointer("/result/config/cli_auth_credentials_store")
                    .and_then(Value::as_str)
                {
                    credentials_store = CodexCredentialsStoreMode::parse(Some(store_raw));
                }
            } else if val.get("id") == Some(&json!(3)) {
                account_reply = Some(val);
            }
            if saw_config && account_reply.is_some() {
                break;
            }
        }

        let Some(reply) = account_reply else {
            return Err(AppServerProbeOutcome::Unavailable(
                "account/read response missing".to_string(),
            ));
        };
        if let Some(err) = reply.get("error") {
            let msg = non_empty_str(err.get("message")).unwrap_or("account/read failed");
            return Err(AppServerProbeOutcome::RpcError(msg.to_string()));
        }
        let result = reply.get("result").unwrap_or(&Value::Null);
        let parsed = parse_codex_account_read_result(result);
        Ok(AppServerAccountProbe {
            reported_codex_home,
            credentials_store,
            identity: parsed.0,
            requires_openai_auth: parsed.1,
        })
    })
    .await;

    drop(stdin);
    terminate_child(&mut child).await;
    let stderr = stderr_task.await.unwrap_or_default();

    match outcome {
        Ok(Ok(probe)) => AppServerProbeOutcome::Ok(probe),
        Ok(Err(AppServerProbeOutcome::RpcError(msg))) => {
            if stderr.trim().is_empty() {
                AppServerProbeOutcome::RpcError(msg)
            } else {
                AppServerProbeOutcome::RpcError(format!("{msg}: {}", stderr.trim()))
            }
        }
        Ok(Err(AppServerProbeOutcome::Unavailable(msg))) => {
            if stderr.trim().is_empty() {
                AppServerProbeOutcome::Unavailable(msg)
            } else {
                AppServerProbeOutcome::Unavailable(format!("{msg}: {}", stderr.trim()))
            }
        }
        Ok(Err(AppServerProbeOutcome::Ok(probe))) => AppServerProbeOutcome::Ok(probe),
        Err(_) => AppServerProbeOutcome::RpcError("Timed out running codex app-server".to_string()),
    }
}

async fn run_codex_app_server_logout(
    bin: &Path,
    env: &SetupProbeEnv,
    extra_env: &BTreeMap<String, String>,
    env_remove: &[String],
    expected_profile_dir: &Path,
) -> Result<(), String> {
    let mut cmd = crate::git_env::command_tokio_without_git_env(bin);
    if isolated_bin_dir_from_env().is_some() || !env.use_enriched_home_dirs {
        apply_isolated_env_clear(&mut cmd);
    }
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    crate::providers::drivers::strip_parent_session_env(&mut cmd);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    for key in env_remove {
        cmd.env_remove(key);
    }
    cmd.arg("app-server")
        .args([
            "-c",
            "mcp_servers={}",
            "-c",
            "check_for_update_on_startup=false",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PATH", env.effective_search_path())
        .env("HOME", &env.home)
        .envs(extra_env);

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "stdin unavailable".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "stdout unavailable".to_string())?;

    let outcome = tokio::time::timeout(CODEX_LOGOUT_TIMEOUT, async {
        let mut lines = BufReader::new(stdout).lines();
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"af-desk\",\"version\":\"0.1\"}}}\n")
            .await
            .map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        let init = read_json_line_matching(&mut lines, |v| v["id"] == 1).await?;
        let Some(reported) = init
            .pointer("/result/codexHome")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Err("codexHome missing before account/logout".to_string());
        };
        if !canonical_paths_match(Path::new(reported), expected_profile_dir) {
            return Err("codexHome mismatch before account/logout".to_string());
        }
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n")
            .await
            .map_err(|e| e.to_string())?;
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"account/logout\",\"params\":{}}\n")
            .await
            .map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        let resp = read_json_line_matching(&mut lines, |v| v["id"] == 2).await?;
        if let Some(err) = resp.get("error") {
            let msg = non_empty_str(err.get("message")).unwrap_or("account/logout failed");
            return Err(msg.to_string());
        }
        Ok(())
    })
    .await;

    drop(stdin);
    terminate_child(&mut child).await;
    match outcome {
        Ok(res) => res,
        Err(_) => Err("Timed out running codex account/logout".to_string()),
    }
}

pub fn parse_codex_account_read_result(result: &Value) -> (Option<CodexAccountIdentity>, bool) {
    let requires_openai_auth = result
        .get("requiresOpenaiAuth")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let Some(acc) = result.get("account").filter(|v| v.is_object()) else {
        return (None, requires_openai_auth);
    };
    let Some(account_type) = non_empty_str(acc.get("type")).map(ToString::to_string) else {
        return (None, requires_openai_auth);
    };
    let email = non_empty_str(acc.get("email")).map(ToString::to_string);
    let plan_type = non_empty_str(acc.get("planType")).map(ToString::to_string);
    let workspace_name = non_empty_str(acc.get("workspaceName")).map(ToString::to_string);
    let user_id = non_empty_str(result.get("userId"))
        .or_else(|| non_empty_str(acc.get("userId")))
        .map(ToString::to_string);
    let workspace_id = non_empty_str(result.pointer("/workspaceRouting/chatgptAccountId"))
        .or_else(|| non_empty_str(result.get("accountId")))
        .or_else(|| non_empty_str(acc.get("accountId")))
        .map(ToString::to_string);

    (
        Some(CodexAccountIdentity {
            account_type,
            email,
            user_id,
            workspace_id,
            workspace_name,
            plan_type,
        }),
        requires_openai_auth,
    )
}

async fn verify_canary_isolation(
    bin: &Path,
    data_dir: &Path,
    probe_env: &SetupProbeEnv,
    store_mode: CodexCredentialsStoreMode,
    probe_app_server: bool,
) -> CanaryIsolationVerdict {
    let effective_store_mode = match store_mode {
        CodexCredentialsStoreMode::Unknown => CodexCredentialsStoreMode::Auto,
        CodexCredentialsStoreMode::File => CodexCredentialsStoreMode::File,
        CodexCredentialsStoreMode::Keyring => CodexCredentialsStoreMode::Keyring,
        CodexCredentialsStoreMode::Auto => CodexCredentialsStoreMode::Auto,
        CodexCredentialsStoreMode::Ephemeral => CodexCredentialsStoreMode::Ephemeral,
    };
    let canary_guard = match CanaryDirGuard::create_for_store_mode(data_dir, effective_store_mode) {
        Ok(g) => g,
        Err(msg) => return CanaryIsolationVerdict::CheckFailed(msg),
    };
    let (canary_env, canary_remove) = build_codex_subscription_env(Some(canary_guard.path()));
    let run = run_codex_cli_subcommand(
        bin,
        &["login", "status"],
        probe_env,
        &canary_env,
        &canary_remove,
        probe_env.command_timeout,
    )
    .await;
    if run.timed_out {
        return CanaryIsolationVerdict::CheckFailed(
            "격리 검증(codex login status) 시간이 초과되었습니다".to_string(),
        );
    }
    if run.spawn_error.is_some() {
        return CanaryIsolationVerdict::CheckFailed(format_run_detail("codex login status", &run));
    }
    let combined = format!("{}\n{}", run.stdout, run.stderr);
    if is_keychain_locked_error(&combined) {
        return CanaryIsolationVerdict::KeychainLocked(redact_sensitive_text(&combined));
    }
    let parsed = parse_codex_login(run.code, &combined);
    if parsed.logged_in {
        return CanaryIsolationVerdict::SharedStoreDetected;
    }

    if probe_app_server && effective_store_mode.uses_os_store_candidate() {
        match run_codex_app_server_probe(bin, probe_env, &canary_env, &canary_remove, false).await {
            AppServerProbeOutcome::Ok(probe) => {
                let Some(reported) = probe.reported_codex_home.as_deref() else {
                    return CanaryIsolationVerdict::CheckFailed(
                        "격리 검증 응답에 codexHome이 없습니다".to_string(),
                    );
                };
                if !canonical_paths_match(reported, canary_guard.path()) {
                    return CanaryIsolationVerdict::SharedStoreDetected;
                }
                if probe.identity.is_some() {
                    return CanaryIsolationVerdict::SharedStoreDetected;
                }
            }
            AppServerProbeOutcome::RpcError(msg) => {
                if is_keychain_locked_error(&msg) {
                    return CanaryIsolationVerdict::KeychainLocked(redact_sensitive_text(&msg));
                }
                return CanaryIsolationVerdict::CheckFailed(redact_sensitive_text(&msg));
            }
            AppServerProbeOutcome::Unavailable(msg) => {
                return CanaryIsolationVerdict::CheckFailed(redact_sensitive_text(&msg));
            }
        }
    }

    CanaryIsolationVerdict::Isolated
}

fn preserved_bound_fields(
    previous_bound: Option<&CodexBoundIdentity>,
) -> (Option<String>, Option<String>) {
    (
        previous_bound.and_then(|b| b.subject.clone()),
        previous_bound.and_then(|b| b.org.clone()),
    )
}

async fn execute_codex_probe(
    req: &CodexProbeRequest<'_>,
    refresh_token: bool,
    auth_generation: i64,
    previous_bound: Option<&CodexBoundIdentity>,
) -> CodexAccountProbeResult {
    let (extra_env, env_remove) = build_codex_subscription_env(req.profile_dir);
    let (bound_subject, bound_org) = preserved_bound_fields(previous_bound);
    let mut checks_executed: u64 = 1;

    let status_run = run_codex_cli_subcommand(
        req.bin,
        &["login", "status"],
        req.probe_env,
        &extra_env,
        &env_remove,
        req.probe_env.command_timeout,
    )
    .await;

    if status_run.timed_out {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: CodexIsolationStatus::Unverified,
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Unknown,
            identity: None,
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
            auth_generation,
            error_message: Some(
                "Codex 로그인 상태 확인 시간이 초과되었습니다. 잠시 후 다시 확인하세요".to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }
    if status_run.spawn_error.is_some() {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: CodexIsolationStatus::Unverified,
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Unknown,
            identity: None,
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
            auth_generation,
            error_message: Some(redact_sensitive_text(&format_run_detail(
                "codex login status",
                &status_run,
            ))),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    let combined = format!("{}\n{}", status_run.stdout, status_run.stderr);
    if is_keychain_locked_error(&combined) {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: CodexIsolationStatus::Unverified,
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Keyring,
            identity: None,
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::OsKeychainLocked),
            auth_generation,
            error_message: Some(
                "OS 자격 증명 저장소가 잠겨 있어 Codex 로그인 상태를 확인하지 못했습니다"
                    .to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }
    if is_transient_network_or_refresh_error(&combined) {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: CodexIsolationStatus::Unverified,
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Unknown,
            identity: None,
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::NetworkError),
            auth_generation,
            error_message: Some(
                "일시적인 통신 또는 갱신 지연으로 Codex 로그인 상태를 확인하지 못했습니다"
                    .to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    let parsed_login = parse_codex_login(status_run.code, &combined);
    if parsed_login.logged_in
        && parsed_login
            .auth_method
            .as_deref()
            .is_some_and(|m| contains_ascii_ci(m, "api key") || contains_ascii_ci(m, "apikey"))
    {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: if req.isolated {
                CodexIsolationStatus::Unverified
            } else {
                CodexIsolationStatus::HostShared
            },
            identity_source: CodexIdentitySource::CliStatus,
            credentials_store: CodexCredentialsStoreMode::Unknown,
            identity: Some(CodexAccountIdentity {
                account_type: "apiKey".to_string(),
                email: None,
                user_id: None,
                workspace_id: None,
                workspace_name: None,
                plan_type: None,
            }),
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::AccountOrgMismatch),
            auth_generation,
            error_message: Some(
                "구독 프로필에 API 키 인증이 감지되었습니다. 공식 ChatGPT 로그인을 사용하세요"
                    .to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    if !parsed_login.logged_in
        && (is_explicit_auth_expiry_error(&combined)
            || (status_run.code == Some(1) && combined.trim().is_empty()))
    {
        return CodexAccountProbeResult {
            auth_state: "needs_login".to_string(),
            verification_state: CodexVerificationState::NeedsLogin,
            isolation_status: if req.isolated {
                CodexIsolationStatus::Unverified
            } else {
                CodexIsolationStatus::HostShared
            },
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Unknown,
            identity: None,
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::CliAuthExpired),
            auth_generation,
            error_message: Some("Codex 로그인이 필요합니다".to_string()),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    if !parsed_login.logged_in {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: CodexIsolationStatus::Unverified,
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Unknown,
            identity: None,
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
            auth_generation,
            error_message: Some(redact_sensitive_text(&format_run_detail(
                "codex login status",
                &status_run,
            ))),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    let app_probe = run_codex_app_server_probe(
        req.bin,
        req.probe_env,
        &extra_env,
        &env_remove,
        refresh_token,
    )
    .await;

    let (reported_codex_home, credentials_store, identity, requires_openai_auth) = match app_probe {
        AppServerProbeOutcome::Ok(probe) => (
            probe.reported_codex_home,
            probe.credentials_store,
            probe.identity,
            probe.requires_openai_auth,
        ),
        AppServerProbeOutcome::RpcError(msg) => {
            if is_keychain_locked_error(&msg) {
                return CodexAccountProbeResult {
                    auth_state: "error".to_string(),
                    verification_state: CodexVerificationState::Unverified,
                    isolation_status: CodexIsolationStatus::Unverified,
                    identity_source: CodexIdentitySource::None,
                    credentials_store: CodexCredentialsStoreMode::Keyring,
                    identity: None,
                    bound_subject,
                    bound_org,
                    failure_class: Some(CodexAuthFailureClass::OsKeychainLocked),
                    auth_generation,
                    error_message: Some(
                        "OS 자격 증명 저장소가 잠겨 있어 Codex 계정 신원을 확인하지 못했습니다"
                            .to_string(),
                    ),
                    multi_account_supported: false,
                    individual_logout_supported: false,
                    status_checks_executed: checks_executed,
                    stale_discarded: false,
                };
            }
            if is_transient_network_or_refresh_error(&msg) {
                return CodexAccountProbeResult {
                    auth_state: "error".to_string(),
                    verification_state: CodexVerificationState::Unverified,
                    isolation_status: CodexIsolationStatus::Unverified,
                    identity_source: CodexIdentitySource::None,
                    credentials_store: CodexCredentialsStoreMode::Unknown,
                    identity: None,
                    bound_subject,
                    bound_org,
                    failure_class: Some(CodexAuthFailureClass::NetworkError),
                    auth_generation,
                    error_message: Some(
                        "일시적인 통신 지연으로 Codex 계정 신원을 확인하지 못했습니다".to_string(),
                    ),
                    multi_account_supported: false,
                    individual_logout_supported: false,
                    status_checks_executed: checks_executed,
                    stale_discarded: false,
                };
            }
            if is_explicit_auth_expiry_error(&msg) {
                return CodexAccountProbeResult {
                    auth_state: "needs_login".to_string(),
                    verification_state: CodexVerificationState::NeedsLogin,
                    isolation_status: if req.isolated {
                        CodexIsolationStatus::Unverified
                    } else {
                        CodexIsolationStatus::HostShared
                    },
                    identity_source: CodexIdentitySource::None,
                    credentials_store: CodexCredentialsStoreMode::Unknown,
                    identity: None,
                    bound_subject,
                    bound_org,
                    failure_class: Some(CodexAuthFailureClass::CliAuthExpired),
                    auth_generation,
                    error_message: Some(
                        "Codex 로그인 갱신이 만료되었습니다. 다시 로그인하세요".to_string(),
                    ),
                    multi_account_supported: false,
                    individual_logout_supported: false,
                    status_checks_executed: checks_executed,
                    stale_discarded: false,
                };
            }
            return CodexAccountProbeResult {
                auth_state: "error".to_string(),
                verification_state: CodexVerificationState::Unverified,
                isolation_status: CodexIsolationStatus::Unverified,
                identity_source: CodexIdentitySource::None,
                credentials_store: CodexCredentialsStoreMode::Unknown,
                identity: None,
                bound_subject,
                bound_org,
                failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
                auth_generation,
                error_message: Some(redact_sensitive_text(&msg)),
                multi_account_supported: false,
                individual_logout_supported: false,
                status_checks_executed: checks_executed,
                stale_discarded: false,
            };
        }
        AppServerProbeOutcome::Unavailable(_) => {
            if req.isolated {
                checks_executed += 1;
                match verify_canary_isolation(
                    req.bin,
                    req.data_dir,
                    req.probe_env,
                    CodexCredentialsStoreMode::Unknown,
                    false,
                )
                .await
                {
                    CanaryIsolationVerdict::SharedStoreDetected => {
                        return CodexAccountProbeResult {
                            auth_state: "error".to_string(),
                            verification_state: CodexVerificationState::Unsupported,
                            isolation_status: CodexIsolationStatus::HostShared,
                            identity_source: CodexIdentitySource::None,
                            credentials_store: CodexCredentialsStoreMode::Unknown,
                            identity: None,
                            bound_subject,
                            bound_org,
                            failure_class: None,
                            auth_generation,
                            error_message: Some(
                                "다른 프로필과 OS 자격 증명 저장소를 공유하고 있어 Codex 다중 로그인을 열 수 없습니다"
                                    .to_string(),
                            ),
                            multi_account_supported: false,
                            individual_logout_supported: false,
                            status_checks_executed: checks_executed,
                            stale_discarded: false,
                        };
                    }
                    CanaryIsolationVerdict::KeychainLocked(_) => {
                        return CodexAccountProbeResult {
                            auth_state: "error".to_string(),
                            verification_state: CodexVerificationState::Unverified,
                            isolation_status: CodexIsolationStatus::Unverified,
                            identity_source: CodexIdentitySource::None,
                            credentials_store: CodexCredentialsStoreMode::Keyring,
                            identity: None,
                            bound_subject,
                            bound_org,
                            failure_class: Some(CodexAuthFailureClass::OsKeychainLocked),
                            auth_generation,
                            error_message: Some(
                                "OS 자격 증명 저장소가 잠겨 있어 프로필 격리를 확인하지 못했습니다"
                                    .to_string(),
                            ),
                            multi_account_supported: false,
                            individual_logout_supported: false,
                            status_checks_executed: checks_executed,
                            stale_discarded: false,
                        };
                    }
                    CanaryIsolationVerdict::CheckFailed(msg) => {
                        return CodexAccountProbeResult {
                            auth_state: "error".to_string(),
                            verification_state: CodexVerificationState::Unverified,
                            isolation_status: CodexIsolationStatus::Unverified,
                            identity_source: CodexIdentitySource::None,
                            credentials_store: CodexCredentialsStoreMode::Unknown,
                            identity: None,
                            bound_subject,
                            bound_org,
                            failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
                            auth_generation,
                            error_message: Some(redact_sensitive_text(&msg)),
                            multi_account_supported: false,
                            individual_logout_supported: false,
                            status_checks_executed: checks_executed,
                            stale_discarded: false,
                        };
                    }
                    CanaryIsolationVerdict::Isolated => {}
                }
            }
            return CodexAccountProbeResult {
                auth_state: "ready".to_string(),
                verification_state: CodexVerificationState::Unverified,
                isolation_status: if req.isolated {
                    CodexIsolationStatus::Unverified
                } else {
                    CodexIsolationStatus::HostShared
                },
                identity_source: CodexIdentitySource::None,
                credentials_store: CodexCredentialsStoreMode::Unknown,
                identity: None,
                bound_subject,
                bound_org,
                failure_class: None,
                auth_generation,
                error_message: None,
                multi_account_supported: false,
                individual_logout_supported: false,
                status_checks_executed: checks_executed,
                stale_discarded: false,
            };
        }
    };

    if req.isolated {
        if credentials_store == CodexCredentialsStoreMode::Ephemeral {
            return CodexAccountProbeResult {
                auth_state: "error".to_string(),
                verification_state: CodexVerificationState::Unsupported,
                isolation_status: CodexIsolationStatus::Unsupported,
                identity_source: CodexIdentitySource::None,
                credentials_store,
                identity,
                bound_subject,
                bound_org,
                failure_class: None,
                auth_generation,
                error_message: Some(
                    "임시(ephemeral) 자격 증명 저장소는 다중 로그인 프로필 격리를 지원하지 않습니다"
                        .to_string(),
                ),
                multi_account_supported: false,
                individual_logout_supported: false,
                status_checks_executed: checks_executed,
                stale_discarded: false,
            };
        }

        let Some(expected_dir) = req.profile_dir else {
            return CodexAccountProbeResult {
                auth_state: "error".to_string(),
                verification_state: CodexVerificationState::Unsupported,
                isolation_status: CodexIsolationStatus::Unsupported,
                identity_source: CodexIdentitySource::None,
                credentials_store,
                identity,
                bound_subject,
                bound_org,
                failure_class: None,
                auth_generation,
                error_message: Some("격리된 CODEX_HOME 경로가 누락되었습니다".to_string()),
                multi_account_supported: false,
                individual_logout_supported: false,
                status_checks_executed: checks_executed,
                stale_discarded: false,
            };
        };

        let Some(reported_dir) = reported_codex_home.as_deref() else {
            return CodexAccountProbeResult {
                auth_state: "error".to_string(),
                verification_state: CodexVerificationState::Unverified,
                isolation_status: CodexIsolationStatus::Unverified,
                identity_source: CodexIdentitySource::None,
                credentials_store,
                identity,
                bound_subject,
                bound_org,
                failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
                auth_generation,
                error_message: Some(
                    "Codex CLI가 적용된 CODEX_HOME 경로를 보고하지 않아 프로필 격리를 검증할 수 없습니다"
                        .to_string(),
                ),
                multi_account_supported: false,
                individual_logout_supported: false,
                status_checks_executed: checks_executed,
                stale_discarded: false,
            };
        };

        if !canonical_paths_match(expected_dir, reported_dir) {
            return CodexAccountProbeResult {
                auth_state: "error".to_string(),
                verification_state: CodexVerificationState::Unsupported,
                isolation_status: CodexIsolationStatus::HostShared,
                identity_source: CodexIdentitySource::None,
                credentials_store,
                identity,
                bound_subject,
                bound_org,
                failure_class: None,
                auth_generation,
                error_message: Some(
                    "Codex CLI가 지정된 CODEX_HOME 대신 공용 경로를 사용하여 다중 로그인을 차단했습니다"
                        .to_string(),
                ),
                multi_account_supported: false,
                individual_logout_supported: false,
                status_checks_executed: checks_executed,
                stale_discarded: false,
            };
        }

        checks_executed += 1;
        match verify_canary_isolation(
            req.bin,
            req.data_dir,
            req.probe_env,
            credentials_store,
            true,
        )
        .await
        {
            CanaryIsolationVerdict::SharedStoreDetected => {
                return CodexAccountProbeResult {
                    auth_state: "error".to_string(),
                    verification_state: CodexVerificationState::Unsupported,
                    isolation_status: CodexIsolationStatus::HostShared,
                    identity_source: CodexIdentitySource::None,
                    credentials_store,
                    identity,
                    bound_subject,
                    bound_org,
                    failure_class: None,
                    auth_generation,
                    error_message: Some(
                        "다른 프로필과 OS 자격 증명 저장소를 공유하고 있어 Codex 다중 로그인을 열 수 없습니다"
                            .to_string(),
                    ),
                    multi_account_supported: false,
                    individual_logout_supported: false,
                    status_checks_executed: checks_executed,
                    stale_discarded: false,
                };
            }
            CanaryIsolationVerdict::KeychainLocked(_) => {
                return CodexAccountProbeResult {
                    auth_state: "error".to_string(),
                    verification_state: CodexVerificationState::Unverified,
                    isolation_status: CodexIsolationStatus::Unverified,
                    identity_source: CodexIdentitySource::None,
                    credentials_store,
                    identity,
                    bound_subject,
                    bound_org,
                    failure_class: Some(CodexAuthFailureClass::OsKeychainLocked),
                    auth_generation,
                    error_message: Some(
                        "OS 자격 증명 저장소가 잠겨 있어 프로필 격리를 확인하지 못했습니다"
                            .to_string(),
                    ),
                    multi_account_supported: false,
                    individual_logout_supported: false,
                    status_checks_executed: checks_executed,
                    stale_discarded: false,
                };
            }
            CanaryIsolationVerdict::CheckFailed(msg) => {
                return CodexAccountProbeResult {
                    auth_state: "error".to_string(),
                    verification_state: CodexVerificationState::Unverified,
                    isolation_status: CodexIsolationStatus::Unverified,
                    identity_source: CodexIdentitySource::None,
                    credentials_store,
                    identity,
                    bound_subject,
                    bound_org,
                    failure_class: Some(CodexAuthFailureClass::AuthCheckDelayed),
                    auth_generation,
                    error_message: Some(redact_sensitive_text(&msg)),
                    multi_account_supported: false,
                    individual_logout_supported: false,
                    status_checks_executed: checks_executed,
                    stale_discarded: false,
                };
            }
            CanaryIsolationVerdict::Isolated => {}
        }
    }

    let isolation_status = if req.isolated {
        CodexIsolationStatus::IsolatedVerified
    } else {
        CodexIsolationStatus::HostShared
    };

    let Some(id) = identity else {
        if requires_openai_auth {
            return CodexAccountProbeResult {
                auth_state: "needs_login".to_string(),
                verification_state: CodexVerificationState::NeedsLogin,
                isolation_status,
                identity_source: CodexIdentitySource::None,
                credentials_store,
                identity: None,
                bound_subject,
                bound_org,
                failure_class: Some(CodexAuthFailureClass::CliAuthExpired),
                auth_generation,
                error_message: Some("Codex 로그인이 필요합니다".to_string()),
                multi_account_supported: false,
                individual_logout_supported: req.isolated,
                status_checks_executed: checks_executed,
                stale_discarded: false,
            };
        }
        return CodexAccountProbeResult {
            auth_state: "ready".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status,
            identity_source: CodexIdentitySource::None,
            credentials_store,
            identity: None,
            bound_subject,
            bound_org,
            failure_class: None,
            auth_generation,
            error_message: None,
            multi_account_supported: false,
            individual_logout_supported: req.isolated,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    };

    if id.is_api_key() {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status,
            identity_source: CodexIdentitySource::CliStatus,
            credentials_store,
            identity: Some(id),
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::AccountOrgMismatch),
            auth_generation,
            error_message: Some(
                "구독 프로필에 API 키 인증이 감지되었습니다. 공식 ChatGPT 로그인을 사용하세요"
                    .to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: req.isolated,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    if !id.has_non_secret_identity() {
        return CodexAccountProbeResult {
            auth_state: "ready".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status,
            identity_source: CodexIdentitySource::None,
            credentials_store,
            identity: Some(id),
            bound_subject,
            bound_org,
            failure_class: None,
            auth_generation,
            error_message: Some(
                "공식 CLI가 계정·조직 식별 정보를 제공하지 않아 단일 로그인만 유지합니다"
                    .to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: req.isolated,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    if let Some(bound) = previous_bound
        && !id.matches_bound(bound)
    {
        return CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status,
            identity_source: CodexIdentitySource::CliStatus,
            credentials_store,
            identity: Some(id),
            bound_subject,
            bound_org,
            failure_class: Some(CodexAuthFailureClass::AccountOrgMismatch),
            auth_generation,
            error_message: Some(
                "이 프로필의 Codex 계정 또는 조직이 기존 연결과 달라졌습니다. 계정을 다시 확인하세요"
                    .to_string(),
            ),
            multi_account_supported: false,
            individual_logout_supported: req.isolated,
            status_checks_executed: checks_executed,
            stale_discarded: false,
        };
    }

    let next_bound_subject = id.subject();
    let next_bound_org = id.org();
    let multi = isolation_status == CodexIsolationStatus::IsolatedVerified;
    CodexAccountProbeResult {
        auth_state: "ready".to_string(),
        verification_state: CodexVerificationState::Verified,
        isolation_status,
        identity_source: CodexIdentitySource::CliStatus,
        credentials_store,
        identity: Some(id),
        bound_subject: next_bound_subject,
        bound_org: next_bound_org,
        failure_class: None,
        auth_generation,
        error_message: None,
        multi_account_supported: multi,
        individual_logout_supported: multi,
        status_checks_executed: checks_executed,
        stale_discarded: false,
    }
}

pub struct CodexRouteProbeOutcome {
    pub snapshot: AccountProbeSnapshot,
    pub should_persist: bool,
}

pub struct CodexRouteProbeInput<'a> {
    pub bin: &'a Path,
    pub data_dir: &'a Path,
    pub account: &'a Value,
    pub profile_dir: Option<&'a Path>,
    pub probe_env: &'a SetupProbeEnv,
    pub previous_snapshot: Option<&'a AccountProbeSnapshot>,
    pub quota_status: Option<&'a str>,
    pub refresh_token: bool,
}

pub async fn probe_codex_account_for_route(
    input: CodexRouteProbeInput<'_>,
) -> CodexRouteProbeOutcome {
    let CodexRouteProbeInput {
        bin,
        data_dir,
        account,
        profile_dir,
        probe_env,
        previous_snapshot,
        quota_status,
        refresh_token,
    } = input;
    let account_id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("default:codex");
    let isolated = account.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
    let coordinator = global_codex_coordinator();
    if let Some(prev) = previous_snapshot {
        coordinator.seed_bound_identity_from_snapshot(data_dir, account_id, prev);
    }
    let prev_bound = previous_snapshot
        .and_then(CodexBoundIdentity::from_snapshot)
        .or_else(|| coordinator.bound_identity(data_dir, account_id));
    let req = CodexProbeRequest {
        bin,
        data_dir,
        account_id,
        isolated,
        profile_dir,
        probe_env,
        previous_bound: prev_bound.clone(),
    };

    if !refresh_token
        && let Some(ref bound) = prev_bound
        && matches!(
            previous_snapshot.and_then(|s| s.verification_state.as_deref()),
            Some("needs_login")
        )
    {
        match coordinator.verify_reauth_recovery(&req, bound).await {
            CodexReauthRecoveryOutcome::Recovered {
                auth_generation,
                identity,
                isolation_status,
                ..
            } => {
                let sub = identity.subject();
                let org = identity.org();
                return CodexRouteProbeOutcome {
                    snapshot: AccountProbeSnapshot {
                        auth_state: "ready".to_string(),
                        account_email: identity.email,
                        login_expires_at: None,
                        last_checked_at: now_iso(),
                        error_message: None,
                        quota_status: quota_status.map(ToString::to_string),
                        verification_state: Some(
                            CodexVerificationState::Verified.as_str().to_string(),
                        ),
                        isolation_status: Some(isolation_status.as_str().to_string()),
                        identity_source: Some(CodexIdentitySource::CliStatus.as_str().to_string()),
                        identity_subject: sub.clone(),
                        identity_org: org.clone(),
                        bound_subject: sub,
                        bound_org: org,
                        auth_generation: Some(auth_generation),
                        failure_class: None,
                        recheck_attempt: None,
                        next_retry_at: None,
                    },
                    should_persist: true,
                };
            }
            CodexReauthRecoveryOutcome::IdentityMismatch {
                observed_subject,
                observed_org,
                ..
            } => {
                return CodexRouteProbeOutcome {
                    snapshot: AccountProbeSnapshot {
                        auth_state: "error".to_string(),
                        account_email: None,
                        login_expires_at: None,
                        last_checked_at: now_iso(),
                        error_message: Some(
                            "재인증한 Codex 계정 또는 조직이 기존 연결과 달라 복구를 차단했습니다"
                                .to_string(),
                        ),
                        quota_status: None,
                        verification_state: Some(
                            CodexVerificationState::Unverified.as_str().to_string(),
                        ),
                        isolation_status: previous_snapshot
                            .and_then(|p| p.isolation_status.clone()),
                        identity_source: Some(CodexIdentitySource::CliStatus.as_str().to_string()),
                        identity_subject: observed_subject,
                        identity_org: observed_org,
                        bound_subject: bound.subject.clone(),
                        bound_org: bound.org.clone(),
                        auth_generation: Some(coordinator.current_generation(data_dir, account_id)),
                        failure_class: Some(
                            CodexAuthFailureClass::AccountOrgMismatch
                                .as_str()
                                .to_string(),
                        ),
                        recheck_attempt: None,
                        next_retry_at: None,
                    },
                    should_persist: true,
                };
            }
            CodexReauthRecoveryOutcome::StillNeedsLogin => {
                return CodexRouteProbeOutcome {
                    snapshot: AccountProbeSnapshot {
                        auth_state: "needs_login".to_string(),
                        account_email: previous_snapshot.and_then(|p| p.account_email.clone()),
                        login_expires_at: None,
                        last_checked_at: now_iso(),
                        error_message: Some("Codex 로그인이 필요합니다".to_string()),
                        quota_status: None,
                        verification_state: Some(
                            CodexVerificationState::NeedsLogin.as_str().to_string(),
                        ),
                        isolation_status: previous_snapshot
                            .and_then(|p| p.isolation_status.clone()),
                        identity_source: Some(CodexIdentitySource::None.as_str().to_string()),
                        identity_subject: None,
                        identity_org: None,
                        bound_subject: bound.subject.clone(),
                        bound_org: bound.org.clone(),
                        auth_generation: Some(coordinator.current_generation(data_dir, account_id)),
                        failure_class: Some(
                            CodexAuthFailureClass::CliAuthExpired.as_str().to_string(),
                        ),
                        recheck_attempt: None,
                        next_retry_at: None,
                    },
                    should_persist: true,
                };
            }
            CodexReauthRecoveryOutcome::CheckFailed {
                failure_class,
                message,
            } => {
                return CodexRouteProbeOutcome {
                    snapshot: AccountProbeSnapshot {
                        auth_state: "error".to_string(),
                        account_email: previous_snapshot.and_then(|p| p.account_email.clone()),
                        login_expires_at: None,
                        last_checked_at: now_iso(),
                        error_message: Some(message),
                        quota_status: None,
                        verification_state: Some(
                            CodexVerificationState::Unverified.as_str().to_string(),
                        ),
                        isolation_status: previous_snapshot
                            .and_then(|p| p.isolation_status.clone()),
                        identity_source: Some(CodexIdentitySource::None.as_str().to_string()),
                        identity_subject: None,
                        identity_org: None,
                        bound_subject: bound.subject.clone(),
                        bound_org: bound.org.clone(),
                        auth_generation: Some(coordinator.current_generation(data_dir, account_id)),
                        failure_class: Some(failure_class.as_str().to_string()),
                        recheck_attempt: None,
                        next_retry_at: None,
                    },
                    should_persist: true,
                };
            }
        }
    }

    let result = if refresh_token {
        coordinator.refresh_account_token(&req).await
    } else {
        coordinator.probe_account(&req).await
    };
    if result.stale_discarded {
        let latest = read_probes_map(data_dir)
            .remove(account_id)
            .unwrap_or_else(|| result.to_probe_snapshot(None));
        return CodexRouteProbeOutcome {
            snapshot: latest,
            should_persist: false,
        };
    }
    let effective_quota = if result.auth_state == "ready" {
        quota_status
    } else {
        None
    };
    CodexRouteProbeOutcome {
        snapshot: result.to_probe_snapshot(effective_quota),
        should_persist: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestTempDir(PathBuf);

    impl TestTempDir {
        pub fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("af-codex-auth-unit-{tag}-{}", new_uuid()));
            fs::create_dir_all(&dir).expect("mkdir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_script(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir");
        }
        fs::write(path, content).expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    #[test]
    fn parses_non_secret_codex_identity_and_detects_mismatch_strictly() {
        let payload = json!({
            "requiresOpenaiAuth": true,
            "userId": "user-123",
            "workspaceRouting": {
                "chatgptAccountId": "org-alpha",
                "backendOrigin": "https://chatgpt.com",
                "accountRoutingOverride": "NO_CONSTRAINT"
            },
            "account": {
                "type": "chatgpt",
                "email": "Owner@Example.com",
                "planType": "pro",
                "workspaceName": "Alpha Team"
            }
        });
        let (identity, req_auth) = parse_codex_account_read_result(&payload);
        assert!(req_auth);
        let id = identity.expect("identity");
        assert!(id.has_non_secret_identity());
        assert_eq!(id.subject().as_deref(), Some("user-123"));
        assert_eq!(id.org().as_deref(), Some("org-alpha"));

        let same_bound = CodexBoundIdentity {
            subject: Some("user-123".to_string()),
            email: Some("Owner@Example.com".to_string()),
            org: Some("org-alpha".to_string()),
            auth_generation: 1,
        };
        assert!(id.matches_bound(&same_bound));

        let wrong_user = CodexBoundIdentity {
            subject: Some("user-999".to_string()),
            email: Some("other@example.com".to_string()),
            org: Some("org-alpha".to_string()),
            auth_generation: 1,
        };
        assert!(!id.matches_bound(&wrong_user));

        let wrong_org = CodexBoundIdentity {
            subject: Some("user-123".to_string()),
            email: Some("Owner@Example.com".to_string()),
            org: Some("org-beta".to_string()),
            auth_generation: 1,
        };
        assert!(!id.matches_bound(&wrong_org));

        let missing_org_id = CodexAccountIdentity {
            workspace_id: None,
            workspace_name: None,
            ..id.clone()
        };
        assert!(!missing_org_id.matches_bound(&same_bound));

        let empty_bound = CodexBoundIdentity {
            subject: None,
            email: None,
            org: None,
            auth_generation: 1,
        };
        assert!(!id.matches_bound(&empty_bound));
    }

    #[test]
    fn runtime_auth_error_classifier_distinguishes_stale_transient_keychain_and_expiry() {
        assert_eq!(
            classify_codex_runtime_auth_error("Not logged in", 1, 2),
            CodexRuntimeAuthDecision::IgnoreStaleGeneration
        );
        assert_eq!(
            classify_codex_runtime_auth_error(
                "macOS keychain is locked (errSecInteractionNotAllowed)",
                2,
                2
            ),
            CodexRuntimeAuthDecision::TransientPreserveLogin(
                CodexAuthFailureClass::OsKeychainLocked
            )
        );
        assert_eq!(
            classify_codex_runtime_auth_error("connection reset by peer while refreshing", 2, 2),
            CodexRuntimeAuthDecision::TransientPreserveLogin(CodexAuthFailureClass::NetworkError)
        );
        assert_eq!(
            classify_codex_runtime_auth_error("429 Too Many Requests: rate limit exceeded", 2, 2),
            CodexRuntimeAuthDecision::NotAuthExpiry(
                CodexAuthFailureClass::SubscriptionLimitExhausted
            )
        );
        assert_eq!(
            classify_codex_runtime_auth_error(
                "unsupported_model: o99 not available on your plan",
                2,
                2
            ),
            CodexRuntimeAuthDecision::NotAuthExpiry(CodexAuthFailureClass::ModelRestricted)
        );
        assert_eq!(
            classify_codex_runtime_auth_error("403 Forbidden: workspace permission denied", 2, 2),
            CodexRuntimeAuthDecision::NotAuthExpiry(
                CodexAuthFailureClass::WorkspacePermissionDenied
            )
        );
        assert_eq!(
            classify_codex_runtime_auth_error("HTTP 401 Unauthorized", 2, 2),
            CodexRuntimeAuthDecision::RequiresReauth
        );
        assert_eq!(
            classify_codex_runtime_auth_error(
                "invalid_grant: token_revoked, please re-authenticate",
                2,
                2
            ),
            CodexRuntimeAuthDecision::RequiresReauth
        );
        assert_eq!(
            classify_codex_runtime_auth_error("EACCES: permission denied opening /tmp/foo", 2, 2),
            CodexRuntimeAuthDecision::TransientPreserveLogin(
                CodexAuthFailureClass::AuthCheckDelayed
            )
        );
    }

    #[test]
    fn formats_isolated_login_command_with_escaped_codex_home() {
        let p = Path::new("/tmp/data/profiles/acc'1");
        assert_eq!(
            format_codex_isolated_login_command(p, "codex login"),
            "CODEX_HOME='/tmp/data/profiles/acc'\\''1' codex login"
        );
    }

    #[tokio::test]
    async fn detects_shared_os_keychain_only_when_canary_inherits_store_mode() {
        let root = TestTempDir::new("shared-keychain");
        let data_dir = root.path().join("data");
        let bin_dir = root.path().join("bin");
        let home_dir = root.path().join("home");
        let profile_a = data_dir.join("profiles/acc-a");
        fs::create_dir_all(&profile_a).expect("mkdir a");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        fs::write(
            profile_a.join("config.toml"),
            "cli_auth_credentials_store = \"keyring\"\n",
        )
        .expect("write profile config");
        let bin = bin_dir.join("codex");
        write_script(
            &bin,
            r#"#!/bin/sh
set -eu
STORE="file"
if [ -f "$CODEX_HOME/config.toml" ]; then
  case "$(/bin/cat "$CODEX_HOME/config.toml")" in
    *keyring*) STORE="keyring" ;;
    *auto*) STORE="auto" ;;
  esac
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  if [ "$STORE" = "keyring" ]; then
    echo "Logged in using ChatGPT"
    exit 0
  fi
  echo "Not logged in"
  exit 1
fi
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":1,"result":{"codexHome":"%s"}}\n' "$CODEX_HOME"
        ;;
      *'"method":"config/read"'*)
        printf '{"jsonrpc":"2.0","id":2,"result":{"config":{"cli_auth_credentials_store":"%s"}}}\n' "$STORE"
        ;;
      *'"method":"account/read"'*)
        if [ "$STORE" = "keyring" ]; then
          echo '{"jsonrpc":"2.0","id":3,"result":{"requiresOpenaiAuth":true,"userId":"shared-user","account":{"type":"chatgpt","email":"shared@example.com","planType":"pro"}}}'
        else
          echo '{"jsonrpc":"2.0","id":3,"result":{"requiresOpenaiAuth":true,"account":null}}'
        fi
        break
        ;;
    esac
  done
  exit 0
fi
exit 1
"#,
        );
        let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(5));
        let coord = CodexAccountCoordinator::default();
        let req = CodexProbeRequest {
            bin: &bin,
            data_dir: &data_dir,
            account_id: "acc-a",
            isolated: true,
            profile_dir: Some(&profile_a),
            probe_env: &probe_env,
            previous_bound: None,
        };
        let res = coord.probe_account(&req).await;
        assert_eq!(res.isolation_status, CodexIsolationStatus::HostShared);
        assert_eq!(res.verification_state, CodexVerificationState::Unsupported);
        assert!(!res.multi_account_supported);
        assert!(!res.individual_logout_supported);

        let logout_err = coord
            .logout_account(&req)
            .await
            .expect_err("shared store must block logout");
        assert!(matches!(logout_err, CodexLogoutError::Unsupported(_)));
    }

    #[tokio::test]
    async fn fails_closed_when_isolated_cli_omits_codex_home() {
        let root = TestTempDir::new("missing-codex-home");
        let data_dir = root.path().join("data");
        let bin_dir = root.path().join("bin");
        let home_dir = root.path().join("home");
        let profile_a = data_dir.join("profiles/acc-a");
        fs::create_dir_all(&profile_a).expect("mkdir a");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let bin = bin_dir.join("codex");
        write_script(
            &bin,
            &format!(
                r#"#!/bin/sh
set -eu
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  if [ "$CODEX_HOME" = "{profile}" ]; then
    echo "Logged in using ChatGPT"
    exit 0
  fi
  echo "Not logged in"
  exit 1
fi
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        echo '{{"jsonrpc":"2.0","id":1,"result":{{"userAgent":"old-codex"}}}}'
        ;;
      *'"method":"config/read"'*)
        echo '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{"cli_auth_credentials_store":"file"}}}}}}'
        ;;
      *'"method":"account/read"'*)
        echo '{{"jsonrpc":"2.0","id":3,"result":{{"requiresOpenaiAuth":true,"userId":"u-a","account":{{"type":"chatgpt","email":"a@example.com","planType":"pro"}}}}}}'
        break
        ;;
    esac
  done
  exit 0
fi
exit 1
"#,
                profile = profile_a.display()
            ),
        );
        let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(5));
        let coord = CodexAccountCoordinator::default();
        let req = CodexProbeRequest {
            bin: &bin,
            data_dir: &data_dir,
            account_id: "acc-a",
            isolated: true,
            profile_dir: Some(&profile_a),
            probe_env: &probe_env,
            previous_bound: None,
        };
        let res = coord.probe_account(&req).await;
        assert_eq!(res.isolation_status, CodexIsolationStatus::Unverified);
        assert_eq!(res.verification_state, CodexVerificationState::Unverified);
        assert!(!res.multi_account_supported);
        assert!(!res.individual_logout_supported);
        assert!(matches!(
            coord.logout_account(&req).await,
            Err(CodexLogoutError::Unsupported(_))
        ));
    }

    #[tokio::test]
    async fn coalesces_concurrent_probes_and_refreshes_and_discards_stale_generation() {
        let root = TestTempDir::new("coalesce-gen");
        let data_dir = root.path().join("data");
        let bin_dir = root.path().join("bin");
        let home_dir = root.path().join("home");
        let profile_a = data_dir.join("profiles/acc-a");
        fs::create_dir_all(&profile_a).expect("mkdir a");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let counter_file = root.path().join("status-hits.log");
        let refresh_counter = root.path().join("refresh-hits.log");
        let gate_file = root.path().join("release-gate");
        let bin = bin_dir.join("codex");
        write_script(
            &bin,
            &format!(
                r#"#!/bin/sh
set -eu
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  if [ "$CODEX_HOME" = "{profile}" ]; then
    echo hit >> "{counter}"
    i=0
    while [ ! -f "{gate}" ] && [ "$i" -lt 100 ]; do
      /bin/sleep 0.02
      i=$((i + 1))
    done
    if [ -f "{profile}/stale_fail" ]; then
      echo "Not logged in"
      exit 1
    fi
    echo "Logged in using ChatGPT"
    exit 0
  fi
  echo "Not logged in"
  exit 1
fi
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":1,"result":{{"codexHome":"%s"}}}}\n' "$CODEX_HOME"
        ;;
      *'"method":"config/read"'*)
        echo '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{"cli_auth_credentials_store":"file"}}}}}}'
        ;;
      *'"method":"account/read"'*)
        case "$line" in
          *'"refreshToken":true'*)
            echo refresh >> "{refresh_counter}"
            ;;
        esac
        if [ "$CODEX_HOME" = "{profile}" ]; then
          echo '{{"jsonrpc":"2.0","id":3,"result":{{"requiresOpenaiAuth":true,"userId":"u-a","workspaceRouting":{{"chatgptAccountId":"org-a"}},"account":{{"type":"chatgpt","email":"a@example.com","planType":"pro"}}}}}}'
        else
          echo '{{"jsonrpc":"2.0","id":3,"result":{{"requiresOpenaiAuth":true,"account":null}}}}'
        fi
        break
        ;;
    esac
  done
  exit 0
fi
exit 1
"#,
                profile = profile_a.display(),
                counter = counter_file.display(),
                gate = gate_file.display(),
                refresh_counter = refresh_counter.display(),
            ),
        );

        let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(5));
        let coord = Arc::new(CodexAccountCoordinator::default());

        let c1 = Arc::clone(&coord);
        let c2 = Arc::clone(&coord);
        let bin1 = bin.clone();
        let bin2 = bin.clone();
        let d1 = data_dir.clone();
        let d2 = data_dir.clone();
        let p1 = profile_a.clone();
        let p2 = profile_a.clone();
        let e1 = probe_env.clone();
        let e2 = probe_env.clone();

        let t1 = tokio::spawn(async move {
            let req = CodexProbeRequest {
                bin: &bin1,
                data_dir: &d1,
                account_id: "acc-a",
                isolated: true,
                profile_dir: Some(&p1),
                probe_env: &e1,
                previous_bound: None,
            };
            c1.probe_account(&req).await
        });
        let t2 = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let req = CodexProbeRequest {
                bin: &bin2,
                data_dir: &d2,
                account_id: "acc-a",
                isolated: true,
                profile_dir: Some(&p2),
                probe_env: &e2,
                previous_bound: None,
            };
            c2.probe_account(&req).await
        });

        tokio::time::sleep(Duration::from_millis(120)).await;
        fs::write(&gate_file, "go").expect("release gate");
        let (r1, r2) = tokio::join!(t1, t2);
        let r1 = r1.expect("join1");
        let r2 = r2.expect("join2");
        assert_eq!(r1.verification_state, CodexVerificationState::Verified);
        assert_eq!(r2.verification_state, CodexVerificationState::Verified);
        let status_hits = fs::read_to_string(&counter_file)
            .expect("hits")
            .lines()
            .count();
        assert_eq!(
            status_hits, 1,
            "concurrent probes must coalesce into 1 CLI call"
        );
        assert_eq!(r1.status_checks_executed + r2.status_checks_executed, 2);

        let _ = fs::remove_file(&gate_file);
        let rc1 = Arc::clone(&coord);
        let rc2 = Arc::clone(&coord);
        let bin3 = bin.clone();
        let bin4 = bin.clone();
        let d3 = data_dir.clone();
        let d4 = data_dir.clone();
        let p3 = profile_a.clone();
        let p4 = profile_a.clone();
        let e3 = probe_env.clone();
        let e4 = probe_env.clone();
        let rt1 = tokio::spawn(async move {
            let req = CodexProbeRequest {
                bin: &bin3,
                data_dir: &d3,
                account_id: "acc-a",
                isolated: true,
                profile_dir: Some(&p3),
                probe_env: &e3,
                previous_bound: None,
            };
            rc1.refresh_account_token(&req).await
        });
        let rt2 = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let req = CodexProbeRequest {
                bin: &bin4,
                data_dir: &d4,
                account_id: "acc-a",
                isolated: true,
                profile_dir: Some(&p4),
                probe_env: &e4,
                previous_bound: None,
            };
            rc2.refresh_account_token(&req).await
        });
        tokio::time::sleep(Duration::from_millis(120)).await;
        fs::write(&gate_file, "go").expect("release gate 2");
        let (rr1, rr2) = tokio::join!(rt1, rt2);
        let rr1 = rr1.expect("rjoin1");
        let rr2 = rr2.expect("rjoin2");
        assert_eq!(rr1.verification_state, CodexVerificationState::Verified);
        assert_eq!(rr2.verification_state, CodexVerificationState::Verified);
        let refresh_hits = fs::read_to_string(&refresh_counter)
            .expect("refresh hits")
            .lines()
            .count();
        assert_eq!(
            refresh_hits, 1,
            "concurrent refreshes must coalesce into 1 refresh RPC"
        );

        let _ = fs::remove_file(&gate_file);
        fs::write(profile_a.join("stale_fail"), "1").expect("mark stale fail");
        let cs = Arc::clone(&coord);
        let bins = bin.clone();
        let ds = data_dir.clone();
        let ps = profile_a.clone();
        let es = probe_env.clone();
        let stale_probe = tokio::spawn(async move {
            let req = CodexProbeRequest {
                bin: &bins,
                data_dir: &ds,
                account_id: "acc-a",
                isolated: true,
                profile_dir: Some(&ps),
                probe_env: &es,
                previous_bound: None,
            };
            cs.probe_account(&req).await
        });
        tokio::time::sleep(Duration::from_millis(80)).await;
        let newer_gen = coord.set_verified_state_for_generation(
            &data_dir,
            "acc-a",
            CodexAccountIdentity {
                account_type: "chatgpt".to_string(),
                email: Some("a@example.com".to_string()),
                user_id: Some("u-a".to_string()),
                workspace_id: Some("org-a".to_string()),
                workspace_name: None,
                plan_type: Some("pro".to_string()),
            },
            CodexIsolationStatus::IsolatedVerified,
            CodexCredentialsStoreMode::File,
        );
        fs::write(&gate_file, "go").expect("release stale gate");
        let late_result = stale_probe.await.expect("join stale");
        assert!(late_result.stale_discarded);
        assert_eq!(
            late_result.verification_state,
            CodexVerificationState::Verified
        );
        assert_eq!(late_result.auth_generation, newer_gen);
    }

    #[tokio::test]
    async fn preflight_blocks_while_logout_holds_lock_and_guard_rejects_wrong_account() {
        let root = TestTempDir::new("logout-lock-preflight");
        let data_dir = root.path().join("data");
        let bin_dir = root.path().join("bin");
        let home_dir = root.path().join("home");
        let profile_a = data_dir.join("profiles/acc-a");
        fs::create_dir_all(&profile_a).expect("mkdir a");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let bin = bin_dir.join("codex");
        write_script(&bin, "#!/bin/sh\nexit 1\n");
        let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(3));

        let coord = global_codex_coordinator();
        let logout_guard_a = coord.lock_account_for_logout(&data_dir, "acc-a").await;
        let blocked = preflight_codex_turn_account(&data_dir, Some("acc-a"))
            .await
            .expect_err("turn preflight must fail while logout lock is held");
        assert_eq!(blocked.0, "account_logout_in_progress");

        let other_ok = preflight_codex_turn_account(&data_dir, Some("acc-b"))
            .await
            .expect("other account preflight must remain unblocked");
        assert!(other_ok.started_generation >= 1);

        let wrong_guard_b = coord.lock_account_for_logout(&data_dir, "acc-b").await;
        let req_a = CodexProbeRequest {
            bin: &bin,
            data_dir: &data_dir,
            account_id: "acc-a",
            isolated: true,
            profile_dir: Some(&profile_a),
            probe_env: &probe_env,
            previous_bound: None,
        };
        let wrong_err = coord
            .logout_account_with_lock(&req_a, &wrong_guard_b)
            .await
            .expect_err("mismatched slot guard must be rejected");
        assert!(matches!(wrong_err, CodexLogoutError::Failed(_)));

        drop(wrong_guard_b);
        drop(logout_guard_a);

        let after_drop = preflight_codex_turn_account(&data_dir, Some("acc-a"))
            .await
            .expect("preflight succeeds after logout guard drops");
        assert!(after_drop.started_generation >= 1);
    }

    #[tokio::test]
    async fn logout_fails_closed_when_post_logout_status_verify_fails_or_keychain_locked() {
        let root = TestTempDir::new("logout-verify-fail-closed");
        let data_dir = root.path().join("data");
        let bin_dir = root.path().join("bin");
        let home_dir = root.path().join("home");
        let profile_a = data_dir.join("profiles/acc-a");
        fs::create_dir_all(&profile_a).expect("mkdir a");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let bin = bin_dir.join("codex");
        write_script(
            &bin,
            &format!(
                r#"#!/bin/sh
set -eu
if [ "$1" = "logout" ]; then
  echo "logged_out" > "$CODEX_HOME/logout_called"
  exit 0
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  if [ -f "$CODEX_HOME/logout_called" ]; then
    if [ -f "{profile}/verify_timeout" ]; then
      /bin/sleep 3
    fi
    echo "macOS keychain is locked (errSecInteractionNotAllowed)" >&2
    exit 1
  fi
  if [ "$CODEX_HOME" = "{profile}" ]; then
    echo "Logged in using ChatGPT"
    exit 0
  fi
  echo "Not logged in"
  exit 1
fi
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":1,"result":{{"codexHome":"%s"}}}}\n' "$CODEX_HOME"
        ;;
      *'"method":"config/read"'*)
        echo '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{"cli_auth_credentials_store":"file"}}}}}}'
        ;;
      *'"method":"account/read"'*)
        if [ "$CODEX_HOME" = "{profile}" ]; then
          echo '{{"jsonrpc":"2.0","id":3,"result":{{"requiresOpenaiAuth":true,"userId":"u-a","account":{{"type":"chatgpt","email":"a@example.com","planType":"pro"}}}}}}'
        else
          echo '{{"jsonrpc":"2.0","id":3,"result":{{"requiresOpenaiAuth":true,"account":null}}}}'
        fi
        break
        ;;
    esac
  done
  exit 0
fi
exit 1
"#,
                profile = profile_a.display()
            ),
        );
        let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(1));
        let coord = CodexAccountCoordinator::default();
        let req = CodexProbeRequest {
            bin: &bin,
            data_dir: &data_dir,
            account_id: "acc-a",
            isolated: true,
            profile_dir: Some(&profile_a),
            probe_env: &probe_env,
            previous_bound: None,
        };
        let initial = coord.probe_account(&req).await;
        assert_eq!(initial.verification_state, CodexVerificationState::Verified);
        assert!(coord.bound_identity(&data_dir, "acc-a").is_some());

        let locked_err = coord
            .logout_account(&req)
            .await
            .expect_err("keychain-locked post-logout status must fail closed");
        assert!(matches!(locked_err, CodexLogoutError::Failed(_)));
        assert!(
            coord.bound_identity(&data_dir, "acc-a").is_some(),
            "bound identity must not be cleared when post-logout verify fails"
        );

        let _ = fs::remove_file(profile_a.join("logout_called"));
        fs::write(profile_a.join("verify_timeout"), "1").expect("mark timeout");
        let timeout_err = coord
            .logout_account(&req)
            .await
            .expect_err("timed-out post-logout status must fail closed");
        assert!(matches!(timeout_err, CodexLogoutError::Failed(_)));
        assert!(coord.bound_identity(&data_dir, "acc-a").is_some());
    }

    #[tokio::test]
    async fn unknown_credentials_store_normalizes_canary_to_auto_and_detects_shared_store() {
        let root = TestTempDir::new("unknown-store-canary-auto");
        let data_dir = root.path().join("data");
        let bin_dir = root.path().join("bin");
        let home_dir = root.path().join("home");
        let profile_a = data_dir.join("profiles/acc-a");
        fs::create_dir_all(&profile_a).expect("mkdir a");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let bin = bin_dir.join("codex");
        write_script(
            &bin,
            &format!(
                r#"#!/bin/sh
set -eu
STORE="unknown"
if [ -f "$CODEX_HOME/config.toml" ]; then
  case "$(/bin/cat "$CODEX_HOME/config.toml")" in
    *'cli_auth_credentials_store = "auto"'*) STORE="auto" ;;
  esac
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  if [ "$CODEX_HOME" = "{profile}" ]; then
    echo "Logged in using ChatGPT"
    exit 0
  fi
  echo "Not logged in"
  exit 1
fi
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":1,"result":{{"codexHome":"%s"}}}}\n' "$CODEX_HOME"
        ;;
      *'"method":"config/read"'*)
        echo '{{"jsonrpc":"2.0","id":2,"result":{{"config":{{}}}}}}'
        ;;
      *'"method":"account/read"'*)
        if [ "$CODEX_HOME" = "{profile}" ] || [ "$STORE" = "auto" ]; then
          echo '{{"jsonrpc":"2.0","id":3,"result":{{"requiresOpenaiAuth":true,"userId":"shared-u","account":{{"type":"chatgpt","email":"shared@example.com","planType":"pro"}}}}}}'
        else
          echo '{{"jsonrpc":"2.0","id":3,"result":{{"requiresOpenaiAuth":true,"account":null}}}}'
        fi
        break
        ;;
    esac
  done
  exit 0
fi
exit 1
"#,
                profile = profile_a.display()
            ),
        );
        let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(5));
        let coord = CodexAccountCoordinator::default();
        let req = CodexProbeRequest {
            bin: &bin,
            data_dir: &data_dir,
            account_id: "acc-a",
            isolated: true,
            profile_dir: Some(&profile_a),
            probe_env: &probe_env,
            previous_bound: None,
        };
        let res = coord.probe_account(&req).await;
        assert_eq!(res.credentials_store, CodexCredentialsStoreMode::Unknown);
        assert_eq!(res.isolation_status, CodexIsolationStatus::HostShared);
        assert_eq!(res.verification_state, CodexVerificationState::Unsupported);
    }

    #[test]
    fn to_probe_snapshot_never_poisons_bound_identity_from_mismatch_or_unverified_probes() {
        let wrong_account = CodexAccountIdentity {
            account_type: "chatgpt".to_string(),
            email: Some("b@example.com".to_string()),
            user_id: Some("u-b".to_string()),
            workspace_id: Some("org-b".to_string()),
            workspace_name: None,
            plan_type: Some("pro".to_string()),
        };

        let mismatch_result = CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unverified,
            isolation_status: CodexIsolationStatus::IsolatedVerified,
            identity_source: CodexIdentitySource::CliStatus,
            credentials_store: CodexCredentialsStoreMode::File,
            identity: Some(wrong_account.clone()),
            bound_subject: Some("u-a".to_string()),
            bound_org: None,
            failure_class: Some(CodexAuthFailureClass::AccountOrgMismatch),
            auth_generation: 2,
            error_message: Some("mismatch".to_string()),
            multi_account_supported: false,
            individual_logout_supported: true,
            status_checks_executed: 1,
            stale_discarded: false,
        };
        let mismatch_snap = mismatch_result.to_probe_snapshot(None);
        assert_eq!(mismatch_snap.bound_subject.as_deref(), Some("u-a"));
        assert_eq!(
            mismatch_snap.bound_org, None,
            "mismatched observed org must not poison previously unbound org"
        );
        assert_eq!(mismatch_snap.identity_subject.as_deref(), Some("u-b"));
        assert_eq!(mismatch_snap.identity_org.as_deref(), Some("org-b"));
        let reloaded_mismatch =
            CodexBoundIdentity::from_snapshot(&mismatch_snap).expect("bound subject preserved");
        assert_eq!(reloaded_mismatch.subject.as_deref(), Some("u-a"));
        assert_eq!(
            reloaded_mismatch.org, None,
            "reloading mismatch snapshot must not poison bound org from identity_org"
        );
        assert_eq!(reloaded_mismatch.email, None);
        let original_a = CodexAccountIdentity {
            account_type: "chatgpt".to_string(),
            email: Some("a@example.com".to_string()),
            user_id: Some("u-a".to_string()),
            workspace_id: None,
            workspace_name: None,
            plan_type: Some("pro".to_string()),
        };
        assert!(
            original_a.matches_bound(&reloaded_mismatch),
            "original account A without org must still match after mismatch snapshot reload"
        );

        let unsupported_first_probe = CodexAccountProbeResult {
            auth_state: "error".to_string(),
            verification_state: CodexVerificationState::Unsupported,
            isolation_status: CodexIsolationStatus::HostShared,
            identity_source: CodexIdentitySource::None,
            credentials_store: CodexCredentialsStoreMode::Keyring,
            identity: Some(wrong_account),
            bound_subject: None,
            bound_org: None,
            failure_class: None,
            auth_generation: 1,
            error_message: Some("shared keychain".to_string()),
            multi_account_supported: false,
            individual_logout_supported: false,
            status_checks_executed: 1,
            stale_discarded: false,
        };
        let unsupported_snap = unsupported_first_probe.to_probe_snapshot(None);
        assert_eq!(
            unsupported_snap.bound_subject, None,
            "unverified or unsupported first probe must not bind subject"
        );
        assert_eq!(
            unsupported_snap.bound_org, None,
            "unverified or unsupported first probe must not bind org"
        );
        assert_eq!(
            CodexBoundIdentity::from_snapshot(&unsupported_snap),
            None,
            "reloading unsupported snapshot must not derive bound identity from observed fields"
        );

        let legacy_verified_snap = AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("legacy@example.com".to_string()),
            verification_state: Some("verified".to_string()),
            identity_subject: Some("u-legacy".to_string()),
            identity_org: Some("org-legacy".to_string()),
            auth_generation: Some(4),
            ..AccountProbeSnapshot::default()
        };
        let reloaded_legacy = CodexBoundIdentity::from_snapshot(&legacy_verified_snap)
            .expect("legacy verified snapshot must remain compatible");
        assert_eq!(reloaded_legacy.subject.as_deref(), Some("u-legacy"));
        assert_eq!(reloaded_legacy.org.as_deref(), Some("org-legacy"));
        assert_eq!(reloaded_legacy.auth_generation, 4);
    }

    #[tokio::test]
    async fn unavailable_app_server_fails_closed_when_canary_login_status_fails() {
        let root = TestTempDir::new("unavailable-app-server-canary");
        let data_dir = root.path().join("data");
        let bin_dir = root.path().join("bin");
        let home_dir = root.path().join("home");
        let profile_a = data_dir.join("profiles/acc-a");
        fs::create_dir_all(&profile_a).expect("mkdir a");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let bin = bin_dir.join("codex");
        write_script(
            &bin,
            &format!(
                r#"#!/bin/sh
set -eu
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  if [ "$CODEX_HOME" = "{profile}" ]; then
    echo "Logged in using ChatGPT"
    exit 0
  fi
  if [ -f "{profile}/canary_timeout" ]; then
    /bin/sleep 3
  fi
  echo "Not logged in"
  exit 1
fi
exit 1
"#,
                profile = profile_a.display()
            ),
        );
        let probe_env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(1));
        let coord = CodexAccountCoordinator::default();
        let req = CodexProbeRequest {
            bin: &bin,
            data_dir: &data_dir,
            account_id: "acc-a",
            isolated: true,
            profile_dir: Some(&profile_a),
            probe_env: &probe_env,
            previous_bound: None,
        };

        fs::write(profile_a.join("canary_timeout"), "1").expect("mark timeout");
        let failed = coord.probe_account(&req).await;
        assert_eq!(failed.auth_state, "error");
        assert_eq!(
            failed.verification_state,
            CodexVerificationState::Unverified
        );
        assert_eq!(
            failed.failure_class,
            Some(CodexAuthFailureClass::AuthCheckDelayed)
        );
        assert!(!failed.multi_account_supported);

        let _ = fs::remove_file(profile_a.join("canary_timeout"));
        let legacy_ok = coord.probe_account(&req).await;
        assert_eq!(legacy_ok.auth_state, "ready");
        assert_eq!(
            legacy_ok.verification_state,
            CodexVerificationState::Unverified
        );
        assert!(!legacy_ok.multi_account_supported);
    }
}
