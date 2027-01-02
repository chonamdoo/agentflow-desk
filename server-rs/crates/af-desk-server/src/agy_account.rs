use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";
pub const AGY_MIN_USAGE_FETCH_INTERVAL_SECS: u64 = 300;
pub const AGY_HOST_LOGIN_GUIDANCE: &str = "이 컴퓨터에서 연결 확인";
pub const AGY_HOST_SHARED_CACHE_KEY: &str = "host:agy";
const MAX_TRACKED_ACP_SESSIONS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyMultiAccountCapabilities {
    pub official_login: bool,
    pub identity_verification: bool,
    pub isolated_multi_profile: bool,
    pub individual_logout: bool,
    pub concurrent_multi_account: bool,
    pub per_account_usage_source: bool,
    pub latest_version_check: bool,
    pub opt_in_auto_update: bool,
}

pub const AGY_MULTI_ACCOUNT_CAPABILITIES: AgyMultiAccountCapabilities =
    AgyMultiAccountCapabilities {
        official_login: true,
        identity_verification: false,
        isolated_multi_profile: false,
        individual_logout: false,
        concurrent_multi_account: false,
        per_account_usage_source: false,
        latest_version_check: true,
        opt_in_auto_update: false,
    };

pub const fn agy_supports_multi_account() -> bool {
    AGY_MULTI_ACCOUNT_CAPABILITIES.isolated_multi_profile
        && AGY_MULTI_ACCOUNT_CAPABILITIES.identity_verification
}

pub const fn agy_supports_individual_logout() -> bool {
    AGY_MULTI_ACCOUNT_CAPABILITIES.individual_logout
}

pub const fn agy_supports_concurrent_multi_account() -> bool {
    AGY_MULTI_ACCOUNT_CAPABILITIES.concurrent_multi_account
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyProfileKind {
    HostSingleLogin,
    IsolatedAcpProfile,
    ApiKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyIsolationStatus {
    HostShared,
    Unsupported,
    Unverified,
}

impl AgyIsolationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HostShared => "host_shared",
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyVerificationState {
    Unsupported,
    Unverified,
    NeedsLogin,
    Verified,
}

impl AgyVerificationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
            Self::NeedsLogin => "needs_login",
            Self::Verified => "verified",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyIdentitySource {
    None,
    AcpSession,
    CliStatus,
}

impl AgyIdentitySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::AcpSession => "acp_session",
            Self::CliStatus => "cli_status",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "none" => Some(Self::None),
            "acp_session" => Some(Self::AcpSession),
            "cli_status" => Some(Self::CliStatus),
            _ => None,
        }
    }

    pub fn parse_verified(raw: &str) -> Option<Self> {
        match Self::parse(raw) {
            Some(source @ (Self::AcpSession | Self::CliStatus)) => Some(source),
            Some(Self::None) | None => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyUsageProvenance {
    HostSingleLogin,
    UnavailableUnverifiedIdentity,
    UnavailableApiKey,
    UnavailableDisabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyAccountIdentity {
    pub subject: String,
    pub organization: Option<String>,
    pub source: AgyIdentitySource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyProfileAssessment {
    pub account_id: String,
    pub profile_kind: AgyProfileKind,
    pub isolation_status: AgyIsolationStatus,
    pub verification_state: AgyVerificationState,
    pub identity_source: AgyIdentitySource,
    pub usage_provenance: AgyUsageProvenance,
    pub supports_multi_account: bool,
    pub supports_individual_logout: bool,
    pub supports_concurrent_multi_account: bool,
    pub profile_fingerprint: String,
    pub guidance_message: String,
    pub logout_rejection_code: Option<String>,
    pub capabilities: AgyMultiAccountCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyAcpConnectionBinding {
    pub account_id: String,
    pub auth_generation: u64,
    pub profile_fingerprint: String,
    pub identity: Option<AgyAccountIdentity>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyReconnectReason {
    AccountSwitched,
    AuthGenerationChanged,
    ProfileChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgyIdentityBlockReason {
    IdentityUnverifiedAfterDisconnect,
    IdentityMismatchAfterReconnect,
    SharedUnderlyingIdentityAcrossAccounts,
    StaleAuthGeneration,
    MultiAccountUnsupported,
}

impl AgyIdentityBlockReason {
    pub const fn error_code(self) -> &'static str {
        match self {
            Self::IdentityUnverifiedAfterDisconnect
            | Self::IdentityMismatchAfterReconnect
            | Self::SharedUnderlyingIdentityAcrossAccounts
            | Self::StaleAuthGeneration => "account_identity_unverified",
            Self::MultiAccountUnsupported => "account_multi_login_unsupported",
        }
    }

    pub const fn user_message(self) -> &'static str {
        match self {
            Self::IdentityUnverifiedAfterDisconnect => {
                "Antigravity 연결 종료 후 계정 신원을 확인할 수 없습니다. 이 컴퓨터에서 연결 확인 후 다시 시도해 주세요."
            }
            Self::IdentityMismatchAfterReconnect => {
                "Antigravity 연결 계정 또는 조직이 기존 대화와 일치하지 않습니다. 새 대화에서 계정을 확인해 주세요."
            }
            Self::SharedUnderlyingIdentityAcrossAccounts => {
                "서로 다른 계정이 같은 공식 로그인 신원을 공유하고 있어 전환을 진행할 수 없습니다. 이 컴퓨터에서 연결 확인 후 다시 시도해 주세요."
            }
            Self::StaleAuthGeneration => {
                "이전 인증 세대의 요청은 현재 Antigravity 세션에 적용할 수 없습니다. 최신 연결 상태로 다시 시도해 주세요."
            }
            Self::MultiAccountUnsupported => {
                "Antigravity (agy)는 검증된 독립 다중 로그인을 지원하지 않아 단일 호스트 로그인만 사용할 수 있습니다."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyAcpReconnectDecision {
    ReuseExistingSession,
    ReconnectFresh { reason: AgyReconnectReason },
    BlockUnverifiedIdentity { reason: AgyIdentityBlockReason },
}

#[derive(Debug, Clone)]
struct AgyAcpTrackedSession {
    binding: AgyAcpConnectionBinding,
    acp_resume_session_id: Option<String>,
    invalidated: bool,
    history_blocked: bool,
    touched_seq: u64,
}

#[derive(Default)]
struct AgyAcpTrackerState {
    sessions: HashMap<String, AgyAcpTrackedSession>,
    invalidated_accounts: HashMap<String, u64>,
    history_blocked_chats: std::collections::HashSet<String>,
    history_blocked_keys: std::collections::HashSet<String>,
    next_seq: u64,
}

#[derive(Default)]
pub struct AgyAcpSessionTracker {
    state: Mutex<AgyAcpTrackerState>,
}

pub fn canonical_agy_account_scope_key(profile_kind: AgyProfileKind, account_id: &str) -> String {
    match profile_kind {
        AgyProfileKind::HostSingleLogin => AGY_HOST_SHARED_CACHE_KEY.to_string(),
        AgyProfileKind::IsolatedAcpProfile | AgyProfileKind::ApiKey => {
            let trimmed = account_id.trim();
            if trimmed.is_empty() {
                AGY_HOST_SHARED_CACHE_KEY.to_string()
            } else {
                trimmed.to_string()
            }
        }
    }
}

pub fn acp_account_scope_key(
    provider_id: &str,
    profile_kind: AgyProfileKind,
    account_id: &str,
) -> String {
    let key = canonical_agy_account_scope_key(profile_kind, account_id);
    if key == AGY_HOST_SHARED_CACHE_KEY {
        format!("host:{provider_id}")
    } else {
        key
    }
}

impl AgyAcpSessionTracker {
    fn evict_if_over_capacity(state: &mut AgyAcpTrackerState) {
        while state.sessions.len() >= MAX_TRACKED_ACP_SESSIONS {
            let Some(oldest_key) = state
                .sessions
                .iter()
                .min_by_key(|(_, entry)| (entry.history_blocked, entry.touched_seq))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            state.sessions.remove(&oldest_key);
        }
    }

    pub fn record_connected(
        &self,
        desk_session_id: &str,
        binding: AgyAcpConnectionBinding,
        acp_resume_session_id: Option<String>,
    ) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = state.sessions.get(desk_session_id)
            && existing.binding.account_id == binding.account_id
            && binding.auth_generation < existing.binding.auth_generation
        {
            return false;
        }
        if !state.sessions.contains_key(desk_session_id) {
            Self::evict_if_over_capacity(&mut state);
        }
        state.next_seq = state.next_seq.saturating_add(1);
        let seq = state.next_seq;
        let history_blocked = state
            .sessions
            .get(desk_session_id)
            .is_some_and(|entry| entry.history_blocked);
        state.sessions.insert(
            desk_session_id.to_string(),
            AgyAcpTrackedSession {
                binding,
                acp_resume_session_id,
                invalidated: false,
                history_blocked,
                touched_seq: seq,
            },
        );
        true
    }

    pub fn can_verify_pending_resume(&self, account_id: &str, auth_generation: u64) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .invalidated_accounts
            .get(account_id)
            .is_none_or(|&min_gen| auth_generation >= min_gen)
    }

    pub fn resolve_turn_resume(
        &self,
        desk_session_id: &str,
        current_binding: &AgyAcpConnectionBinding,
        disconnected_or_login_changed: bool,
    ) -> Result<Option<String>, AgyIdentityBlockReason> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prior_entry = state.sessions.get(desk_session_id).cloned();
        let account_was_invalidated = state
            .invalidated_accounts
            .contains_key(&current_binding.account_id);
        let effective_disconnected = disconnected_or_login_changed
            || prior_entry.as_ref().is_some_and(|entry| entry.invalidated);
        if prior_entry.is_none() && account_was_invalidated {
            return Ok(None);
        }
        let prior_binding = prior_entry.as_ref().map(|entry| &entry.binding);
        match evaluate_acp_reconnect(prior_binding, current_binding, effective_disconnected) {
            AgyAcpReconnectDecision::ReuseExistingSession => {
                if prior_entry.as_ref().is_some_and(|entry| entry.invalidated) {
                    return Ok(None);
                }
                Ok(prior_entry.and_then(|entry| entry.acp_resume_session_id))
            }
            AgyAcpReconnectDecision::ReconnectFresh { .. } => {
                state.next_seq = state.next_seq.saturating_add(1);
                let seq = state.next_seq;
                if let Some(entry) = state.sessions.get_mut(desk_session_id) {
                    if current_binding.auth_generation >= entry.binding.auth_generation
                        || current_binding.account_id != entry.binding.account_id
                    {
                        let same_account = current_binding.account_id == entry.binding.account_id;
                        let known_identity = entry.binding.identity.take().filter(|_| same_account);
                        entry.binding = current_binding.clone();
                        entry.binding.identity = entry.binding.identity.take().or(known_identity);
                    }
                    entry.acp_resume_session_id = None;
                    entry.invalidated = false;
                    entry.touched_seq = seq;
                }
                Ok(None)
            }
            AgyAcpReconnectDecision::BlockUnverifiedIdentity { reason } => Err(reason),
        }
    }

    pub fn invalidate_account(&self, account_id: &str) {
        self.invalidate_account_inner(account_id, None);
    }

    pub fn invalidate_account_at_generation(&self, account_id: &str, generation: u64) {
        self.invalidate_account_inner(account_id, Some(generation));
    }

    fn invalidate_account_inner(&self, account_id: &str, min_generation: Option<u64>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut max_seen_generation = 0u64;
        for entry in state.sessions.values_mut() {
            if entry.binding.account_id == account_id {
                max_seen_generation = max_seen_generation.max(entry.binding.auth_generation);
                entry.invalidated = true;
                entry.acp_resume_session_id = None;
            }
        }
        let next_min_generation = min_generation.unwrap_or(max_seen_generation);
        let entry = state
            .invalidated_accounts
            .entry(account_id.to_string())
            .or_insert(next_min_generation);
        *entry = (*entry).max(next_min_generation);
    }

    pub fn invalidate_session(&self, desk_session_id: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = state.sessions.get_mut(desk_session_id) {
            entry.invalidated = true;
            entry.acp_resume_session_id = None;
        }
    }

    pub fn block_history(&self, desk_session_id: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = state.sessions.get_mut(desk_session_id) {
            entry.history_blocked = true;
        }
    }

    pub fn block_chat_history(&self, chat_id: &str) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .history_blocked_chats
            .insert(chat_id.to_string());
    }

    pub fn is_chat_history_blocked(&self, chat_id: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .history_blocked_chats
            .contains(chat_id)
    }

    pub fn reject_identity(&self, desk_session_id: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .history_blocked_keys
            .insert(desk_session_id.to_string());
        if let Some(entry) = state.sessions.get_mut(desk_session_id) {
            entry.history_blocked = true;
            if !entry.invalidated {
                entry.binding.identity = None;
            }
        }
    }

    pub fn is_history_blocked(&self, desk_session_id: &str) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.history_blocked_keys.contains(desk_session_id)
            || state
                .sessions
                .get(desk_session_id)
                .is_some_and(|entry| entry.history_blocked)
    }

    pub fn awaits_identity_check(
        &self,
        desk_session_id: &str,
        current_binding: &AgyAcpConnectionBinding,
    ) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.sessions.get(desk_session_id).is_some_and(|entry| {
            entry.invalidated
                || entry.binding.account_id == current_binding.account_id
                    && (entry.acp_resume_session_id.is_none()
                        || entry.binding.auth_generation < current_binding.auth_generation)
        })
    }

    pub fn tracked_binding(&self, desk_session_id: &str) -> Option<AgyAcpConnectionBinding> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .sessions
            .get(desk_session_id)
            .map(|entry| entry.binding.clone())
    }

    pub fn is_session_invalidated(&self, desk_session_id: &str, account_id: &str) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .sessions
            .get(desk_session_id)
            .is_some_and(|entry| entry.invalidated)
            || (!state.sessions.contains_key(desk_session_id)
                && state.invalidated_accounts.contains_key(account_id))
    }
}

pub fn reject_agy_individual_logout() -> (&'static str, &'static str) {
    (
        "account_logout_unsupported",
        "Antigravity (agy)는 다른 프로필에 영향을 주지 않는 공식 개별 로그아웃을 지원하지 않습니다",
    )
}

pub fn compute_agy_profile_fingerprint(
    profile_kind: AgyProfileKind,
    agy_home: &str,
    force_file_token_storage: bool,
) -> String {
    use sha2::{Digest, Sha256};

    let kind_tag = match profile_kind {
        AgyProfileKind::HostSingleLogin => "host_single_login",
        AgyProfileKind::IsolatedAcpProfile => "isolated_acp_profile",
        AgyProfileKind::ApiKey => "api_key",
    };
    let mut hasher = Sha256::new();
    hasher.update(kind_tag.as_bytes());
    hasher.update(b"\0");
    hasher.update(agy_home.trim().as_bytes());
    hasher.update(b"\0");
    hasher.update(if force_file_token_storage { b"1" } else { b"0" });
    format!("{:x}", hasher.finalize())
}

pub fn evaluate_acp_reconnect(
    prior: Option<&AgyAcpConnectionBinding>,
    current: &AgyAcpConnectionBinding,
    disconnected_or_login_changed: bool,
) -> AgyAcpReconnectDecision {
    if let Some(prev) = prior {
        let account_changed = prev.account_id != current.account_id;
        let profile_changed = prev.profile_fingerprint != current.profile_fingerprint;
        if account_changed {
            if let (Some(prev_id), Some(cur_id)) = (&prev.identity, &current.identity)
                && prev_id.subject == cur_id.subject
                && prev_id.organization == cur_id.organization
            {
                return AgyAcpReconnectDecision::BlockUnverifiedIdentity {
                    reason: AgyIdentityBlockReason::SharedUnderlyingIdentityAcrossAccounts,
                };
            }
            return AgyAcpReconnectDecision::ReconnectFresh {
                reason: AgyReconnectReason::AccountSwitched,
            };
        }
        if current.auth_generation < prev.auth_generation {
            return AgyAcpReconnectDecision::BlockUnverifiedIdentity {
                reason: AgyIdentityBlockReason::StaleAuthGeneration,
            };
        }
        if current.auth_generation > prev.auth_generation {
            return AgyAcpReconnectDecision::ReconnectFresh {
                reason: AgyReconnectReason::AuthGenerationChanged,
            };
        }
        if profile_changed {
            return AgyAcpReconnectDecision::ReconnectFresh {
                reason: AgyReconnectReason::ProfileChanged,
            };
        }
        if disconnected_or_login_changed {
            return match (&prev.identity, &current.identity) {
                (Some(prev_id), Some(cur_id))
                    if prev_id.subject == cur_id.subject
                        && prev_id.organization == cur_id.organization =>
                {
                    AgyAcpReconnectDecision::ReuseExistingSession
                }
                (Some(_), Some(_)) => AgyAcpReconnectDecision::BlockUnverifiedIdentity {
                    reason: AgyIdentityBlockReason::IdentityMismatchAfterReconnect,
                },
                _ => AgyAcpReconnectDecision::BlockUnverifiedIdentity {
                    reason: AgyIdentityBlockReason::IdentityUnverifiedAfterDisconnect,
                },
            };
        }
    } else if disconnected_or_login_changed && current.identity.is_none() {
        return AgyAcpReconnectDecision::BlockUnverifiedIdentity {
            reason: AgyIdentityBlockReason::IdentityUnverifiedAfterDisconnect,
        };
    }
    AgyAcpReconnectDecision::ReuseExistingSession
}

pub fn assess_agy_account_profile(
    data_dir: &Path,
    home_dir: &Path,
    env_agy_home: Option<&str>,
    account: Option<&Value>,
) -> AgyProfileAssessment {
    let account_id = account
        .and_then(|acc| acc.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default:agy")
        .to_string();
    let is_api_key = account
        .and_then(|acc| acc.get("authMode").and_then(Value::as_str))
        .is_some_and(|mode| mode.eq_ignore_ascii_case("api_key"));
    let resolved = resolve_agy_account_env(data_dir, home_dir, env_agy_home, account);
    let force_file = resolved
        .env
        .get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
        .is_some_and(|v| v == "1");
    if is_api_key {
        let fingerprint =
            compute_agy_profile_fingerprint(AgyProfileKind::ApiKey, &resolved.agy_home, false);
        let logout_rejection_code = Some(reject_agy_individual_logout().0.to_string());
        return AgyProfileAssessment {
            account_id,
            profile_kind: AgyProfileKind::ApiKey,
            isolation_status: AgyIsolationStatus::Unsupported,
            verification_state: AgyVerificationState::Unsupported,
            identity_source: AgyIdentitySource::None,
            usage_provenance: AgyUsageProvenance::UnavailableApiKey,
            supports_multi_account: false,
            supports_individual_logout: false,
            supports_concurrent_multi_account: false,
            profile_fingerprint: fingerprint,
            guidance_message: AGY_HOST_LOGIN_GUIDANCE.to_string(),
            logout_rejection_code,
            capabilities: AGY_MULTI_ACCOUNT_CAPABILITIES,
        };
    }
    let is_isolated = !is_host_login_agy_account(account)
        && account.and_then(|acc| acc.get("profileIsolation").and_then(Value::as_str))
            == Some("isolated_dir");
    if is_isolated {
        let fingerprint = compute_agy_profile_fingerprint(
            AgyProfileKind::IsolatedAcpProfile,
            &resolved.agy_home,
            force_file,
        );
        let logout_rejection_code = (!agy_supports_individual_logout())
            .then(|| reject_agy_individual_logout().0.to_string());
        return AgyProfileAssessment {
            account_id,
            profile_kind: AgyProfileKind::IsolatedAcpProfile,
            isolation_status: AgyIsolationStatus::Unsupported,
            verification_state: AgyVerificationState::Unsupported,
            identity_source: AgyIdentitySource::None,
            usage_provenance: AgyUsageProvenance::UnavailableUnverifiedIdentity,
            supports_multi_account: agy_supports_multi_account(),
            supports_individual_logout: agy_supports_individual_logout(),
            supports_concurrent_multi_account: agy_supports_concurrent_multi_account(),
            profile_fingerprint: fingerprint,
            guidance_message: AGY_HOST_LOGIN_GUIDANCE.to_string(),
            logout_rejection_code,
            capabilities: AGY_MULTI_ACCOUNT_CAPABILITIES,
        };
    }
    let agy_path = PathBuf::from(&resolved.agy_home);
    let initialized = is_agy_dir_initialized(&agy_path, AgyDir::Host);
    let fingerprint = compute_agy_profile_fingerprint(
        AgyProfileKind::HostSingleLogin,
        &resolved.agy_home,
        force_file,
    );
    let logout_rejection_code =
        (!agy_supports_individual_logout()).then(|| reject_agy_individual_logout().0.to_string());
    AgyProfileAssessment {
        account_id,
        profile_kind: AgyProfileKind::HostSingleLogin,
        isolation_status: AgyIsolationStatus::HostShared,
        verification_state: if initialized {
            AgyVerificationState::Unverified
        } else {
            AgyVerificationState::NeedsLogin
        },
        identity_source: AgyIdentitySource::None,
        usage_provenance: AgyUsageProvenance::HostSingleLogin,
        supports_multi_account: agy_supports_multi_account(),
        supports_individual_logout: agy_supports_individual_logout(),
        supports_concurrent_multi_account: agy_supports_concurrent_multi_account(),
        profile_fingerprint: fingerprint,
        guidance_message: AGY_HOST_LOGIN_GUIDANCE.to_string(),
        logout_rejection_code,
        capabilities: AGY_MULTI_ACCOUNT_CAPABILITIES,
    }
}

pub const REVIEW_HOME_DIR: &str = "agy-gated";
pub const REVIEW_APP_DATA_DIR: &str = "review";
pub const PRIVATE_CHAT_DIRS_SUBDIR: &str = "chats";
pub const PRIVATE_TEAM_TURN_DIRS_SUBDIR: &str = "team-turns";
pub const REVIEW_SETTINGS_FILE: &str = "settings.json";

pub fn isolated_acp_home(profile: &Path) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};

    let profiles = profile.parent()?;
    if !profile.is_absolute()
        || !profiles.ends_with("profiles")
        || profile
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    let digest = Sha256::digest(profile.file_name()?.as_encoded_bytes());
    Some(
        profiles
            .parent()?
            .join(REVIEW_HOME_DIR)
            .join(format!("account-{digest:x}")),
    )
}

pub fn private_gemini_dir_args(gemini_dir: &Path) -> [String; 4] {
    [
        "--gemini-dir".to_string(),
        gemini_dir.display().to_string(),
        "--app-data-dir".to_string(),
        REVIEW_APP_DATA_DIR.to_string(),
    ]
}

pub fn isolated_acp_args(profile: &Path) -> Option<[String; 4]> {
    Some(private_gemini_dir_args(&isolated_acp_home(profile)?))
}

pub fn is_valid_private_chat_gemini_dir_name(name: &str) -> bool {
    is_valid_hex_prefixed_dir_name(name, "chat-")
}

pub fn private_chat_gemini_dir(data_dir: &Path, chat_id: &str) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};

    if !is_safe_abs_data_dir(data_dir) || !is_valid_private_id(chat_id) {
        return None;
    }
    let digest = Sha256::digest(chat_id.as_bytes());
    Some(
        data_dir
            .join(REVIEW_HOME_DIR)
            .join(PRIVATE_CHAT_DIRS_SUBDIR)
            .join(format!("chat-{digest:x}")),
    )
}

pub fn ensure_real_private_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::create_dir(dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} must be a real directory", dir.display()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub fn prepare_private_gemini_dir(
    gemini_dir: &Path,
    settings: Option<&Value>,
) -> std::io::Result<PathBuf> {
    if !gemini_dir.is_absolute()
        || gemini_dir
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "private gemini dir must be an absolute path without '..'",
        ));
    }
    if let Some(parent) = gemini_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    ensure_real_private_dir(gemini_dir)?;
    let app_dir = gemini_dir.join(REVIEW_APP_DATA_DIR);
    ensure_real_private_dir(&app_dir)?;
    if let Some(value) = settings {
        let staged = app_dir.join(format!(
            "{REVIEW_SETTINGS_FILE}.{}.tmp",
            uuid::Uuid::new_v4()
        ));
        let written = std::fs::write(&staged, value.to_string())
            .and_then(|()| std::fs::rename(&staged, app_dir.join(REVIEW_SETTINGS_FILE)));
        if let Err(err) = written {
            let _ = std::fs::remove_file(&staged);
            return Err(err);
        }
    }
    std::fs::canonicalize(gemini_dir)
}

pub fn prepare_private_chat_gemini_dir(
    data_dir: &Path,
    chat_id: &str,
    settings: Option<&Value>,
) -> std::io::Result<PathBuf> {
    let target = private_chat_gemini_dir(data_dir, chat_id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid server data dir or chat id",
        )
    })?;
    let base = data_dir.join(REVIEW_HOME_DIR);
    let chats = base.join(PRIVATE_CHAT_DIRS_SUBDIR);
    std::fs::create_dir_all(data_dir)?;
    ensure_real_private_dir(&base)?;
    ensure_real_private_dir(&chats)?;
    prepare_private_gemini_dir(&target, settings)
}

pub fn existing_private_chat_gemini_dir(
    data_dir: &Path,
    chat_id: &str,
) -> std::io::Result<Option<PathBuf>> {
    let target = private_chat_gemini_dir(data_dir, chat_id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid server data dir or chat id",
        )
    })?;
    let base = data_dir.join(REVIEW_HOME_DIR);
    let chats = base.join(PRIVATE_CHAT_DIRS_SUBDIR);
    for dir in [&base, &chats, &target] {
        match std::fs::symlink_metadata(dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("{} must be a real directory", dir.display()),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        }
    }
    std::fs::canonicalize(&target).map(Some)
}

pub fn bot_private_chat_id(canonical_bot_id: &str, conversation_id: &str) -> String {
    format!("{canonical_bot_id}:{conversation_id}")
}

pub fn remove_private_chat_gemini_dir_for_bot(
    data_dir: &Path,
    canonical_bot_id: &str,
    conversation_id: &str,
) {
    let key = bot_private_chat_id(canonical_bot_id, conversation_id);
    remove_private_chat_gemini_dir(data_dir, &key);
}

pub fn remove_private_chat_gemini_dir(data_dir: &Path, chat_id: &str) {
    if let Ok(Some(dir)) = existing_private_chat_gemini_dir(data_dir, chat_id) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn is_valid_private_id(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty()
        && trimmed == id
        && !trimmed.contains(['/', '\\', '\0'])
        && trimmed != "."
        && trimmed != ".."
        && !trimmed.chars().any(char::is_control)
}

fn is_valid_hex_prefixed_dir_name(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

pub fn is_valid_private_team_turn_gemini_dir_name(name: &str) -> bool {
    is_valid_hex_prefixed_dir_name(name, "turn-")
}

fn is_safe_abs_data_dir(data_dir: &Path) -> bool {
    data_dir.is_absolute()
        && !data_dir
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
}

pub fn private_team_turn_session_dir(data_dir: &Path, session_id: &str) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};

    if !is_safe_abs_data_dir(data_dir) || !is_valid_private_id(session_id) {
        return None;
    }
    let digest = Sha256::digest(session_id.as_bytes());
    Some(
        data_dir
            .join(REVIEW_HOME_DIR)
            .join(PRIVATE_TEAM_TURN_DIRS_SUBDIR)
            .join(format!("chat-{digest:x}")),
    )
}

pub fn private_team_turn_gemini_dir(
    data_dir: &Path,
    session_id: &str,
    turn_id: &str,
) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};

    if !is_valid_private_id(turn_id) {
        return None;
    }
    let session_dir = private_team_turn_session_dir(data_dir, session_id)?;
    let digest = Sha256::digest(turn_id.as_bytes());
    Some(session_dir.join(format!("turn-{digest:x}")))
}

fn verify_real_dir_chain(dirs: &[&Path]) -> std::io::Result<bool> {
    for dir in dirs {
        match std::fs::symlink_metadata(dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("{} must be a real directory", dir.display()),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

pub fn prepare_private_team_turn_gemini_dir(
    data_dir: &Path,
    session_id: &str,
    turn_id: &str,
    settings: Option<&Value>,
) -> std::io::Result<PathBuf> {
    let target = private_team_turn_gemini_dir(data_dir, session_id, turn_id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid server data dir, session id, or turn id",
        )
    })?;
    let base = data_dir.join(REVIEW_HOME_DIR);
    let turns_root = base.join(PRIVATE_TEAM_TURN_DIRS_SUBDIR);
    let session_dir = private_team_turn_session_dir(data_dir, session_id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid server data dir or session id",
        )
    })?;
    std::fs::create_dir_all(data_dir)?;
    verify_real_dir_chain(&[data_dir])?;
    ensure_real_private_dir(&base)?;
    ensure_real_private_dir(&turns_root)?;
    ensure_real_private_dir(&session_dir)?;
    prepare_private_gemini_dir(&target, settings)
}

pub fn existing_private_team_turn_gemini_dir(
    data_dir: &Path,
    session_id: &str,
    turn_id: &str,
) -> std::io::Result<Option<PathBuf>> {
    let target = private_team_turn_gemini_dir(data_dir, session_id, turn_id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid server data dir, session id, or turn id",
        )
    })?;
    let base = data_dir.join(REVIEW_HOME_DIR);
    let turns_root = base.join(PRIVATE_TEAM_TURN_DIRS_SUBDIR);
    let session_dir = target.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid team turn dir parent",
        )
    })?;
    if !verify_real_dir_chain(&[data_dir, &base, &turns_root, session_dir, &target])? {
        return Ok(None);
    }
    let canon_root = std::fs::canonicalize(&turns_root)?;
    let canon_target = std::fs::canonicalize(&target)?;
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "team turn dir escapes agy-gated/team-turns",
        ));
    }
    Ok(Some(canon_target))
}

pub fn remove_private_team_turn_gemini_dir(
    data_dir: &Path,
    session_id: &str,
    turn_id: &str,
) -> bool {
    let Ok(Some(dir)) = existing_private_team_turn_gemini_dir(data_dir, session_id, turn_id) else {
        return false;
    };
    let removed = std::fs::remove_dir_all(&dir).is_ok();
    if let Some(session_dir) = private_team_turn_session_dir(data_dir, session_id) {
        let _ = std::fs::remove_dir(session_dir);
    }
    removed
}

pub fn remove_private_team_turns_for_session(data_dir: &Path, session_id: &str) -> usize {
    let Some(session_dir) = private_team_turn_session_dir(data_dir, session_id) else {
        return 0;
    };
    let base = data_dir.join(REVIEW_HOME_DIR);
    let turns_root = base.join(PRIVATE_TEAM_TURN_DIRS_SUBDIR);
    if !matches!(
        verify_real_dir_chain(&[data_dir, &base, &turns_root, &session_dir]),
        Ok(true)
    ) {
        return 0;
    }
    let Ok(canon_root) = std::fs::canonicalize(&turns_root) else {
        return 0;
    };
    let Ok(entries) = std::fs::read_dir(&session_dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_valid_private_team_turn_gemini_dir_name(name_str) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(canon_entry) = std::fs::canonicalize(&path) else {
            continue;
        };
        if !canon_entry.starts_with(&canon_root) || canon_entry == canon_root {
            continue;
        }
        if std::fs::remove_dir_all(&canon_entry).is_ok() {
            removed += 1;
        }
    }
    let _ = std::fs::remove_dir(&session_dir);
    removed
}

pub fn bind_isolated_home(
    cmd: &mut tokio::process::Command,
) -> Result<Option<PathBuf>, &'static str> {
    let profile = isolated_home(cmd)?;
    if let Some(home) = &profile {
        let root = home.parent().and_then(Path::parent);
        if !root.is_some_and(|dir| valid_isolated_agy_profile(dir, home)) {
            return Err("격리 계정의 프로필 경로를 확인할 수 없습니다");
        }
        cmd.env("HOME", home);
    }
    Ok(profile)
}

pub fn isolated_home(cmd: &tokio::process::Command) -> Result<Option<PathBuf>, &'static str> {
    let env_value = |key: &str| {
        cmd.as_std()
            .get_envs()
            .find_map(|(k, v)| if k == key { v } else { None })
    };
    if env_value(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV).and_then(|v| v.to_str()) != Some("1") {
        return Ok(None);
    }
    let profile = env_value("AGY_HOME")
        .map(PathBuf::from)
        .filter(|p| isolated_acp_home(p).is_some())
        .ok_or("격리 계정의 프로필 경로를 확인할 수 없습니다")?;
    Ok(Some(profile))
}

pub fn is_isolated_agy_env(env: &BTreeMap<String, String>) -> bool {
    env.get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
        .map(String::as_str)
        == Some("1")
        || env
            .get("AGY_HOME")
            .is_some_and(|p| !p.trim().is_empty() && isolated_acp_home(Path::new(p)).is_some())
}

/// Resolved `AGY_HOME` environment details without reading or copying credential files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyResolvedEnv {
    pub agy_home: String,
    pub env: BTreeMap<String, String>,
    pub legacy_fallback_used: bool,
}

/// Returns `true` when `id` is a legacy `agy` alias such as `default:agy` or `legacy:agy`.
pub fn is_legacy_agy_alias(id: &str) -> bool {
    matches!(id.trim(), "default:agy" | "legacy:agy")
}

pub fn is_host_login_agy_account(account: Option<&Value>) -> bool {
    match account {
        None => true,
        Some(acc) => af_protocol::providers::account_source_is_host(
            acc.get("source").and_then(Value::as_str),
        ),
    }
}

pub enum AgyDir {
    Host,
    IsolatedProfile,
    IsolatedProfileDir,
    IsolatedCli,
}

pub fn has_isolated_agy_profile_dir(data_dir: &Path, account_id: &str) -> bool {
    let trimmed = account_id.trim();
    let mut comps = Path::new(trimmed).components();
    if !matches!(
        (comps.next(), comps.next()),
        (Some(std::path::Component::Normal(name)), None)
            if name.as_encoded_bytes() == trimmed.as_bytes()
    ) {
        return false;
    }
    is_agy_dir_initialized(
        &data_dir.join("profiles").join(trimmed),
        AgyDir::IsolatedProfileDir,
    )
}

pub fn valid_isolated_agy_profile(data_dir: &Path, profile: &Path) -> bool {
    profile.parent() == Some(data_dir.join("profiles").as_path())
        && is_agy_dir_initialized(profile, AgyDir::IsolatedProfile)
}

pub fn is_agy_dir_initialized(dir: &Path, kind: AgyDir) -> bool {
    match kind {
        AgyDir::Host => {
            return dir.is_dir()
                && [dir.to_path_buf(), dir.join(".gemini/antigravity-cli")]
                    .iter()
                    .any(|path| {
                        path.join("settings.json").is_file()
                            || path.join("installation_id").is_file()
                    });
        }
        AgyDir::IsolatedProfileDir => {
            let Some(profiles) = dir.parent() else {
                return false;
            };
            let Some(name) = dir.file_name() else {
                return false;
            };
            let has_exact_profile_parent = !dir
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
                && matches!(
                    profiles.components().next_back(),
                    Some(std::path::Component::Normal(parent))
                        if parent == std::ffi::OsStr::new("profiles")
                )
                && profiles
                    .as_os_str()
                    .as_encoded_bytes()
                    .ends_with(b"profiles")
                && profiles.join(name).as_os_str().as_encoded_bytes()
                    == dir.as_os_str().as_encoded_bytes();
            if !has_exact_profile_parent {
                return false;
            }
            return [profiles, dir].into_iter().all(|path| {
                std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
            });
        }
        AgyDir::IsolatedProfile | AgyDir::IsolatedCli => {}
    }
    let Some(home) = isolated_acp_home(dir) else {
        return false;
    };
    let (Some(profiles), Some(base)) = (dir.parent(), home.parent()) else {
        return false;
    };
    let state = home.join(REVIEW_APP_DATA_DIR);
    for path in [profiles, dir, base, &home, &state] {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_dir() => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return matches!(kind, AgyDir::IsolatedProfile) && path != dir && path != profiles;
            }
            _ => return false,
        }
    }
    matches!(kind, AgyDir::IsolatedProfile)
        || std::fs::symlink_metadata(state.join("installation_id"))
            .is_ok_and(|meta| meta.file_type().is_file())
}

/// Resolves the user's home directory from `HOME`, falling back to `data_dir`.
pub fn resolve_user_home_dir(data_dir: &Path) -> PathBuf {
    std::env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.to_path_buf())
}

fn resolve_isolated_profile_path(data_dir: &Path, account: &Value) -> PathBuf {
    if let Some(raw_dir) = account
        .get("profileDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(raw_dir);
        return if p.is_absolute() { p } else { data_dir.join(p) };
    }
    let id = account
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");
    data_dir.join("profiles").join(id)
}

fn legacy_candidates(home_dir: &Path, env_agy_home: Option<&str>) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    if let Some(raw_env) = env_agy_home.map(str::trim).filter(|s| !s.is_empty()) {
        out.push((PathBuf::from(raw_env), false));
    }
    out.push((home_dir.join(".gemini").join("antigravity-cli"), false));
    out.push((home_dir.join(".config").join("agy"), true));
    out.push((home_dir.join(".agy"), true));
    out
}

fn build_resolved(
    path: PathBuf,
    legacy_fallback_used: bool,
    force_file_token_storage: bool,
) -> AgyResolvedEnv {
    let agy_home = path.display().to_string();
    let mut env = BTreeMap::new();
    env.insert("AGY_HOME".to_string(), agy_home.clone());
    if force_file_token_storage {
        env.insert("HOME".to_string(), agy_home.clone());
        env.insert(
            AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV.to_string(),
            "1".to_string(),
        );
    }
    AgyResolvedEnv {
        agy_home,
        env,
        legacy_fallback_used,
    }
}

pub fn isolated_profile_env(profile: &Path) -> BTreeMap<String, String> {
    build_resolved(profile.to_path_buf(), false, true).env
}

/// Resolves `AGY_HOME` for an `agy` account or host/legacy fallback using path existence checks only.
pub fn resolve_agy_account_env(
    data_dir: &Path,
    home_dir: &Path,
    env_agy_home: Option<&str>,
    account: Option<&Value>,
) -> AgyResolvedEnv {
    let is_isolated = !is_host_login_agy_account(account)
        && account.and_then(|acc| acc.get("profileIsolation").and_then(Value::as_str))
            == Some("isolated_dir");

    if is_isolated {
        let isolated_path =
            resolve_isolated_profile_path(data_dir, account.unwrap_or(&Value::Null));
        return build_resolved(isolated_path, false, true);
    }

    let candidates = legacy_candidates(home_dir, env_agy_home);
    if let Some((initialized, is_legacy)) = candidates
        .iter()
        .find(|(cand, _)| is_agy_dir_initialized(cand, AgyDir::Host))
    {
        return build_resolved(initialized.clone(), *is_legacy, false);
    }
    if let Some((existing_dir, is_legacy)) = candidates.iter().find(|(cand, _)| cand.is_dir()) {
        return build_resolved(existing_dir.clone(), *is_legacy, false);
    }
    let default_path = env_agy_home
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join(".gemini").join("antigravity-cli"));
    build_resolved(default_path, false, false)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("af-agy-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn legacy_markers_do_not_initialize_managed_profiles() {
        let root = temp_root("markers");
        let profile = root.join("profiles/account-a");
        let legacy = profile.join(".gemini/antigravity-cli");
        fs::create_dir_all(&legacy).unwrap();
        for marker in ["settings.json", "installation_id"] {
            fs::write(legacy.join(marker), "{}").unwrap();
            assert!(is_agy_dir_initialized(&profile, AgyDir::Host));
            assert!(!is_agy_dir_initialized(&profile, AgyDir::IsolatedCli));
            fs::remove_file(legacy.join(marker)).unwrap();
        }
        let state = isolated_acp_home(&profile)
            .unwrap()
            .join(REVIEW_APP_DATA_DIR);
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("settings.json"), "{}").unwrap();
        assert!(!is_agy_dir_initialized(&profile, AgyDir::IsolatedCli));
        fs::write(state.join("installation_id"), "instance").unwrap();
        assert!(is_agy_dir_initialized(&profile, AgyDir::IsolatedCli));
        fs::remove_dir_all(&profile).unwrap();
        assert!(!is_agy_dir_initialized(&profile, AgyDir::IsolatedCli));
        fs::write(&profile, "").unwrap();
        assert!(!is_agy_dir_initialized(&profile, AgyDir::IsolatedCli));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn isolated_home_requires_an_absolute_profile_and_explicit_file_storage() {
        for path in [
            None,
            Some(""),
            Some("/"),
            Some("relative"),
            Some("/profiles/../host"),
        ] {
            let mut cmd = tokio::process::Command::new("unused");
            if let Some(path) = path {
                cmd.env("AGY_HOME", path);
            }
            cmd.env(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV, "0");
            assert_eq!(bind_isolated_home(&mut cmd), Ok(None));
            cmd.env(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV, "1");
            assert!(bind_isolated_home(&mut cmd).is_err(), "{path:?}");
        }
    }

    #[test]
    fn isolated_dir_fails_closed_without_host_fallback_and_forces_file_token_storage() {
        let root = temp_root("isolated");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let legacy_dir = home_dir.join(".config").join("agy");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&legacy_dir).expect("legacy dir");
        fs::write(legacy_dir.join("installation_id"), "legacy-id").expect("write marker");

        let account = json!({
            "id": "acc-agy-1",
            "providerKind": "agy",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-agy-1"
        });
        let isolated = data_dir.join("profiles/acc-agy-1");

        let uninitialized = resolve_agy_account_env(&data_dir, &home_dir, None, Some(&account));
        assert_eq!(uninitialized.agy_home, isolated.display().to_string());
        assert_eq!(
            uninitialized.env.get("AGY_HOME"),
            Some(&uninitialized.agy_home)
        );
        assert_eq!(
            uninitialized
                .env
                .get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
                .map(String::as_str),
            Some("1")
        );
        assert!(!uninitialized.legacy_fallback_used);

        fs::create_dir_all(&isolated).expect("isolated dir");
        fs::write(isolated.join("settings.json"), "{}").expect("write settings");

        let direct = resolve_agy_account_env(&data_dir, &home_dir, None, Some(&account));
        assert_eq!(direct.agy_home, isolated.display().to_string());
        assert_eq!(
            direct
                .env
                .get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
                .map(String::as_str),
            Some("1")
        );
        assert!(!direct.legacy_fallback_used);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn host_default_and_legacy_aliases_check_priority_order_without_reading_secrets() {
        let root = temp_root("host-order");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let dot_agy = home_dir.join(".agy");
        let cfg_agy = home_dir.join(".config").join("agy");
        let gemini_agy = home_dir.join(".gemini").join("antigravity-cli");
        let env_agy = root.join("custom-agy");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&dot_agy).expect("dot agy");
        fs::write(dot_agy.join("settings.json"), "{}").expect("dot agy marker");

        let r1 = resolve_agy_account_env(
            &data_dir,
            &home_dir,
            None,
            Some(&json!({ "id": "default:agy", "profileIsolation": "host_default" })),
        );
        assert_eq!(r1.agy_home, dot_agy.display().to_string());
        assert!(r1.legacy_fallback_used);
        assert!(!r1.env.contains_key(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV));

        fs::create_dir_all(&cfg_agy).expect("cfg agy");
        fs::write(cfg_agy.join("installation_id"), "cfg-id").expect("cfg marker");
        let r2 = resolve_agy_account_env(
            &data_dir,
            &home_dir,
            None,
            Some(&json!({ "id": "legacy:agy" })),
        );
        assert_eq!(r2.agy_home, cfg_agy.display().to_string());
        assert!(r2.legacy_fallback_used);

        fs::create_dir_all(&gemini_agy).expect("gemini agy");
        fs::write(gemini_agy.join("settings.json"), "{}").expect("gemini marker");
        let r3 = resolve_agy_account_env(&data_dir, &home_dir, None, None);
        assert_eq!(r3.agy_home, gemini_agy.display().to_string());
        assert!(!r3.legacy_fallback_used);

        fs::create_dir_all(&env_agy).expect("env agy");
        fs::write(env_agy.join("settings.json"), "{}").expect("env marker");
        let r4 = resolve_agy_account_env(
            &data_dir,
            &home_dir,
            Some(env_agy.to_str().expect("utf8")),
            None,
        );
        assert_eq!(r4.agy_home, env_agy.display().to_string());
        assert!(!r4.legacy_fallback_used);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stored_colliding_isolated_agy_account_is_not_treated_as_host_login() {
        let root = std::env::temp_dir().join(format!("af-agy-src-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let profile_dir = data_dir.join("profiles").join("default:agy");
        let host_dir = home_dir.join(".gemini").join("antigravity-cli");
        fs::create_dir_all(&profile_dir).expect("profile");
        fs::create_dir_all(&host_dir).expect("host");
        fs::write(host_dir.join("settings.json"), "{}").expect("host marker");

        let stored = json!({
            "id": "default:agy",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/default:agy",
        });
        let resolved_stored = resolve_agy_account_env(&data_dir, &home_dir, None, Some(&stored));
        assert_eq!(resolved_stored.agy_home, profile_dir.display().to_string());
        assert!(!resolved_stored.legacy_fallback_used);
        let assessed_stored = assess_agy_account_profile(&data_dir, &home_dir, None, Some(&stored));
        assert_eq!(
            assessed_stored.profile_kind,
            AgyProfileKind::IsolatedAcpProfile
        );

        let host = json!({
            "id": "default:agy",
            "source": af_protocol::providers::AccountSource::HostLogin.as_str(),
            "profileIsolation": "isolated_dir",
        });
        let resolved_host = resolve_agy_account_env(&data_dir, &home_dir, None, Some(&host));
        assert_eq!(resolved_host.agy_home, host_dir.display().to_string());
        let assessed_host = assess_agy_account_profile(&data_dir, &home_dir, None, Some(&host));
        assert_ne!(
            assessed_host.profile_kind,
            AgyProfileKind::IsolatedAcpProfile
        );

        let _ = fs::remove_dir_all(&root);
    }

    fn test_identity(subject: &str, organization: Option<&str>) -> AgyAccountIdentity {
        AgyAccountIdentity {
            subject: subject.to_string(),
            organization: organization.map(ToString::to_string),
            source: AgyIdentitySource::AcpSession,
        }
    }

    fn test_binding(
        account_id: &str,
        auth_generation: u64,
        identity: Option<AgyAccountIdentity>,
    ) -> AgyAcpConnectionBinding {
        AgyAcpConnectionBinding {
            account_id: account_id.to_string(),
            auth_generation,
            profile_fingerprint: "fp-host".to_string(),
            identity,
        }
    }

    #[test]
    fn account_invalidation_never_infers_owner_from_other_sessions() {
        let tracker = AgyAcpSessionTracker::default();
        let alpha = test_identity("acct-alpha", Some("org-one"));

        assert!(tracker.record_connected(
            "visited-a",
            test_binding("host:agy", 1, Some(alpha.clone())),
            Some("conv-a".to_string()),
        ));

        tracker.invalidate_account_at_generation("host:agy", 2);
        assert!(tracker.is_session_invalidated("unvisited-b", "host:agy"));
        assert!(!tracker.can_verify_pending_resume("host:agy", 1));
        assert!(tracker.can_verify_pending_resume("host:agy", 2));
        assert_eq!(
            tracker.resolve_turn_resume("unvisited-b", &test_binding("host:agy", 2, None), false),
            Ok(None)
        );

        assert!(tracker.record_connected(
            "visited-a",
            test_binding("host:agy", 2, Some(alpha)),
            Some("conv-a2".to_string()),
        ));
        assert!(tracker.is_session_invalidated("unvisited-b", "host:agy"));
    }

    #[test]
    fn repeated_auth_failure_raises_min_generation_for_pending_resume() {
        let tracker = AgyAcpSessionTracker::default();
        tracker.invalidate_account_at_generation("host:agy", 2);
        tracker.invalidate_account_at_generation("host:agy", 3);

        assert!(!tracker.can_verify_pending_resume("host:agy", 1));
        assert!(!tracker.can_verify_pending_resume("host:agy", 2));
        assert!(tracker.can_verify_pending_resume("host:agy", 3));
        assert!(tracker.is_session_invalidated("unvisited", "host:agy"));
    }

    #[test]
    fn reject_identity_blocks_history_even_for_untracked_session_key() {
        let tracker = AgyAcpSessionTracker::default();
        assert!(!tracker.is_history_blocked("cwd:conv-untracked"));
        tracker.reject_identity("cwd:conv-untracked");
        assert!(tracker.is_history_blocked("cwd:conv-untracked"));
    }

    #[test]
    fn agy_identity_source_round_trips_and_rejects_unknown_or_none_as_verified() {
        for source in [
            AgyIdentitySource::None,
            AgyIdentitySource::AcpSession,
            AgyIdentitySource::CliStatus,
        ] {
            assert_eq!(AgyIdentitySource::parse(source.as_str()), Some(source));
        }
        assert_eq!(
            AgyIdentitySource::parse_verified("acp_session"),
            Some(AgyIdentitySource::AcpSession)
        );
        assert_eq!(
            AgyIdentitySource::parse_verified("cli_status"),
            Some(AgyIdentitySource::CliStatus)
        );
        assert_eq!(AgyIdentitySource::parse_verified("none"), None);
        assert_eq!(AgyIdentitySource::parse_verified(""), None);
        assert_eq!(AgyIdentitySource::parse_verified("unknown"), None);
        assert_eq!(AgyIdentitySource::parse("unknown"), None);
    }
}
