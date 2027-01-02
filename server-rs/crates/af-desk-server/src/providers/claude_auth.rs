use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use af_desk_db::write::now_iso;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;

pub use crate::provider_secrets_store::AccountProbeSnapshot;
use crate::providers::claude::claude_binary_fingerprint;
pub use crate::providers::drivers::{isolated_bin_dir_from_env, resolve_account_env_for_spec};
use crate::providers::{AccountEnvSpec, ProfileDirEnv, ProviderAdapter};
use crate::setup_status::{
    CommandRun, LOGIN_EXPIRY_WARNING_DAYS, SetupProbeEnv, expires_within, find_executable,
    run_account_cli_command,
};

pub const CLAUDE_OFFICIAL_LOGIN_COMMAND: &str = "claude auth login";
pub const CLAUDE_OFFICIAL_LOGIN_ARGS: &[&str] = &["auth", "login"];
pub const CLAUDE_REMOTE_LOGIN_ARGS: &[&str] = &["auth", "login", "--claudeai"];
pub const CLAUDE_OFFICIAL_STATUS_ARGS: &[&str] = &["auth", "status"];
pub const CLAUDE_OFFICIAL_LOGOUT_ARGS: &[&str] = &["auth", "logout"];
pub const CLAUDE_AUTH_STATE_FILE_NAME: &str = "claude-account-auth.json";
const CANARY_CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_PROJECT_SETTINGS_ANCESTOR_DEPTH: usize = 16;

pub const CLAUDE_SUBSCRIPTION_BLOCKED_ENV_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_CUSTOM_HEADERS",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "ANTHROPIC_BEDROCK_BASE_URL",
    "ANTHROPIC_VERTEX_BASE_URL",
    "ANTHROPIC_FOUNDRY_BASE_URL",
    "ANTHROPIC_FOUNDRY_API_KEY",
];

const ALLOWED_SUBSCRIPTION_AUTH_METHODS: &[&str] = &["claude.ai", "oauth", "subscription"];
const BLOCKED_BILLING_AUTH_METHODS: &[&str] = &[
    "api_key",
    "apikey",
    "api-key",
    "console",
    "bedrock",
    "vertex",
    "foundry",
    "third_party",
];

static CLAUDE_AUTH_STORE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static CLAUDE_PROBE_INFLIGHT: OnceLock<
    Mutex<HashMap<String, broadcast::Sender<ClaudeAccountProbeResult>>>,
> = OnceLock::new();
static CLAUDE_CANARY_CACHE: OnceLock<Mutex<HashMap<String, (Instant, ClaudeIsolationStatus)>>> =
    OnceLock::new();
static CLAUDE_CANARY_SEQ: AtomicU64 = AtomicU64::new(1);
static CLAUDE_STATUS_PROBE_COUNT: AtomicU64 = AtomicU64::new(0);
static CLAUDE_STATUS_COALESCED_COUNT: AtomicU64 = AtomicU64::new(0);
static CLAUDE_BILLING_COLLISION_BLOCKS: AtomicU64 = AtomicU64::new(0);
static CLAUDE_IDENTITY_MISMATCH_BLOCKS: AtomicU64 = AtomicU64::new(0);
static CLAUDE_STALE_ERROR_IGNORED_COUNT: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeVerificationState {
    Verified,
    Unverified,
    NeedsLogin,
    Unsupported,
}

impl ClaudeVerificationState {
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
pub enum ClaudeIsolationStatus {
    IsolatedVerified,
    HostShared,
    Unsupported,
    Unverified,
}

impl ClaudeIsolationStatus {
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
pub enum ClaudeIdentitySource {
    CliStatus,
    None,
}

impl ClaudeIdentitySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CliStatus => "cli_status",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeAuthFailureClass {
    CliAuthExpired,
    AuthCheckDelayed,
    NetworkError,
    OsKeychainLocked,
    AccountOrgMismatch,
    ApiKeyBillingCollision,
    OrgPolicyConflict,
    WorkspacePermissionDenied,
    ModelRestricted,
    SubscriptionLimitExhausted,
    UsageApiFailed,
    MultiLoginUnsupported,
    UnknownTransient,
}

impl ClaudeAuthFailureClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CliAuthExpired => "cli_auth_expired",
            Self::AuthCheckDelayed => "auth_check_delayed",
            Self::NetworkError => "network_error",
            Self::OsKeychainLocked => "os_keychain_locked",
            Self::AccountOrgMismatch => "account_org_mismatch",
            Self::ApiKeyBillingCollision => "api_key_billing_collision",
            Self::OrgPolicyConflict => "org_policy_conflict",
            Self::WorkspacePermissionDenied => "workspace_permission_denied",
            Self::ModelRestricted => "model_restricted",
            Self::SubscriptionLimitExhausted => "subscription_limit_exhausted",
            Self::UsageApiFailed => "usage_api_failed",
            Self::MultiLoginUnsupported => "multi_login_unsupported",
            Self::UnknownTransient => "unknown_transient",
        }
    }

    pub const fn clears_existing_login(self) -> bool {
        matches!(self, Self::CliAuthExpired)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeAuthStatus {
    pub logged_in: bool,
    pub auth_method: Option<String>,
    pub api_provider: Option<String>,
    pub api_key_source: Option<String>,
    pub subscription_type: Option<String>,
    pub email: Option<String>,
    pub org_id: Option<String>,
    pub org_name: Option<String>,
    pub account_id: Option<String>,
    pub config_directory: Option<String>,
    pub login_expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeAccountAuthRecord {
    pub account_id: String,
    pub auth_generation: u64,
    pub verification_state: ClaudeVerificationState,
    pub isolation_status: ClaudeIsolationStatus,
    pub identity_source: ClaudeIdentitySource,
    #[serde(default)]
    pub identity_subject_hash: Option<String>,
    #[serde(default)]
    pub identity_account_hash: Option<String>,
    #[serde(default)]
    pub identity_email_hash: Option<String>,
    #[serde(default)]
    pub identity_org_id: Option<String>,
    #[serde(default)]
    pub identity_org_name: Option<String>,
    #[serde(default)]
    pub subscription_type: Option<String>,
    #[serde(default)]
    pub config_dir_canonical: Option<String>,
    #[serde(default)]
    pub login_expires_at: Option<String>,
    pub last_checked_at: String,
    #[serde(default)]
    pub failure_class: Option<ClaudeAuthFailureClass>,
    #[serde(default)]
    pub expiring_soon: bool,
}

#[derive(Debug, Clone)]
pub struct ClaudeAccountProbeResult {
    pub snapshot: AccountProbeSnapshot,
    pub record: ClaudeAccountAuthRecord,
}

impl ClaudeAccountProbeResult {
    pub fn legacy_auth_state(&self) -> &str {
        &self.snapshot.auth_state
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeLogoutResult {
    pub account_id: String,
    pub auth_generation: u64,
    pub verification_state: ClaudeVerificationState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeLogoutError {
    Unsupported(String),
    NotInstalled(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeTurnPreflight {
    pub account_id: String,
    pub auth_generation: u64,
    pub verification_state: ClaudeVerificationState,
    pub isolation_status: ClaudeIsolationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudePreflightError {
    pub code: &'static str,
    pub message: String,
    pub failure_class: ClaudeAuthFailureClass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeStaleErrorDisposition {
    IgnoredStaleGeneration,
    PreservedNonExpiry,
    MarkedNeedsLogin,
    NoTrackedRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaudeAuthTelemetry {
    pub status_probe_count: u64,
    pub status_coalesced_count: u64,
    pub billing_collision_blocks: u64,
    pub identity_mismatch_blocks: u64,
    pub stale_error_ignored_count: u64,
    pub auto_send_count: u64,
}

pub fn claude_auth_telemetry_snapshot() -> ClaudeAuthTelemetry {
    ClaudeAuthTelemetry {
        status_probe_count: CLAUDE_STATUS_PROBE_COUNT.load(Ordering::Relaxed),
        status_coalesced_count: CLAUDE_STATUS_COALESCED_COUNT.load(Ordering::Relaxed),
        billing_collision_blocks: CLAUDE_BILLING_COLLISION_BLOCKS.load(Ordering::Relaxed),
        identity_mismatch_blocks: CLAUDE_IDENTITY_MISMATCH_BLOCKS.load(Ordering::Relaxed),
        stale_error_ignored_count: CLAUDE_STALE_ERROR_IGNORED_COUNT.load(Ordering::Relaxed),
        auto_send_count: 0,
    }
}

pub fn host_default_claude_account_value() -> Value {
    json!({
        "id": "default:claude",
        "providerKind": "claude",
        "authMode": "subscription_cli",
        "profileIsolation": "host_default",
        "enabled": true,
    })
}

pub fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

pub fn validate_claude_config_dir_value(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("CLAUDE_CONFIG_DIR 경로가 비어 있습니다".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("CLAUDE_CONFIG_DIR 경로에 제어 문자를 포함할 수 없습니다".to_string());
    }
    let path = PathBuf::from(trimmed);
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(
                "CLAUDE_CONFIG_DIR 경로에 상위 경로 이동(..)을 포함할 수 없습니다".to_string(),
            );
        }
    }
    Ok(path)
}

pub fn build_claude_login_command_payload(
    account_id: &str,
    validated_profile_dir: Option<&Path>,
    user_home_dir: &Path,
) -> Option<Value> {
    let desc = crate::providers::claude::ClaudeAdapter::DESCRIPTOR;
    let mut argv = Vec::with_capacity(1 + desc.setup.login_args.len());
    argv.push(desc.binary_name);
    argv.extend_from_slice(desc.setup.login_args);

    let env_key = desc.account_env.profile_dir.env_var_name();
    let mut env = BTreeMap::new();
    let mut env_keys = Vec::new();
    let (dir, isolated) = if let Some(pdir) = validated_profile_dir {
        let s = pdir.display().to_string();
        if validate_claude_config_dir_value(&s).is_err() {
            return None;
        }
        env.insert(env_key.to_string(), s.clone());
        env_keys.push(env_key.to_string());
        (s, true)
    } else {
        (user_home_dir.display().to_string(), false)
    };
    let env_remove = desc.account_env.subscription_removals(isolated);
    let unset_flags = env_remove
        .iter()
        .map(|key| format!("-u {key}"))
        .collect::<Vec<_>>()
        .join(" ");
    let shell_command = if isolated {
        format!(
            "env {unset_flags} {env_key}={} {}",
            shell_single_quote(&dir),
            desc.setup.login_command
        )
    } else {
        format!("env {unset_flags} {}", desc.setup.login_command)
    };
    Some(json!({
        "accountId": account_id,
        "command": desc.setup.login_command,
        "shellCommand": shell_command,
        "argv": argv,
        "envKeys": env_keys,
        "env": env,
        "envRemove": env_remove,
        "cwd": dir,
        "profileDir": dir,
    }))
}

fn non_empty_str_field(raw: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(val) = raw
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(val.to_string());
        }
    }
    None
}

pub fn parse_claude_auth_status(stdout: &str) -> Option<ClaudeAuthStatus> {
    let raw: Value = serde_json::from_str(stdout.trim()).ok()?;
    let logged_in = raw.get("loggedIn")?.as_bool()?;
    let auth_method = non_empty_str_field(&raw, &["authMethod"]);
    let api_provider = non_empty_str_field(&raw, &["apiProvider"]);
    let api_key_source = non_empty_str_field(&raw, &["apiKeySource"]);
    let subscription_type = non_empty_str_field(&raw, &["subscriptionType", "billingType"]);
    let email = non_empty_str_field(&raw, &["email", "accountEmail"]);
    let org_id = non_empty_str_field(&raw, &["orgId", "organizationId", "orgUuid"]);
    let org_name = non_empty_str_field(&raw, &["orgName", "organizationName"]);
    let account_id = non_empty_str_field(&raw, &["accountUuid", "accountId", "userId"]);
    let config_directory = non_empty_str_field(&raw, &["configDirectory", "configDir"]);
    let login_expires_at = raw
        .get("loginExpiresAt")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc).to_rfc3339());
    Some(ClaudeAuthStatus {
        logged_in,
        auth_method,
        api_provider,
        api_key_source,
        subscription_type,
        email,
        org_id,
        org_name,
        account_id,
        config_directory,
        login_expires_at,
    })
}

fn sha256_prefixed(prefix: &str, value: &str) -> String {
    let canonical = format!("{prefix}:{}", value.trim().to_ascii_lowercase());
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

pub fn is_email_subject(subject: &str, email: Option<&str>) -> bool {
    email.is_some_and(|email| sha256_prefixed("email", email) == subject)
}

fn compute_identity_hashes(
    status: &ClaudeAuthStatus,
) -> (Option<String>, Option<String>, Option<String>) {
    let account_hash = status
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|v| sha256_prefixed("acct", v));
    let email_hash = status
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|v| sha256_prefixed("email", v));
    let subject_hash = account_hash.clone().or_else(|| email_hash.clone());
    (subject_hash, account_hash, email_hash)
}

pub(crate) fn redact_claude_status_error(run: &CommandRun) -> String {
    if run.timed_out {
        return "Claude Code 로그인 상태 확인 시간이 초과되었습니다".to_string();
    }
    if run.spawn_error.is_some() {
        return "Claude Code 상태 확인 명령을 실행하지 못했습니다".to_string();
    }
    match run.code {
        Some(code) => format!("Claude Code 로그인 상태를 확인할 수 없습니다 (종료 코드 {code})"),
        None => "Claude Code 로그인 상태를 확인할 수 없습니다".to_string(),
    }
}

pub fn check_claude_status_billing_boundary(
    status: &ClaudeAuthStatus,
) -> Result<(), ClaudeAuthFailureClass> {
    if let Some(source) = status.api_key_source.as_deref()
        && !source.eq_ignore_ascii_case("none")
    {
        return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
    }
    if let Some(provider) = status.api_provider.as_deref()
        && !provider.eq_ignore_ascii_case("firstParty")
    {
        return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
    }
    if let Some(method) = status.auth_method.as_deref() {
        let lower = method.trim().to_ascii_lowercase();
        if BLOCKED_BILLING_AUTH_METHODS.contains(&lower.as_str()) {
            return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
        }
        if status.logged_in
            && !ALLOWED_SUBSCRIPTION_AUTH_METHODS.contains(&lower.as_str())
            && lower != "none"
        {
            return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
        }
    } else if status.logged_in
        && status.email.is_none()
        && status.account_id.is_none()
        && status.subscription_type.is_none()
    {
        return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
    }
    Ok(())
}

fn check_single_settings_file_policy(
    path: &Path,
    expected_org_id: Option<&str>,
) -> Result<(), ClaudeAuthFailureClass> {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(_) => return Ok(()),
    };
    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return Ok(()),
    };
    if parsed
        .get("apiKeyHelper")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
    }
    if parsed
        .get("forceLoginMethod")
        .and_then(Value::as_str)
        .is_some_and(|s| {
            let lower = s.trim().to_ascii_lowercase();
            lower == "console" || lower == "api_key" || lower == "apikey"
        })
    {
        return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
    }
    if let Some(env_obj) = parsed.get("env").and_then(Value::as_object) {
        for key in CLAUDE_SUBSCRIPTION_BLOCKED_ENV_VARS {
            if let Some(val) = env_obj.get(*key) {
                let active = match val {
                    Value::String(s) => {
                        let t = s.trim();
                        !t.is_empty() && t != "0" && !t.eq_ignore_ascii_case("false")
                    }
                    Value::Bool(b) => *b,
                    Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
                    Value::Null | Value::Array(_) | Value::Object(_) => false,
                };
                if active {
                    return Err(ClaudeAuthFailureClass::ApiKeyBillingCollision);
                }
            }
        }
    }
    if let Some(forced_org) = parsed
        .get("forceLoginOrgUUID")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(bound_org) = expected_org_id.map(str::trim).filter(|s| !s.is_empty())
        && !bound_org.eq_ignore_ascii_case(forced_org)
    {
        return Err(ClaudeAuthFailureClass::OrgPolicyConflict);
    }
    Ok(())
}

pub fn check_claude_config_dir_policy(
    config_dir: &Path,
    expected_org_id: Option<&str>,
) -> Result<(), ClaudeAuthFailureClass> {
    for name in ["settings.json", "settings.local.json"] {
        check_single_settings_file_policy(&config_dir.join(name), expected_org_id)?;
    }
    Ok(())
}

pub fn check_claude_project_settings_policy(
    session_cwd: &Path,
    expected_org_id: Option<&str>,
) -> Result<(), ClaudeAuthFailureClass> {
    let mut cursor = Some(session_cwd);
    let mut depth = 0usize;
    while let Some(dir) = cursor {
        if depth >= MAX_PROJECT_SETTINGS_ANCESTOR_DEPTH {
            break;
        }
        let dot_claude = dir.join(".claude");
        if dot_claude.is_dir() {
            check_claude_config_dir_policy(&dot_claude, expected_org_id)?;
        }
        if dir.join(".git").exists() {
            break;
        }
        cursor = dir.parent();
        depth += 1;
    }
    Ok(())
}

pub fn enforce_claude_subscription_spawn_boundary(
    env: &mut BTreeMap<String, String>,
    env_remove: &mut Vec<String>,
    effective_config_dir: Option<&Path>,
    session_cwd: Option<&Path>,
) -> Result<(), String> {
    let explicit_api_key = env
        .get("ANTHROPIC_API_KEY")
        .is_some_and(|v| !v.trim().is_empty());
    if explicit_api_key {
        return Ok(());
    }
    let isolated = env.contains_key("CLAUDE_CONFIG_DIR");
    let spec: AccountEnvSpec = crate::providers::claude::ClaudeAdapter::DESCRIPTOR.account_env;
    for key in spec.subscription_removals(isolated) {
        env.remove(&key);
        if !env_remove.iter().any(|existing| existing == &key) {
            env_remove.push(key);
        }
    }
    let fallback_home_claude = if effective_config_dir.is_none() {
        env.get("HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .map(|h| h.join(".claude"))
    } else {
        None
    };
    let resolved_cfg_dir = effective_config_dir.or(fallback_home_claude.as_deref());
    if let Some(cfg_dir) = resolved_cfg_dir
        && let Err(failure) = check_claude_config_dir_policy(cfg_dir, None)
    {
        if failure == ClaudeAuthFailureClass::ApiKeyBillingCollision {
            CLAUDE_BILLING_COLLISION_BLOCKS.fetch_add(1, Ordering::Relaxed);
        }
        return Err(failure_message(failure));
    }
    if let Some(cwd) = session_cwd
        && let Err(failure) = check_claude_project_settings_policy(cwd, None)
    {
        if failure == ClaudeAuthFailureClass::ApiKeyBillingCollision {
            CLAUDE_BILLING_COLLISION_BLOCKS.fetch_add(1, Ordering::Relaxed);
        }
        return Err(failure_message(failure));
    }
    Ok(())
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let h = haystack.to_ascii_lowercase();
    h.contains(&needle.to_ascii_lowercase())
}

pub(crate) fn classify_claude_non_json_failure(run: &CommandRun) -> ClaudeAuthFailureClass {
    if run.timed_out {
        return ClaudeAuthFailureClass::AuthCheckDelayed;
    }
    let combined = format!("{}\n{}", run.stdout, run.stderr);
    let trimmed = combined.trim();
    if trimmed.is_empty() {
        return ClaudeAuthFailureClass::UnknownTransient;
    }
    if contains_ascii_ci(trimmed, "keychain")
        || contains_ascii_ci(trimmed, "user interaction is not allowed")
        || contains_ascii_ci(trimmed, "errsecinteractionnotallowed")
        || contains_ascii_ci(trimmed, "keyring locked")
        || contains_ascii_ci(trimmed, "secret service")
    {
        return ClaudeAuthFailureClass::OsKeychainLocked;
    }
    if contains_ascii_ci(trimmed, "rate limit")
        || contains_ascii_ci(trimmed, "rate_limit")
        || contains_ascii_ci(trimmed, "too many requests")
        || contains_ascii_ci(trimmed, "usage limit")
        || contains_ascii_ci(trimmed, "http 429")
        || contains_ascii_ci(trimmed, "status 429")
    {
        return ClaudeAuthFailureClass::SubscriptionLimitExhausted;
    }
    if contains_ascii_ci(trimmed, "organization")
        && (contains_ascii_ci(trimmed, "policy")
            || contains_ascii_ci(trimmed, "restricted")
            || contains_ascii_ci(trimmed, "mismatch")
            || contains_ascii_ci(trimmed, "not allowed"))
    {
        return ClaudeAuthFailureClass::OrgPolicyConflict;
    }
    if contains_ascii_ci(trimmed, "model")
        && (contains_ascii_ci(trimmed, "not available")
            || contains_ascii_ci(trimmed, "unsupported")
            || contains_ascii_ci(trimmed, "not allowed")
            || contains_ascii_ci(trimmed, "restricted"))
    {
        return ClaudeAuthFailureClass::ModelRestricted;
    }
    if contains_ascii_ci(trimmed, "permission denied")
        || contains_ascii_ci(trimmed, "permission_error")
        || contains_ascii_ci(trimmed, "forbidden")
        || contains_ascii_ci(trimmed, "http 403")
        || contains_ascii_ci(trimmed, "status 403")
        || (contains_ascii_ci(trimmed, "workspace") && contains_ascii_ci(trimmed, "permission"))
    {
        return ClaudeAuthFailureClass::WorkspacePermissionDenied;
    }
    if contains_ascii_ci(trimmed, "usage")
        && (contains_ascii_ci(trimmed, "failed")
            || contains_ascii_ci(trimmed, "unavailable")
            || contains_ascii_ci(trimmed, "error"))
    {
        return ClaudeAuthFailureClass::UsageApiFailed;
    }
    if contains_ascii_ci(trimmed, "econnrefused")
        || contains_ascii_ci(trimmed, "econnreset")
        || contains_ascii_ci(trimmed, "etimedout")
        || contains_ascii_ci(trimmed, "enotfound")
        || contains_ascii_ci(trimmed, "offline")
        || contains_ascii_ci(trimmed, "network")
        || contains_ascii_ci(trimmed, "dns")
        || contains_ascii_ci(trimmed, "fetch failed")
        || contains_ascii_ci(trimmed, "service unavailable")
        || contains_ascii_ci(trimmed, "bad gateway")
        || contains_ascii_ci(trimmed, "http 502")
        || contains_ascii_ci(trimmed, "http 503")
        || contains_ascii_ci(trimmed, "http 504")
    {
        return ClaudeAuthFailureClass::NetworkError;
    }
    if contains_ascii_ci(trimmed, "not logged in")
        || contains_ascii_ci(trimmed, "logged out")
        || contains_ascii_ci(trimmed, "login required")
        || contains_ascii_ci(trimmed, "please login")
        || contains_ascii_ci(trimmed, "please log in")
        || contains_ascii_ci(trimmed, "claude auth login")
        || contains_ascii_ci(trimmed, "claude login")
        || contains_ascii_ci(trimmed, "unauthenticated")
        || contains_ascii_ci(trimmed, "auth expired")
        || contains_ascii_ci(trimmed, "token expired")
        || contains_ascii_ci(trimmed, "session expired")
        || contains_ascii_ci(trimmed, "invalid_grant")
        || (contains_ascii_ci(trimmed, "refresh token") && contains_ascii_ci(trimmed, "revoked"))
    {
        return ClaudeAuthFailureClass::CliAuthExpired;
    }
    ClaudeAuthFailureClass::UnknownTransient
}

fn contains_http_status_code(message: &str, code: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let needle = code.as_bytes();
    for (idx, window) in bytes.windows(needle.len()).enumerate() {
        if window != needle {
            continue;
        }
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_idx = idx + needle.len();
        let right_ok = right_idx == bytes.len() || !bytes[right_idx].is_ascii_alphanumeric();
        if !left_ok || !right_ok {
            continue;
        }
        let prefix = lower[..idx].trim_end();
        if prefix.ends_with("http")
            || prefix.ends_with("status")
            || prefix.ends_with("status:")
            || prefix.ends_with("code")
            || prefix.ends_with("code:")
            || prefix.ends_with("error")
            || prefix.ends_with("error:")
        {
            return true;
        }
    }
    false
}

pub fn classify_claude_turn_error(
    code: &str,
    message: &str,
    status_code: Option<i64>,
) -> ClaudeAuthFailureClass {
    let inferred_status = status_code.or_else(|| {
        if contains_http_status_code(message, "403") {
            Some(403)
        } else if contains_http_status_code(message, "429") {
            Some(429)
        } else if contains_http_status_code(message, "401") {
            Some(401)
        } else {
            None
        }
    });
    if code == "usage_limit_reached" || inferred_status == Some(429) {
        return ClaudeAuthFailureClass::SubscriptionLimitExhausted;
    }
    if code == "unsupported_model" || code == "model_not_allowed" {
        return ClaudeAuthFailureClass::ModelRestricted;
    }
    if inferred_status == Some(403)
        || contains_ascii_ci(message, "permission_error")
        || contains_ascii_ci(message, "permission denied")
    {
        return ClaudeAuthFailureClass::WorkspacePermissionDenied;
    }
    let synthetic = CommandRun {
        code: Some(1),
        stdout: String::new(),
        stderr: message.to_string(),
        timed_out: contains_ascii_ci(message, "timed out") || contains_ascii_ci(message, "timeout"),
        spawn_error: None,
    };
    let classified = classify_claude_non_json_failure(&synthetic);
    if classified != ClaudeAuthFailureClass::UnknownTransient {
        return classified;
    }
    if code == "auth_required" && inferred_status == Some(401) {
        return ClaudeAuthFailureClass::CliAuthExpired;
    }
    ClaudeAuthFailureClass::UnknownTransient
}

fn failure_message(class: ClaudeAuthFailureClass) -> String {
    match class {
        ClaudeAuthFailureClass::CliAuthExpired => {
            "Claude Code 로그인이 필요합니다. `claude auth login`으로 다시 로그인하세요".to_string()
        }
        ClaudeAuthFailureClass::AuthCheckDelayed => {
            "Claude Code 로그인 상태 확인 시간이 초과되었습니다".to_string()
        }
        ClaudeAuthFailureClass::NetworkError => {
            "네트워크 오류로 Claude Code 로그인 상태를 확인할 수 없습니다. 기존 로그인은 유지됩니다"
                .to_string()
        }
        ClaudeAuthFailureClass::OsKeychainLocked => {
            "OS 키체인이 잠겨 있어 Claude Code 로그인 상태를 확인할 수 없습니다".to_string()
        }
        ClaudeAuthFailureClass::AccountOrgMismatch => {
            "Claude Code 로그인 계정 또는 조직이 이 프로필에 등록된 계정과 일치하지 않습니다"
                .to_string()
        }
        ClaudeAuthFailureClass::ApiKeyBillingCollision => {
            "구독 계정 실행이 API 키 또는 다른 과금 경로로 전환될 수 있어 발송 전에 중단했습니다"
                .to_string()
        }
        ClaudeAuthFailureClass::OrgPolicyConflict => {
            "Claude Code 조직 인증 정책과 선택한 계정의 조직이 일치하지 않아 발송 전에 중단했습니다"
                .to_string()
        }
        ClaudeAuthFailureClass::WorkspacePermissionDenied => {
            "작업 권한이 거부되었습니다. 로그인 만료가 아니므로 기존 로그인을 유지합니다"
                .to_string()
        }
        ClaudeAuthFailureClass::ModelRestricted => {
            "선택한 모델이 현재 Claude 계정 또는 조직에서 제한되었습니다".to_string()
        }
        ClaudeAuthFailureClass::SubscriptionLimitExhausted => {
            "Claude 구독 사용 한도에 도달했습니다".to_string()
        }
        ClaudeAuthFailureClass::UsageApiFailed => {
            "사용량 조회에 실패했습니다. 기존 로그인은 유지됩니다".to_string()
        }
        ClaudeAuthFailureClass::MultiLoginUnsupported => {
            "시스템 자격 증명 저장소가 공유되어 프로필별 Claude 다중 로그인 격리를 보장할 수 없습니다"
                .to_string()
        }
        ClaudeAuthFailureClass::UnknownTransient => {
            "일시적인 오류로 Claude Code 로그인 상태를 확인할 수 없습니다. 기존 로그인은 유지됩니다"
                .to_string()
        }
    }
}

fn canonicalize_or_normalize(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn paths_match(a: &Path, b: &Path) -> bool {
    let ca = canonicalize_or_normalize(a);
    let cb = canonicalize_or_normalize(b);
    ca == cb
}

fn write_private_auth_store(data_dir: &Path, map: &BTreeMap<String, ClaudeAccountAuthRecord>) {
    let Ok(encoded) = serde_json::to_vec_pretty(map) else {
        return;
    };
    let _ = fs::create_dir_all(data_dir);
    let target = data_dir.join(CLAUDE_AUTH_STATE_FILE_NAME);
    let nonce = CLAUDE_CANARY_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = data_dir.join(format!(
        ".{}.{}.{}.tmp",
        CLAUDE_AUTH_STATE_FILE_NAME,
        std::process::id(),
        nonce
    ));
    if fs::write(&tmp, &encoded).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

fn read_claude_auth_store_unlocked(data_dir: &Path) -> BTreeMap<String, ClaudeAccountAuthRecord> {
    let file = data_dir.join(CLAUDE_AUTH_STATE_FILE_NAME);
    match fs::read_to_string(&file) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => BTreeMap::new(),
    }
}

pub fn read_claude_auth_store(data_dir: &Path) -> BTreeMap<String, ClaudeAccountAuthRecord> {
    let _guard = CLAUDE_AUTH_STORE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    read_claude_auth_store_unlocked(data_dir)
}

pub fn get_claude_account_auth_record(
    data_dir: &Path,
    account_id: &str,
) -> Option<ClaudeAccountAuthRecord> {
    let _guard = CLAUDE_AUTH_STORE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    read_claude_auth_store_unlocked(data_dir).remove(account_id)
}

pub fn current_claude_auth_generation(data_dir: &Path, account_id: &str) -> u64 {
    get_claude_account_auth_record(data_dir, account_id)
        .map(|rec| rec.auth_generation)
        .unwrap_or(0)
}

fn persist_claude_auth_record_cas_status(
    data_dir: &Path,
    expected_prev_gen: u64,
    record: ClaudeAccountAuthRecord,
) -> (ClaudeAccountAuthRecord, bool) {
    let _guard = CLAUDE_AUTH_STORE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_claude_auth_store_unlocked(data_dir);
    if let Some(latest) = map.get(&record.account_id)
        && latest.auth_generation > expected_prev_gen
    {
        return (latest.clone(), false);
    }
    map.insert(record.account_id.clone(), record.clone());
    write_private_auth_store(data_dir, &map);
    (record, true)
}

fn persist_claude_auth_record_cas(
    data_dir: &Path,
    expected_prev_gen: u64,
    record: ClaudeAccountAuthRecord,
) -> ClaudeAccountAuthRecord {
    persist_claude_auth_record_cas_status(data_dir, expected_prev_gen, record).0
}

pub fn remove_claude_auth_record(data_dir: &Path, account_id: &str) {
    let _guard = CLAUDE_AUTH_STORE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_claude_auth_store_unlocked(data_dir);
    if map.remove(account_id).is_some() {
        write_private_auth_store(data_dir, &map);
    }
}

struct CanaryDirGuard(PathBuf);

impl Drop for CanaryDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn create_isolation_canary_dir(data_dir: &Path) -> Option<CanaryDirGuard> {
    let seq = CLAUDE_CANARY_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = data_dir.join(format!(
        ".claude-isolation-canary-{}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    Some(CanaryDirGuard(dir))
}

fn has_canonical_dir_collision(data_dir: &Path, account_id: &str, canonical_dir: &str) -> bool {
    let _guard = CLAUDE_AUTH_STORE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let map = read_claude_auth_store_unlocked(data_dir);
    map.iter().any(|(other_id, rec)| {
        other_id != account_id && rec.config_dir_canonical.as_deref() == Some(canonical_dir)
    })
}

fn canary_cache_key(bin: &Path, home: &Path) -> String {
    let fp = claude_binary_fingerprint(bin);
    format!("{fp:?}::{}", canonicalize_or_normalize(home).display())
}

fn cached_canary_isolation(bin: &Path, home: &Path) -> Option<ClaudeIsolationStatus> {
    let key = canary_cache_key(bin, home);
    let map = CLAUDE_CANARY_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let (at, status) = map.get(&key)?;
    if at.elapsed() <= CANARY_CACHE_TTL && *status == ClaudeIsolationStatus::IsolatedVerified {
        Some(*status)
    } else {
        None
    }
}

fn store_canary_isolation(bin: &Path, home: &Path, status: ClaudeIsolationStatus) {
    let key = canary_cache_key(bin, home);
    let mut map = CLAUDE_CANARY_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    if status == ClaudeIsolationStatus::IsolatedVerified {
        map.insert(key, (Instant::now(), status));
    } else {
        map.remove(&key);
    }
}

async fn verify_isolated_config_dir(
    bin: &Path,
    env: &SetupProbeEnv,
    data_dir: &Path,
    account_id: &str,
    expected_dir: &Path,
    target_status: Option<&ClaudeAuthStatus>,
    force_canary_recheck: bool,
) -> ClaudeIsolationStatus {
    let canonical = canonicalize_or_normalize(expected_dir);
    let canonical_str = canonical.display().to_string();
    if has_canonical_dir_collision(data_dir, account_id, &canonical_str) {
        return ClaudeIsolationStatus::Unsupported;
    }
    if let Some(reported_dir) = target_status.and_then(|s| s.config_directory.as_deref()) {
        let reported_path = Path::new(reported_dir);
        if !paths_match(reported_path, expected_dir) {
            store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::Unsupported);
            return ClaudeIsolationStatus::Unsupported;
        }
    }
    if !force_canary_recheck && let Some(cached) = cached_canary_isolation(bin, &env.home) {
        return cached;
    }
    let Some(canary) = create_isolation_canary_dir(data_dir) else {
        store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::Unverified);
        return ClaudeIsolationStatus::Unverified;
    };
    let mut canary_env = BTreeMap::new();
    canary_env.insert(
        ProfileDirEnv::ClaudeConfigDir.env_var_name().to_string(),
        canary.0.display().to_string(),
    );
    let env_remove = crate::providers::claude::ClaudeAdapter::DESCRIPTOR
        .account_env
        .subscription_removals(true);
    let canary_run = run_account_cli_command(
        bin,
        CLAUDE_OFFICIAL_STATUS_ARGS,
        env,
        &canary_env,
        &env_remove,
        ProfileDirEnv::ClaudeConfigDir.env_var_name(),
    )
    .await;
    if canary_run.timed_out || canary_run.spawn_error.is_some() {
        store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::Unverified);
        return ClaudeIsolationStatus::Unverified;
    }
    let Some(canary_status) = parse_claude_auth_status(&canary_run.stdout) else {
        store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::Unverified);
        return ClaudeIsolationStatus::Unverified;
    };
    if let Some(reported_canary) = canary_status.config_directory.as_deref()
        && !paths_match(Path::new(reported_canary), &canary.0)
    {
        store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::Unsupported);
        return ClaudeIsolationStatus::Unsupported;
    }
    if canary_status.logged_in && check_claude_status_billing_boundary(&canary_status).is_ok() {
        store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::Unsupported);
        return ClaudeIsolationStatus::Unsupported;
    }
    if !canary_status.logged_in {
        store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::IsolatedVerified);
        return ClaudeIsolationStatus::IsolatedVerified;
    }
    store_canary_isolation(bin, &env.home, ClaudeIsolationStatus::Unverified);
    ClaudeIsolationStatus::Unverified
}

fn resolve_claude_account_profile_dir(
    data_dir: &Path,
    account: &Value,
) -> Result<(bool, Option<PathBuf>), String> {
    let isolated = account.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
    if !isolated {
        return Ok((false, None));
    }
    let raw = account
        .get("profileDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "격리된 Claude 프로필 경로가 누락되었습니다".to_string())?;
    let validated = validate_claude_config_dir_value(raw)?;
    let resolved = if validated.is_absolute() {
        validated
    } else {
        data_dir.join(validated)
    };
    fs::create_dir_all(&resolved)
        .map_err(|_| "격리된 Claude 프로필 디렉터리를 준비하지 못했습니다".to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&resolved, fs::Permissions::from_mode(0o700));
    }
    Ok((true, Some(resolved)))
}

fn build_claude_probe_env(
    data_dir: &Path,
    isolated: bool,
    profile_dir: Option<&Path>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let spec = crate::providers::claude::ClaudeAdapter::DESCRIPTOR.account_env;
    let dir_str = profile_dir.map(|p| p.display().to_string());
    let extra_env = resolve_account_env_for_spec(spec, data_dir, dir_str.as_deref());
    let env_remove = spec.subscription_removals(isolated);
    (extra_env, env_remove)
}

fn inflight_key(data_dir: &Path, account_id: &str, force_canary_recheck: bool) -> String {
    let canonical = canonicalize_or_normalize(data_dir);
    let tier = if force_canary_recheck {
        "force"
    } else {
        "cached"
    };
    format!("{}::{account_id}::{tier}", canonical.display())
}

struct InflightSlotGuard {
    key: String,
    tx: Option<broadcast::Sender<ClaudeAccountProbeResult>>,
}

impl InflightSlotGuard {
    pub fn finish(mut self, result: ClaudeAccountProbeResult) {
        self.remove_slot();
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(result);
        }
    }

    fn remove_slot(&self) {
        let mut map = CLAUDE_PROBE_INFLIGHT
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        map.remove(&self.key);
    }
}

impl Drop for InflightSlotGuard {
    fn drop(&mut self) {
        if self.tx.is_some() {
            self.remove_slot();
            self.tx.take();
        }
    }
}

pub async fn probe_claude_subscription_account(
    account: &Value,
    data_dir: &Path,
    env: &SetupProbeEnv,
) -> ClaudeAccountProbeResult {
    probe_claude_subscription_account_with_options(account, data_dir, env, true).await
}

async fn probe_claude_subscription_account_with_options(
    account: &Value,
    data_dir: &Path,
    env: &SetupProbeEnv,
    force_canary_recheck: bool,
) -> ClaudeAccountProbeResult {
    let account_id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("default:claude")
        .to_string();
    let key = inflight_key(data_dir, &account_id, force_canary_recheck);
    let follower_wait = env
        .command_timeout
        .saturating_mul(2)
        .max(Duration::from_secs(10));

    for _ in 0..2 {
        let (leader_guard, follower_rx) = {
            let mut map = CLAUDE_PROBE_INFLIGHT
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if let Some(existing_tx) = map.get(&key) {
                CLAUDE_STATUS_COALESCED_COUNT.fetch_add(1, Ordering::Relaxed);
                (None, Some(existing_tx.subscribe()))
            } else {
                let (tx, _) = broadcast::channel(4);
                map.insert(key.clone(), tx.clone());
                (
                    Some(InflightSlotGuard {
                        key: key.clone(),
                        tx: Some(tx),
                    }),
                    None,
                )
            }
        };

        if let Some(mut rx) = follower_rx {
            if let Ok(Ok(shared)) = tokio::time::timeout(follower_wait, rx.recv()).await {
                return shared;
            }
            continue;
        }

        let result = probe_claude_subscription_account_inner(
            account,
            &account_id,
            data_dir,
            env,
            force_canary_recheck,
        )
        .await;
        if let Some(guard) = leader_guard {
            guard.finish(result.clone());
        }
        return result;
    }

    probe_claude_subscription_account_inner(
        account,
        &account_id,
        data_dir,
        env,
        force_canary_recheck,
    )
    .await
}

fn snapshot_from_record_if_superseded(
    record: &ClaudeAccountAuthRecord,
    fallback: AccountProbeSnapshot,
    expected_prev_gen: u64,
) -> AccountProbeSnapshot {
    if record.auth_generation <= expected_prev_gen {
        return fallback;
    }
    match record.verification_state {
        ClaudeVerificationState::NeedsLogin => AccountProbeSnapshot::needs_login(
            None,
            record.login_expires_at.clone(),
            failure_message(ClaudeAuthFailureClass::CliAuthExpired),
        ),
        ClaudeVerificationState::Verified => AccountProbeSnapshot {
            auth_state: if record.expiring_soon {
                "expiring".to_string()
            } else {
                "ready".to_string()
            },
            account_email: None,
            login_expires_at: record.login_expires_at.clone(),
            last_checked_at: record.last_checked_at.clone(),
            error_message: None,
            quota_status: None,
            ..AccountProbeSnapshot::default()
        },
        ClaudeVerificationState::Unverified | ClaudeVerificationState::Unsupported => {
            AccountProbeSnapshot::error(failure_message(
                record
                    .failure_class
                    .unwrap_or(ClaudeAuthFailureClass::UnknownTransient),
            ))
        }
    }
}

async fn probe_claude_subscription_account_inner(
    account: &Value,
    account_id: &str,
    data_dir: &Path,
    env: &SetupProbeEnv,
    force_canary_recheck: bool,
) -> ClaudeAccountProbeResult {
    let prev = get_claude_account_auth_record(data_dir, account_id);
    let prev_gen = prev.as_ref().map(|r| r.auth_generation).unwrap_or(0);
    let desc = crate::providers::claude::ClaudeAdapter::DESCRIPTOR;
    let Some(bin) = find_executable(desc.binary_name, env) else {
        let record = ClaudeAccountAuthRecord {
            account_id: account_id.to_string(),
            auth_generation: prev_gen,
            verification_state: ClaudeVerificationState::Unverified,
            isolation_status: ClaudeIsolationStatus::Unverified,
            identity_source: ClaudeIdentitySource::None,
            identity_subject_hash: prev.as_ref().and_then(|r| r.identity_subject_hash.clone()),
            identity_account_hash: prev.as_ref().and_then(|r| r.identity_account_hash.clone()),
            identity_email_hash: prev.as_ref().and_then(|r| r.identity_email_hash.clone()),
            identity_org_id: prev.as_ref().and_then(|r| r.identity_org_id.clone()),
            identity_org_name: prev.as_ref().and_then(|r| r.identity_org_name.clone()),
            subscription_type: prev.as_ref().and_then(|r| r.subscription_type.clone()),
            config_dir_canonical: prev.as_ref().and_then(|r| r.config_dir_canonical.clone()),
            login_expires_at: prev.as_ref().and_then(|r| r.login_expires_at.clone()),
            last_checked_at: now_iso(),
            failure_class: Some(ClaudeAuthFailureClass::UnknownTransient),
            expiring_soon: false,
        };
        let snapshot = AccountProbeSnapshot::not_connected(Some(format!(
            "{} CLI가 설치되지 않았습니다",
            desc.display_name
        )));
        return ClaudeAccountProbeResult { snapshot, record };
    };

    let (isolated, profile_dir) = match resolve_claude_account_profile_dir(data_dir, account) {
        Ok(pair) => pair,
        Err(msg) => {
            let candidate = ClaudeAccountAuthRecord {
                account_id: account_id.to_string(),
                auth_generation: prev_gen,
                verification_state: ClaudeVerificationState::Unverified,
                isolation_status: ClaudeIsolationStatus::Unsupported,
                identity_source: ClaudeIdentitySource::None,
                identity_subject_hash: prev.as_ref().and_then(|r| r.identity_subject_hash.clone()),
                identity_account_hash: prev.as_ref().and_then(|r| r.identity_account_hash.clone()),
                identity_email_hash: prev.as_ref().and_then(|r| r.identity_email_hash.clone()),
                identity_org_id: prev.as_ref().and_then(|r| r.identity_org_id.clone()),
                identity_org_name: prev.as_ref().and_then(|r| r.identity_org_name.clone()),
                subscription_type: prev.as_ref().and_then(|r| r.subscription_type.clone()),
                config_dir_canonical: None,
                login_expires_at: prev.as_ref().and_then(|r| r.login_expires_at.clone()),
                last_checked_at: now_iso(),
                failure_class: Some(ClaudeAuthFailureClass::MultiLoginUnsupported),
                expiring_soon: false,
            };
            let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
            let snapshot = snapshot_from_record_if_superseded(
                &record,
                AccountProbeSnapshot::error(msg),
                prev_gen,
            );
            return ClaudeAccountProbeResult { snapshot, record };
        }
    };

    let expected_org = prev.as_ref().and_then(|r| r.identity_org_id.as_deref());
    let probe_profile_dir = profile_dir.as_deref().or_else(|| {
        (!isolated)
            .then_some(env.claude_config_dir_override.as_deref())
            .flatten()
    });
    let effective_cfg_dir = probe_profile_dir.map(PathBuf::from).or_else(|| {
        if isolated_bin_dir_from_env().is_none() && env.use_enriched_home_dirs {
            std::env::var("CLAUDE_CONFIG_DIR")
                .ok()
                .map(PathBuf::from)
                .or_else(|| Some(env.home.join(".claude")))
        } else {
            Some(env.home.join(".claude"))
        }
    });
    if let Some(ref cfg_dir) = effective_cfg_dir
        && let Err(failure) = check_claude_config_dir_policy(cfg_dir, expected_org)
    {
        if failure == ClaudeAuthFailureClass::ApiKeyBillingCollision {
            CLAUDE_BILLING_COLLISION_BLOCKS.fetch_add(1, Ordering::Relaxed);
        }
        let msg = failure_message(failure);
        let candidate = ClaudeAccountAuthRecord {
            account_id: account_id.to_string(),
            auth_generation: prev_gen,
            verification_state: ClaudeVerificationState::Unverified,
            isolation_status: prev
                .as_ref()
                .map(|r| r.isolation_status)
                .unwrap_or(ClaudeIsolationStatus::Unverified),
            identity_source: ClaudeIdentitySource::None,
            identity_subject_hash: prev.as_ref().and_then(|r| r.identity_subject_hash.clone()),
            identity_account_hash: prev.as_ref().and_then(|r| r.identity_account_hash.clone()),
            identity_email_hash: prev.as_ref().and_then(|r| r.identity_email_hash.clone()),
            identity_org_id: prev.as_ref().and_then(|r| r.identity_org_id.clone()),
            identity_org_name: prev.as_ref().and_then(|r| r.identity_org_name.clone()),
            subscription_type: prev.as_ref().and_then(|r| r.subscription_type.clone()),
            config_dir_canonical: profile_dir
                .as_deref()
                .map(|p| canonicalize_or_normalize(p).display().to_string()),
            login_expires_at: prev.as_ref().and_then(|r| r.login_expires_at.clone()),
            last_checked_at: now_iso(),
            failure_class: Some(failure),
            expiring_soon: false,
        };
        let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
        let snapshot =
            snapshot_from_record_if_superseded(&record, AccountProbeSnapshot::error(msg), prev_gen);
        return ClaudeAccountProbeResult { snapshot, record };
    }

    let (extra_env, env_remove) = build_claude_probe_env(data_dir, isolated, probe_profile_dir);
    CLAUDE_STATUS_PROBE_COUNT.fetch_add(1, Ordering::Relaxed);
    let run = run_account_cli_command(
        &bin,
        CLAUDE_OFFICIAL_STATUS_ARGS,
        env,
        &extra_env,
        &env_remove,
        ProfileDirEnv::ClaudeConfigDir.env_var_name(),
    )
    .await;

    if run.timed_out {
        let msg = failure_message(ClaudeAuthFailureClass::AuthCheckDelayed);
        let candidate = preserve_existing_identity_on_transient(
            account_id,
            prev.as_ref(),
            profile_dir.as_deref(),
            ClaudeAuthFailureClass::AuthCheckDelayed,
        );
        let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
        let snapshot =
            snapshot_from_record_if_superseded(&record, AccountProbeSnapshot::error(msg), prev_gen);
        return ClaudeAccountProbeResult { snapshot, record };
    }

    if run.spawn_error.is_some() {
        let msg = redact_claude_status_error(&run);
        let candidate = preserve_existing_identity_on_transient(
            account_id,
            prev.as_ref(),
            profile_dir.as_deref(),
            ClaudeAuthFailureClass::UnknownTransient,
        );
        let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
        let snapshot =
            snapshot_from_record_if_superseded(&record, AccountProbeSnapshot::error(msg), prev_gen);
        return ClaudeAccountProbeResult { snapshot, record };
    }

    if let Some(status) = parse_claude_auth_status(&run.stdout) {
        let isolation_status = if isolated {
            if let Some(ref pdir) = profile_dir {
                verify_isolated_config_dir(
                    &bin,
                    env,
                    data_dir,
                    account_id,
                    pdir,
                    Some(&status),
                    force_canary_recheck,
                )
                .await
            } else {
                ClaudeIsolationStatus::Unsupported
            }
        } else {
            ClaudeIsolationStatus::HostShared
        };

        if isolated && isolation_status == ClaudeIsolationStatus::Unsupported {
            let msg = failure_message(ClaudeAuthFailureClass::MultiLoginUnsupported);
            let candidate = ClaudeAccountAuthRecord {
                account_id: account_id.to_string(),
                auth_generation: prev_gen,
                verification_state: ClaudeVerificationState::Unsupported,
                isolation_status,
                identity_source: ClaudeIdentitySource::CliStatus,
                identity_subject_hash: prev.as_ref().and_then(|r| r.identity_subject_hash.clone()),
                identity_account_hash: prev.as_ref().and_then(|r| r.identity_account_hash.clone()),
                identity_email_hash: prev.as_ref().and_then(|r| r.identity_email_hash.clone()),
                identity_org_id: prev.as_ref().and_then(|r| r.identity_org_id.clone()),
                identity_org_name: prev.as_ref().and_then(|r| r.identity_org_name.clone()),
                subscription_type: status.subscription_type,
                config_dir_canonical: profile_dir
                    .as_deref()
                    .map(|p| canonicalize_or_normalize(p).display().to_string()),
                login_expires_at: status.login_expires_at,
                last_checked_at: now_iso(),
                failure_class: Some(ClaudeAuthFailureClass::MultiLoginUnsupported),
                expiring_soon: false,
            };
            let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
            let snapshot = snapshot_from_record_if_superseded(
                &record,
                AccountProbeSnapshot::error(msg),
                prev_gen,
            );
            return ClaudeAccountProbeResult { snapshot, record };
        }

        if isolated && isolation_status != ClaudeIsolationStatus::IsolatedVerified {
            let msg = "Claude Code 프로필 격리를 확인할 수 없습니다. 기존 로그인은 유지됩니다"
                .to_string();
            let mut candidate = preserve_existing_identity_on_transient(
                account_id,
                prev.as_ref(),
                profile_dir.as_deref(),
                ClaudeAuthFailureClass::UnknownTransient,
            );
            candidate.isolation_status = isolation_status;
            let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
            let snapshot = snapshot_from_record_if_superseded(
                &record,
                AccountProbeSnapshot::error(msg),
                prev_gen,
            );
            return ClaudeAccountProbeResult { snapshot, record };
        }

        if let Err(billing_err) = check_claude_status_billing_boundary(&status) {
            CLAUDE_BILLING_COLLISION_BLOCKS.fetch_add(1, Ordering::Relaxed);
            let msg = failure_message(billing_err);
            let candidate = ClaudeAccountAuthRecord {
                account_id: account_id.to_string(),
                auth_generation: prev_gen,
                verification_state: ClaudeVerificationState::Unverified,
                isolation_status,
                identity_source: ClaudeIdentitySource::CliStatus,
                identity_subject_hash: prev.as_ref().and_then(|r| r.identity_subject_hash.clone()),
                identity_account_hash: prev.as_ref().and_then(|r| r.identity_account_hash.clone()),
                identity_email_hash: prev.as_ref().and_then(|r| r.identity_email_hash.clone()),
                identity_org_id: prev.as_ref().and_then(|r| r.identity_org_id.clone()),
                identity_org_name: prev.as_ref().and_then(|r| r.identity_org_name.clone()),
                subscription_type: status.subscription_type,
                config_dir_canonical: profile_dir
                    .as_deref()
                    .map(|p| canonicalize_or_normalize(p).display().to_string()),
                login_expires_at: status.login_expires_at,
                last_checked_at: now_iso(),
                failure_class: Some(billing_err),
                expiring_soon: false,
            };
            let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
            let snapshot = snapshot_from_record_if_superseded(
                &record,
                AccountProbeSnapshot::error(msg),
                prev_gen,
            );
            return ClaudeAccountProbeResult { snapshot, record };
        }

        if !status.logged_in {
            let candidate = ClaudeAccountAuthRecord {
                account_id: account_id.to_string(),
                auth_generation: prev_gen,
                verification_state: ClaudeVerificationState::NeedsLogin,
                isolation_status,
                identity_source: ClaudeIdentitySource::CliStatus,
                identity_subject_hash: prev.as_ref().and_then(|r| r.identity_subject_hash.clone()),
                identity_account_hash: prev.as_ref().and_then(|r| r.identity_account_hash.clone()),
                identity_email_hash: prev.as_ref().and_then(|r| r.identity_email_hash.clone()),
                identity_org_id: prev.as_ref().and_then(|r| r.identity_org_id.clone()),
                identity_org_name: prev.as_ref().and_then(|r| r.identity_org_name.clone()),
                subscription_type: None,
                config_dir_canonical: profile_dir
                    .as_deref()
                    .map(|p| canonicalize_or_normalize(p).display().to_string()),
                login_expires_at: status.login_expires_at.clone(),
                last_checked_at: now_iso(),
                failure_class: Some(ClaudeAuthFailureClass::CliAuthExpired),
                expiring_soon: false,
            };
            let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
            let snapshot = snapshot_from_record_if_superseded(
                &record,
                AccountProbeSnapshot::needs_login(
                    status.email,
                    status.login_expires_at,
                    "Claude Code 로그인이 필요합니다".to_string(),
                ),
                prev_gen,
            );
            return ClaudeAccountProbeResult { snapshot, record };
        }

        let (observed_subject, observed_account_hash, observed_email_hash) =
            compute_identity_hashes(&status);
        let observed_org = status.org_id.clone();

        if let Some(ref existing) = prev {
            let has_bound_identity = existing.identity_account_hash.is_some()
                || existing.identity_email_hash.is_some()
                || existing.identity_subject_hash.is_some();
            let has_account_overlap =
                existing.identity_account_hash.is_some() && observed_account_hash.is_some();
            let has_email_overlap =
                existing.identity_email_hash.is_some() && observed_email_hash.is_some();
            let has_fallback_overlap = existing.identity_account_hash.is_none()
                && existing.identity_email_hash.is_none()
                && existing.identity_subject_hash.is_some()
                && observed_subject.is_some();
            let disjoint_identity = has_bound_identity
                && !has_account_overlap
                && !has_email_overlap
                && !has_fallback_overlap;
            let account_hash_mismatch = match (
                existing.identity_account_hash.as_deref(),
                observed_account_hash.as_deref(),
            ) {
                (Some(bound), Some(actual)) => bound != actual,
                _ => false,
            };
            let email_hash_mismatch = match (
                existing.identity_email_hash.as_deref(),
                observed_email_hash.as_deref(),
            ) {
                (Some(bound), Some(actual)) => bound != actual,
                _ => false,
            };
            let fallback_subject_mismatch = existing.identity_account_hash.is_none()
                && existing.identity_email_hash.is_none()
                && match (
                    existing.identity_subject_hash.as_deref(),
                    observed_subject.as_deref(),
                ) {
                    (Some(bound), Some(actual)) => bound != actual,
                    _ => false,
                };
            let org_mismatch = match (existing.identity_org_id.as_deref(), observed_org.as_deref())
            {
                (Some(bound), Some(actual)) => !bound.eq_ignore_ascii_case(actual),
                (Some(_), None) => true,
                _ => false,
            };
            if disjoint_identity
                || account_hash_mismatch
                || email_hash_mismatch
                || fallback_subject_mismatch
                || org_mismatch
            {
                CLAUDE_IDENTITY_MISMATCH_BLOCKS.fetch_add(1, Ordering::Relaxed);
                let msg = failure_message(ClaudeAuthFailureClass::AccountOrgMismatch);
                let candidate = ClaudeAccountAuthRecord {
                    account_id: account_id.to_string(),
                    auth_generation: prev_gen,
                    verification_state: ClaudeVerificationState::Unverified,
                    isolation_status,
                    identity_source: ClaudeIdentitySource::CliStatus,
                    identity_subject_hash: existing.identity_subject_hash.clone(),
                    identity_account_hash: existing.identity_account_hash.clone(),
                    identity_email_hash: existing.identity_email_hash.clone(),
                    identity_org_id: existing.identity_org_id.clone(),
                    identity_org_name: existing.identity_org_name.clone(),
                    subscription_type: existing.subscription_type.clone(),
                    config_dir_canonical: profile_dir
                        .as_deref()
                        .map(|p| canonicalize_or_normalize(p).display().to_string()),
                    login_expires_at: existing.login_expires_at.clone(),
                    last_checked_at: now_iso(),
                    failure_class: Some(ClaudeAuthFailureClass::AccountOrgMismatch),
                    expiring_soon: false,
                };
                let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
                let snapshot = snapshot_from_record_if_superseded(
                    &record,
                    AccountProbeSnapshot::error(msg),
                    prev_gen,
                );
                return ClaudeAccountProbeResult { snapshot, record };
            }
        }

        let became_verified = prev
            .as_ref()
            .is_none_or(|r| r.verification_state != ClaudeVerificationState::Verified);
        let next_gen = if became_verified {
            prev_gen.saturating_add(1)
        } else {
            prev_gen.max(1)
        };
        let expiring_soon = expires_within(
            status.login_expires_at.as_deref(),
            LOGIN_EXPIRY_WARNING_DAYS,
        );
        let bound_account_hash = prev
            .as_ref()
            .and_then(|r| r.identity_account_hash.clone())
            .or(observed_account_hash);
        let bound_email_hash = prev
            .as_ref()
            .and_then(|r| r.identity_email_hash.clone())
            .or(observed_email_hash);
        let bound_subject = bound_account_hash
            .clone()
            .or_else(|| bound_email_hash.clone())
            .or_else(|| prev.as_ref().and_then(|r| r.identity_subject_hash.clone()))
            .or(observed_subject);
        let bound_org = prev
            .as_ref()
            .and_then(|r| r.identity_org_id.clone())
            .or(observed_org);
        let bound_org_name = status
            .org_name
            .clone()
            .or_else(|| prev.as_ref().and_then(|r| r.identity_org_name.clone()));

        let candidate = ClaudeAccountAuthRecord {
            account_id: account_id.to_string(),
            auth_generation: next_gen,
            verification_state: ClaudeVerificationState::Verified,
            isolation_status,
            identity_source: ClaudeIdentitySource::CliStatus,
            identity_subject_hash: bound_subject,
            identity_account_hash: bound_account_hash,
            identity_email_hash: bound_email_hash,
            identity_org_id: bound_org,
            identity_org_name: bound_org_name,
            subscription_type: status.subscription_type,
            config_dir_canonical: profile_dir
                .as_deref()
                .map(|p| canonicalize_or_normalize(p).display().to_string()),
            login_expires_at: status.login_expires_at.clone(),
            last_checked_at: now_iso(),
            failure_class: None,
            expiring_soon,
        };
        let (record, accepted) =
            persist_claude_auth_record_cas_status(data_dir, prev_gen, candidate);
        let normal_snap = if expiring_soon {
            AccountProbeSnapshot {
                auth_state: "expiring".to_string(),
                account_email: status.email,
                login_expires_at: status.login_expires_at,
                last_checked_at: now_iso(),
                error_message: Some(
                    "Claude Code 로그인이 곧 만료됩니다. 다시 로그인하세요".to_string(),
                ),
                quota_status: None,
                ..AccountProbeSnapshot::default()
            }
        } else {
            AccountProbeSnapshot {
                auth_state: "ready".to_string(),
                account_email: status.email,
                login_expires_at: status.login_expires_at,
                last_checked_at: now_iso(),
                error_message: None,
                quota_status: None,
                ..AccountProbeSnapshot::default()
            }
        };
        let snapshot = if !accepted {
            snapshot_from_record_if_superseded(&record, normal_snap, prev_gen)
        } else {
            normal_snap
        };
        return ClaudeAccountProbeResult { snapshot, record };
    }

    let failure = classify_claude_non_json_failure(&run);
    if failure == ClaudeAuthFailureClass::CliAuthExpired {
        let candidate = ClaudeAccountAuthRecord {
            account_id: account_id.to_string(),
            auth_generation: prev_gen,
            verification_state: ClaudeVerificationState::NeedsLogin,
            isolation_status: prev
                .as_ref()
                .map(|r| r.isolation_status)
                .unwrap_or(if isolated {
                    ClaudeIsolationStatus::Unverified
                } else {
                    ClaudeIsolationStatus::HostShared
                }),
            identity_source: ClaudeIdentitySource::CliStatus,
            identity_subject_hash: prev.as_ref().and_then(|r| r.identity_subject_hash.clone()),
            identity_account_hash: prev.as_ref().and_then(|r| r.identity_account_hash.clone()),
            identity_email_hash: prev.as_ref().and_then(|r| r.identity_email_hash.clone()),
            identity_org_id: prev.as_ref().and_then(|r| r.identity_org_id.clone()),
            identity_org_name: prev.as_ref().and_then(|r| r.identity_org_name.clone()),
            subscription_type: None,
            config_dir_canonical: profile_dir
                .as_deref()
                .map(|p| canonicalize_or_normalize(p).display().to_string()),
            login_expires_at: None,
            last_checked_at: now_iso(),
            failure_class: Some(ClaudeAuthFailureClass::CliAuthExpired),
            expiring_soon: false,
        };
        let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
        let snapshot = snapshot_from_record_if_superseded(
            &record,
            AccountProbeSnapshot::needs_login(
                None,
                None,
                "Claude Code 로그인이 필요합니다".to_string(),
            ),
            prev_gen,
        );
        return ClaudeAccountProbeResult { snapshot, record };
    }

    let candidate = preserve_existing_identity_on_transient(
        account_id,
        prev.as_ref(),
        profile_dir.as_deref(),
        failure,
    );
    let record = persist_claude_auth_record_cas(data_dir, prev_gen, candidate);
    let msg = if failure == ClaudeAuthFailureClass::UnknownTransient {
        redact_claude_status_error(&run)
    } else {
        failure_message(failure)
    };
    let snapshot =
        snapshot_from_record_if_superseded(&record, AccountProbeSnapshot::error(msg), prev_gen);
    ClaudeAccountProbeResult { snapshot, record }
}

fn preserve_existing_identity_on_transient(
    account_id: &str,
    prev: Option<&ClaudeAccountAuthRecord>,
    profile_dir: Option<&Path>,
    failure: ClaudeAuthFailureClass,
) -> ClaudeAccountAuthRecord {
    ClaudeAccountAuthRecord {
        account_id: account_id.to_string(),
        auth_generation: prev.map(|r| r.auth_generation).unwrap_or(0),
        verification_state: ClaudeVerificationState::Unverified,
        isolation_status: prev
            .map(|r| r.isolation_status)
            .unwrap_or(ClaudeIsolationStatus::Unverified),
        identity_source: prev
            .map(|r| r.identity_source)
            .unwrap_or(ClaudeIdentitySource::None),
        identity_subject_hash: prev.and_then(|r| r.identity_subject_hash.clone()),
        identity_account_hash: prev.and_then(|r| r.identity_account_hash.clone()),
        identity_email_hash: prev.and_then(|r| r.identity_email_hash.clone()),
        identity_org_id: prev.and_then(|r| r.identity_org_id.clone()),
        identity_org_name: prev.and_then(|r| r.identity_org_name.clone()),
        subscription_type: prev.and_then(|r| r.subscription_type.clone()),
        config_dir_canonical: profile_dir
            .map(|p| canonicalize_or_normalize(p).display().to_string())
            .or_else(|| prev.and_then(|r| r.config_dir_canonical.clone())),
        login_expires_at: prev.and_then(|r| r.login_expires_at.clone()),
        last_checked_at: now_iso(),
        failure_class: Some(failure),
        expiring_soon: false,
    }
}

pub async fn logout_claude_isolated_account(
    account: &Value,
    data_dir: &Path,
    env: &SetupProbeEnv,
) -> Result<ClaudeLogoutResult, ClaudeLogoutError> {
    let account_id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let (isolated, profile_dir) = resolve_claude_account_profile_dir(data_dir, account)
        .map_err(ClaudeLogoutError::Unsupported)?;
    let Some(pdir) = profile_dir.filter(|_| isolated) else {
        return Err(ClaudeLogoutError::Unsupported(
            "격리된 프로필이 아닌 Claude 계정은 개별 로그아웃을 지원하지 않습니다".to_string(),
        ));
    };
    let desc = crate::providers::claude::ClaudeAdapter::DESCRIPTOR;
    let Some(bin) = find_executable(desc.binary_name, env) else {
        return Err(ClaudeLogoutError::NotInstalled(format!(
            "{} CLI가 설치되지 않았습니다",
            desc.display_name
        )));
    };
    let (extra_env, env_remove) = build_claude_probe_env(data_dir, true, Some(&pdir));
    let pre_status_run = run_account_cli_command(
        &bin,
        CLAUDE_OFFICIAL_STATUS_ARGS,
        env,
        &extra_env,
        &env_remove,
        ProfileDirEnv::ClaudeConfigDir.env_var_name(),
    )
    .await;
    let pre_status = parse_claude_auth_status(&pre_status_run.stdout);
    let isolation = verify_isolated_config_dir(
        &bin,
        env,
        data_dir,
        &account_id,
        &pdir,
        pre_status.as_ref(),
        true,
    )
    .await;
    if isolation != ClaudeIsolationStatus::IsolatedVerified {
        return Err(ClaudeLogoutError::Unsupported(
            "프로필 격리가 확인되지 않아 다른 계정에 영향을 줄 수 있으므로 개별 로그아웃을 차단했습니다"
                .to_string(),
        ));
    }

    let logout_run = run_account_cli_command(
        &bin,
        CLAUDE_OFFICIAL_LOGOUT_ARGS,
        env,
        &extra_env,
        &env_remove,
        ProfileDirEnv::ClaudeConfigDir.env_var_name(),
    )
    .await;
    if logout_run.timed_out || logout_run.spawn_error.is_some() || logout_run.code != Some(0) {
        return Err(ClaudeLogoutError::Failed(
            "Claude Code 개별 로그아웃 명령이 실패했습니다".to_string(),
        ));
    }

    let next_gen = {
        let _guard = CLAUDE_AUTH_STORE_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let mut map = read_claude_auth_store_unlocked(data_dir);
        let bumped_gen = map
            .get(&account_id)
            .map(|r| r.auth_generation.saturating_add(1))
            .unwrap_or(1);
        let cleared = ClaudeAccountAuthRecord {
            account_id: account_id.clone(),
            auth_generation: bumped_gen,
            verification_state: ClaudeVerificationState::NeedsLogin,
            isolation_status: ClaudeIsolationStatus::IsolatedVerified,
            identity_source: ClaudeIdentitySource::CliStatus,
            identity_subject_hash: None,
            identity_account_hash: None,
            identity_email_hash: None,
            identity_org_id: None,
            identity_org_name: None,
            subscription_type: None,
            config_dir_canonical: Some(canonicalize_or_normalize(&pdir).display().to_string()),
            login_expires_at: None,
            last_checked_at: now_iso(),
            failure_class: Some(ClaudeAuthFailureClass::CliAuthExpired),
            expiring_soon: false,
        };
        map.insert(account_id.clone(), cleared);
        write_private_auth_store(data_dir, &map);
        bumped_gen
    };

    Ok(ClaudeLogoutResult {
        account_id,
        auth_generation: next_gen,
        verification_state: ClaudeVerificationState::NeedsLogin,
    })
}

pub async fn preflight_claude_subscription_turn(
    account: &Value,
    data_dir: &Path,
    env: &SetupProbeEnv,
) -> Result<ClaudeTurnPreflight, ClaudePreflightError> {
    let account_id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("default:claude")
        .to_string();
    let isolated = account.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
    let force_canary_recheck = is_claude_force_live_preflight_enabled(data_dir, None);
    let result = probe_claude_subscription_account_with_options(
        account,
        data_dir,
        env,
        force_canary_recheck,
    )
    .await;
    match result.record.verification_state {
        ClaudeVerificationState::Verified => {
            if isolated && result.record.isolation_status != ClaudeIsolationStatus::IsolatedVerified
            {
                return Err(ClaudePreflightError {
                    code: "account_identity_unverified",
                    message:
                        "Claude Code 프로필 격리를 확인할 수 없습니다. 기존 로그인은 유지됩니다"
                            .to_string(),
                    failure_class: ClaudeAuthFailureClass::UnknownTransient,
                });
            }
            Ok(ClaudeTurnPreflight {
                account_id,
                auth_generation: result.record.auth_generation,
                verification_state: result.record.verification_state,
                isolation_status: result.record.isolation_status,
            })
        }
        ClaudeVerificationState::Unsupported => Err(ClaudePreflightError {
            code: "account_multi_login_unsupported",
            message: failure_message(
                result
                    .record
                    .failure_class
                    .unwrap_or(ClaudeAuthFailureClass::MultiLoginUnsupported),
            ),
            failure_class: result
                .record
                .failure_class
                .unwrap_or(ClaudeAuthFailureClass::MultiLoginUnsupported),
        }),
        ClaudeVerificationState::NeedsLogin => Err(ClaudePreflightError {
            code: "account_login_required",
            message: failure_message(ClaudeAuthFailureClass::CliAuthExpired),
            failure_class: ClaudeAuthFailureClass::CliAuthExpired,
        }),
        ClaudeVerificationState::Unverified => {
            let class = result
                .record
                .failure_class
                .unwrap_or(ClaudeAuthFailureClass::UnknownTransient);
            Err(ClaudePreflightError {
                code: "account_identity_unverified",
                message: failure_message(class),
                failure_class: class,
            })
        }
    }
}

pub fn record_claude_turn_auth_failure(
    data_dir: &Path,
    account_id: &str,
    started_generation: u64,
    failure_class: ClaudeAuthFailureClass,
) -> ClaudeStaleErrorDisposition {
    let _guard = CLAUDE_AUTH_STORE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_claude_auth_store_unlocked(data_dir);
    let Some(rec) = map.get_mut(account_id) else {
        return ClaudeStaleErrorDisposition::NoTrackedRecord;
    };
    if started_generation < rec.auth_generation {
        CLAUDE_STALE_ERROR_IGNORED_COUNT.fetch_add(1, Ordering::Relaxed);
        return ClaudeStaleErrorDisposition::IgnoredStaleGeneration;
    }
    if !failure_class.clears_existing_login() {
        return ClaudeStaleErrorDisposition::PreservedNonExpiry;
    }
    rec.verification_state = ClaudeVerificationState::NeedsLogin;
    rec.failure_class = Some(ClaudeAuthFailureClass::CliAuthExpired);
    rec.last_checked_at = now_iso();
    write_private_auth_store(data_dir, &map);
    ClaudeStaleErrorDisposition::MarkedNeedsLogin
}

pub(crate) fn is_claude_force_live_preflight_enabled(
    data_dir: &Path,
    settings: Option<&Value>,
) -> bool {
    crate::capability::misc::claude_force_live_preflight_status(Some(data_dir), settings).requested
}

pub fn is_claude_subscription_verification_required(
    data_dir: &Path,
    settings: Option<&Value>,
) -> bool {
    if is_claude_force_live_preflight_enabled(data_dir, settings) {
        return true;
    }
    if !read_claude_auth_store(data_dir).is_empty() {
        return true;
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        false
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        std::env::var("AFDESK_TEST").ok().as_deref() != Some("1")
            && isolated_bin_dir_from_env().is_none()
    }
}

pub fn should_run_live_claude_preflight(data_dir: &Path, account_id: &str) -> bool {
    if is_claude_force_live_preflight_enabled(data_dir, None) {
        return true;
    }
    if get_claude_account_auth_record(data_dir, account_id).is_some() {
        return true;
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        false
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        std::env::var("AFDESK_TEST").ok().as_deref() != Some("1")
            && isolated_bin_dir_from_env().is_none()
    }
}

pub fn reset_claude_bound_identity_for_rebind(
    data_dir: &Path,
    account_id: &str,
    min_generation: Option<i64>,
) -> Option<i64> {
    let _guard = CLAUDE_AUTH_STORE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_claude_auth_store_unlocked(data_dir);
    let rec = map.get_mut(account_id)?;
    rec.identity_subject_hash = None;
    rec.identity_account_hash = None;
    rec.identity_email_hash = None;
    rec.identity_org_id = None;
    rec.identity_org_name = None;
    let bumped = rec.auth_generation.saturating_add(1);
    rec.auth_generation = match min_generation {
        Some(min_gen) if min_gen > 0 => bumped.max(min_gen as u64),
        _ => bumped,
    };
    rec.verification_state = ClaudeVerificationState::NeedsLogin;
    rec.last_checked_at = now_iso();
    let out = i64::try_from(rec.auth_generation).ok();
    write_private_auth_store(data_dir, &map);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-claude-auth-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn login_command_spec_handles_spaces_quotes_and_env_removals_consistently() {
        let root = unique_tmp_dir("spaces");
        let spaced = root.join("profiles/claude 'account 1' dir");
        let payload =
            build_claude_login_command_payload("acc-1", Some(&spaced), &root).expect("ok");
        assert_eq!(payload["command"], CLAUDE_OFFICIAL_LOGIN_COMMAND);
        assert_eq!(payload["argv"], json!(["claude", "auth", "login"]));
        assert_eq!(
            payload["env"]["CLAUDE_CONFIG_DIR"],
            spaced.display().to_string()
        );
        let shell_cmd = payload["shellCommand"].as_str().expect("shellCommand");
        assert!(shell_cmd.contains("-u ANTHROPIC_API_KEY"));
        assert!(shell_cmd.contains("-u CLAUDE_CODE_USE_BEDROCK"));
        assert!(shell_cmd.contains(&format!(
            "CLAUDE_CONFIG_DIR={} claude auth login",
            shell_single_quote(&spaced.display().to_string())
        )));
        let env_remove = payload["envRemove"].as_array().expect("envRemove");
        assert!(env_remove.iter().any(|v| v == "ANTHROPIC_API_KEY"));
        assert!(env_remove.iter().any(|v| v == "CLAUDE_CODE_USE_BEDROCK"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn billing_boundary_rejects_api_key_console_and_bare_logged_in_while_allowing_none_source() {
        for raw in [
            r#"{"loggedIn":true,"authMethod":"api_key","apiKeySource":"ANTHROPIC_API_KEY"}"#,
            r#"{"loggedIn":true,"authMethod":"console"}"#,
            r#"{"loggedIn":true,"authMethod":"claude.ai","apiKeySource":"apiKeyHelper"}"#,
            r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"bedrock"}"#,
            r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"vertex"}"#,
            r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"foundry"}"#,
            r#"{"loggedIn":true}"#,
        ] {
            let parsed = parse_claude_auth_status(raw).expect("parse");
            assert_eq!(
                check_claude_status_billing_boundary(&parsed),
                Err(ClaudeAuthFailureClass::ApiKeyBillingCollision),
                "must reject {raw}"
            );
        }

        for raw in [
            r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","email":"a@example.com","orgId":"org-1"}"#,
            r#"{"loggedIn":true,"authMethod":"oauth","email":"b@example.com"}"#,
        ] {
            let parsed = parse_claude_auth_status(raw).expect("parse");
            assert_eq!(check_claude_status_billing_boundary(&parsed), Ok(()));
        }
    }

    #[test]
    fn settings_policy_blocks_config_dir_and_project_cwd_billing_overrides() {
        let root = unique_tmp_dir("settings-policy");
        fs::write(
            root.join("settings.json"),
            r#"{"apiKeyHelper":"/usr/local/bin/helper"}"#,
        )
        .expect("write");
        assert_eq!(
            check_claude_config_dir_policy(&root, None),
            Err(ClaudeAuthFailureClass::ApiKeyBillingCollision)
        );

        fs::write(
            root.join("settings.json"),
            r#"{"forceLoginMethod":"console"}"#,
        )
        .expect("write");
        assert_eq!(
            check_claude_config_dir_policy(&root, None),
            Err(ClaudeAuthFailureClass::ApiKeyBillingCollision)
        );

        fs::write(
            root.join("settings.json"),
            r#"{"env":{"ANTHROPIC_API_KEY":"injected-test-key"}}"#,
        )
        .expect("write");
        assert_eq!(
            check_claude_config_dir_policy(&root, None),
            Err(ClaudeAuthFailureClass::ApiKeyBillingCollision)
        );

        fs::write(
            root.join("settings.json"),
            r#"{"forceLoginOrgUUID":"org-enforced"}"#,
        )
        .expect("write");
        assert_eq!(
            check_claude_config_dir_policy(&root, Some("org-other")),
            Err(ClaudeAuthFailureClass::OrgPolicyConflict)
        );
        assert_eq!(
            check_claude_config_dir_policy(&root, Some("org-enforced")),
            Ok(())
        );

        let proj = root.join("repo");
        let sub = proj.join("nested");
        fs::create_dir_all(proj.join(".claude")).expect("mkdir .claude");
        fs::create_dir_all(&sub).expect("mkdir sub");
        fs::write(
            proj.join(".claude/settings.local.json"),
            r#"{"env":{"CLAUDE_CODE_USE_BEDROCK":"1"}}"#,
        )
        .expect("write proj settings");
        assert_eq!(
            check_claude_project_settings_policy(&sub, None),
            Err(ClaudeAuthFailureClass::ApiKeyBillingCollision)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn exit_code_1_empty_output_and_permission_denied_never_clear_login() {
        let empty_fail = CommandRun {
            code: Some(1),
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            spawn_error: None,
        };
        let class = classify_claude_non_json_failure(&empty_fail);
        assert_eq!(class, ClaudeAuthFailureClass::UnknownTransient);
        assert!(!class.clears_existing_login());

        let perm_err = classify_claude_turn_error(
            "auth_required",
            "HTTP 403 permission_error: workspace path denied",
            None,
        );
        assert_eq!(perm_err, ClaudeAuthFailureClass::WorkspacePermissionDenied);
        assert!(!perm_err.clears_existing_login());

        let rate_err =
            classify_claude_turn_error("usage_limit_reached", "HTTP 429 rate limit exceeded", None);
        assert_eq!(rate_err, ClaudeAuthFailureClass::SubscriptionLimitExhausted);
        assert!(!rate_err.clears_existing_login());

        let genuine_401 =
            classify_claude_turn_error("auth_required", "HTTP 401 unauthorized", None);
        assert_eq!(genuine_401, ClaudeAuthFailureClass::CliAuthExpired);
        assert!(genuine_401.clears_existing_login());
    }

    #[test]
    fn redact_claude_status_error_never_leaks_stdout_or_email() {
        let run = CommandRun {
            code: Some(1),
            stdout: r#"{"email":"secret-owner@corp.example","token":"opaque-val"}"#.to_string(),
            stderr: "owner@corp.example failed".to_string(),
            timed_out: false,
            spawn_error: None,
        };
        let msg = redact_claude_status_error(&run);
        assert!(!msg.contains("secret-owner@corp.example"));
        assert!(!msg.contains("owner@corp.example"));
        assert!(!msg.contains("opaque-val"));
    }

    #[test]
    fn cas_prevents_stale_probe_rollback_and_generation_guard_ignores_stale_errors() {
        let root = unique_tmp_dir("stale-gen");
        let untracked = record_claude_turn_auth_failure(
            &root,
            "missing-acc",
            0,
            ClaudeAuthFailureClass::CliAuthExpired,
        );
        assert_eq!(untracked, ClaudeStaleErrorDisposition::NoTrackedRecord);

        let rec_v4 = ClaudeAccountAuthRecord {
            account_id: "acc-a".to_string(),
            auth_generation: 4,
            verification_state: ClaudeVerificationState::NeedsLogin,
            isolation_status: ClaudeIsolationStatus::IsolatedVerified,
            identity_source: ClaudeIdentitySource::CliStatus,
            identity_subject_hash: None,
            identity_account_hash: None,
            identity_email_hash: None,
            identity_org_id: None,
            identity_org_name: None,
            subscription_type: None,
            config_dir_canonical: None,
            login_expires_at: None,
            last_checked_at: now_iso(),
            failure_class: Some(ClaudeAuthFailureClass::CliAuthExpired),
            expiring_soon: false,
        };
        persist_claude_auth_record_cas(&root, 0, rec_v4.clone());

        let stale_probe = ClaudeAccountAuthRecord {
            auth_generation: 3,
            verification_state: ClaudeVerificationState::Verified,
            failure_class: None,
            ..rec_v4.clone()
        };
        let kept = persist_claude_auth_record_cas(&root, 3, stale_probe);
        assert_eq!(kept.auth_generation, 4);
        assert_eq!(kept.verification_state, ClaudeVerificationState::NeedsLogin);

        let rec_v5 = ClaudeAccountAuthRecord {
            auth_generation: 5,
            verification_state: ClaudeVerificationState::Verified,
            identity_subject_hash: Some("hash-a".to_string()),
            identity_org_id: Some("org-a".to_string()),
            failure_class: None,
            ..rec_v4
        };
        persist_claude_auth_record_cas(&root, 4, rec_v5);

        let disp = record_claude_turn_auth_failure(
            &root,
            "acc-a",
            4,
            ClaudeAuthFailureClass::CliAuthExpired,
        );
        assert_eq!(disp, ClaudeStaleErrorDisposition::IgnoredStaleGeneration);
        let after = get_claude_account_auth_record(&root, "acc-a").expect("rec");
        assert_eq!(after.verification_state, ClaudeVerificationState::Verified);
        assert_eq!(after.auth_generation, 5);

        let disp_non_exp = record_claude_turn_auth_failure(
            &root,
            "acc-a",
            5,
            ClaudeAuthFailureClass::NetworkError,
        );
        assert_eq!(
            disp_non_exp,
            ClaudeStaleErrorDisposition::PreservedNonExpiry
        );

        let disp_cur = record_claude_turn_auth_failure(
            &root,
            "acc-a",
            5,
            ClaudeAuthFailureClass::CliAuthExpired,
        );
        assert_eq!(disp_cur, ClaudeStaleErrorDisposition::MarkedNeedsLogin);
        let after_exp = get_claude_account_auth_record(&root, "acc-a").expect("rec");
        assert_eq!(
            after_exp.verification_state,
            ClaudeVerificationState::NeedsLogin
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn cancelling_single_flight_leader_never_hangs_follower_or_subsequent_probes() {
        let root = unique_tmp_dir("cancel-sf");
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        let cfg_dir = data_dir.join("profiles/acc-cancel");
        fs::create_dir_all(&cfg_dir).expect("cfg");
        let marker = root.join("slow.flag");
        fs::write(&marker, "1").expect("marker");
        let script = format!(
            r#"#!/bin/sh
set -eu
CFG="${{CLAUDE_CONFIG_DIR:-}}"
if [ "$CFG" = "{cfg}" ]; then
  if [ -f "{marker}" ]; then
    /bin/sleep 2
  fi
  echo '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"cancel@example.test","orgId":"org-1","configDirectory":"{cfg}"}}'
  exit 0
fi
echo '{{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}}'
exit 0
"#,
            cfg = cfg_dir.display(),
            marker = marker.display()
        );
        let bin = bin_dir.join("claude");
        fs::write(&bin, script).expect("write bin");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");

        let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(3));
        let acc = json!({
            "id": "acc-cancel",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-cancel",
            "enabled": true
        });

        let acc_l = acc.clone();
        let data_l = data_dir.clone();
        let env_l = env.clone();
        let leader = tokio::spawn(async move {
            probe_claude_subscription_account(&acc_l, &data_l, &env_l).await
        });
        tokio::time::sleep(Duration::from_millis(80)).await;

        let acc_f = acc.clone();
        let data_f = data_dir.clone();
        let env_f = env.clone();
        let follower = tokio::spawn(async move {
            probe_claude_subscription_account(&acc_f, &data_f, &env_f).await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let _ = fs::remove_file(&marker);
        leader.abort();
        let _ = leader.await;

        let res = tokio::time::timeout(Duration::from_secs(3), follower)
            .await
            .expect("follower must not hang after leader cancel")
            .expect("join follower");
        assert_eq!(
            res.record.verification_state,
            ClaudeVerificationState::Verified
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn adding_account_uuid_alongside_same_email_backfills_without_false_mismatch() {
        let root = unique_tmp_dir("backfill-uuid");
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        let cfg_dir = data_dir.join("profiles/acc-bf");
        fs::create_dir_all(&cfg_dir).expect("cfg");
        let script = r#"#!/bin/sh
set -eu
CFG="${CLAUDE_CONFIG_DIR:-}"
if [ -f "$CFG/state.json" ]; then
  /bin/cat "$CFG/state.json"
  exit 0
fi
echo '{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}'
exit 0
"#;
        let bin = bin_dir.join("claude");
        fs::write(&bin, script).expect("write bin");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");

        let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(3));
        let acc = json!({
            "id": "acc-bf",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-bf",
            "enabled": true
        });

        fs::write(
            cfg_dir.join("state.json"),
            json!({
                "loggedIn": true,
                "authMethod": "claude.ai",
                "apiProvider": "firstParty",
                "email": "same@example.test",
                "orgId": "org-1",
                "configDirectory": cfg_dir.display().to_string()
            })
            .to_string(),
        )
        .expect("s1");
        let first = probe_claude_subscription_account(&acc, &data_dir, &env).await;
        assert_eq!(
            first.record.verification_state,
            ClaudeVerificationState::Verified
        );
        assert!(first.record.identity_account_hash.is_none());
        assert!(first.record.identity_email_hash.is_some());

        fs::write(
            cfg_dir.join("state.json"),
            json!({
                "loggedIn": true,
                "authMethod": "claude.ai",
                "apiProvider": "firstParty",
                "accountUuid": "uuid-newly-added",
                "email": "same@example.test",
                "orgId": "org-1",
                "configDirectory": cfg_dir.display().to_string()
            })
            .to_string(),
        )
        .expect("s2");
        let second = probe_claude_subscription_account(&acc, &data_dir, &env).await;
        assert_eq!(
            second.record.verification_state,
            ClaudeVerificationState::Verified
        );
        assert!(second.record.identity_account_hash.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn unverified_canary_isolation_fails_closed_and_preserves_existing_bound_identity() {
        let root = unique_tmp_dir("unverified-canary");
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        let cfg_dir = data_dir.join("profiles/acc-canary");
        fs::create_dir_all(&cfg_dir).expect("cfg");
        let fail_canary_flag = root.join("fail_canary");
        let script = format!(
            r#"#!/bin/sh
set -eu
CFG="${{CLAUDE_CONFIG_DIR:-}}"
if [ "$CFG" = "{cfg}" ]; then
  echo '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"keep@example.test","orgId":"org-1","configDirectory":"{cfg}"}}'
  exit 0
fi
if [ -f "{flag}" ]; then
  echo "transient canary error" >&2
  exit 1
fi
echo '{{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}}'
exit 0
"#,
            cfg = cfg_dir.display(),
            flag = fail_canary_flag.display()
        );
        let bin = bin_dir.join("claude");
        fs::write(&bin, script).expect("write bin");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");

        let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(3));
        let acc = json!({
            "id": "acc-canary",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-canary",
            "enabled": true
        });

        let ok_first = probe_claude_subscription_account(&acc, &data_dir, &env).await;
        assert_eq!(
            ok_first.record.verification_state,
            ClaudeVerificationState::Verified
        );
        assert_eq!(
            ok_first.record.isolation_status,
            ClaudeIsolationStatus::IsolatedVerified
        );
        let bound_hash = ok_first.record.identity_email_hash.clone();
        assert!(bound_hash.is_some());

        fs::write(&fail_canary_flag, "1").expect("flag");
        let unverified = probe_claude_subscription_account(&acc, &data_dir, &env).await;
        assert_eq!(
            unverified.record.verification_state,
            ClaudeVerificationState::Unverified
        );
        assert_eq!(
            unverified.record.isolation_status,
            ClaudeIsolationStatus::Unverified
        );
        assert_eq!(unverified.legacy_auth_state(), "error");
        assert_eq!(unverified.record.identity_email_hash, bound_hash);

        let preflight_err = preflight_claude_subscription_turn(&acc, &data_dir, &env)
            .await
            .expect_err("unverified canary must fail closed on turn preflight");
        assert_eq!(preflight_err.code, "account_identity_unverified");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn disjoint_identifier_sets_fail_closed_as_account_org_mismatch() {
        let root = unique_tmp_dir("disjoint-id");
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        let cfg_dir = data_dir.join("profiles/acc-disjoint");
        fs::create_dir_all(&cfg_dir).expect("cfg");
        let script = r#"#!/bin/sh
set -eu
CFG="${CLAUDE_CONFIG_DIR:-}"
if [ -f "$CFG/state.json" ]; then
  /bin/cat "$CFG/state.json"
  exit 0
fi
echo '{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}'
exit 0
"#;
        let bin = bin_dir.join("claude");
        fs::write(&bin, script).expect("write bin");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");

        let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(3));
        let acc = json!({
            "id": "acc-disjoint",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-disjoint",
            "enabled": true
        });

        fs::write(
            cfg_dir.join("state.json"),
            json!({
                "loggedIn": true,
                "authMethod": "claude.ai",
                "apiProvider": "firstParty",
                "email": "alpha@example.test",
                "orgId": "org-1",
                "configDirectory": cfg_dir.display().to_string()
            })
            .to_string(),
        )
        .expect("s1");
        let first = probe_claude_subscription_account(&acc, &data_dir, &env).await;
        assert_eq!(
            first.record.verification_state,
            ClaudeVerificationState::Verified
        );

        fs::write(
            cfg_dir.join("state.json"),
            json!({
                "loggedIn": true,
                "authMethod": "claude.ai",
                "apiProvider": "firstParty",
                "accountUuid": "uuid-completely-different",
                "orgId": "org-1",
                "configDirectory": cfg_dir.display().to_string()
            })
            .to_string(),
        )
        .expect("s2");
        let second = probe_claude_subscription_account(&acc, &data_dir, &env).await;
        assert_eq!(
            second.record.verification_state,
            ClaudeVerificationState::Unverified
        );
        assert_eq!(
            second.record.failure_class,
            Some(ClaudeAuthFailureClass::AccountOrgMismatch)
        );
        assert_eq!(
            second.record.identity_email_hash,
            first.record.identity_email_hash
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inflight_key_separates_forced_and_cached_tiers() {
        let dir = Path::new("/tmp/af-inflight-tier-test");
        let cached = inflight_key(dir, "acc-1", false);
        let forced = inflight_key(dir, "acc-1", true);
        assert_ne!(cached, forced);
        assert!(cached.ends_with("::cached"));
        assert!(forced.ends_with("::force"));
    }

    #[test]
    fn force_live_preflight_setting_respects_explicit_false_and_true() {
        let root = unique_tmp_dir("force-preflight-setting");
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");

        let off = json!({ "providers": { "claudeForceLivePreflight": false } });
        let on = json!({ "providers": { "claudeForceLivePreflight": true } });
        assert!(!is_claude_force_live_preflight_enabled(
            &data_dir,
            Some(&off)
        ));
        assert!(is_claude_force_live_preflight_enabled(&data_dir, Some(&on)));
        assert!(is_claude_subscription_verification_required(
            &data_dir,
            Some(&on)
        ));
        assert!(!is_claude_subscription_verification_required(
            &data_dir,
            Some(&off)
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
