use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

pub const DEFAULT_USAGE_MIN_INTERVAL_SECS: u64 = 60;
pub const AGY_USAGE_MIN_INTERVAL_SECS: u64 = 300;
pub const AUTH_RECHECK_BACKOFF_SECS: [u64; 3] = [2, 10, 30];

pub trait RuntimeClock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Debug, Default)]
pub struct SystemRuntimeClock;

impl RuntimeClock for SystemRuntimeClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

#[derive(Debug, Clone)]
pub struct ManualRuntimeClock {
    current: Arc<Mutex<DateTime<Utc>>>,
}

impl ManualRuntimeClock {
    pub fn new(start: DateTime<Utc>) -> Self {
        Self {
            current: Arc::new(Mutex::new(start)),
        }
    }

    pub fn advance_secs(&self, secs: i64) {
        if let Ok(mut guard) = self.current.lock() {
            *guard += TimeDelta::seconds(secs);
        }
    }

    pub fn set(&self, at: DateTime<Utc>) {
        if let Ok(mut guard) = self.current.lock() {
            *guard = at;
        }
    }
}

impl RuntimeClock for ManualRuntimeClock {
    fn now(&self) -> DateTime<Utc> {
        self.current
            .lock()
            .map(|g| *g)
            .unwrap_or_else(|_| Utc::now())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountVerificationState {
    Verified,
    Unverified,
    NeedsLogin,
    Unsupported,
}

impl AccountVerificationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unverified => "unverified",
            Self::NeedsLogin => "needs_login",
            Self::Unsupported => "unsupported",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "verified" => Some(Self::Verified),
            "unverified" => Some(Self::Unverified),
            "needs_login" => Some(Self::NeedsLogin),
            "unsupported" => Some(Self::Unsupported),
            _ => None,
        }
    }

    pub fn from_legacy_auth_state(auth_state: &str) -> Self {
        match auth_state.trim() {
            "ready" | "expiring" => Self::Verified,
            "needs_login" | "not_connected" | "missing_key" => Self::NeedsLogin,
            "unsupported" => Self::Unsupported,
            _ => Self::Unverified,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountIsolationStatus {
    IsolatedVerified,
    HostShared,
    Unsupported,
    Unverified,
}

impl AccountIsolationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IsolatedVerified => "isolated_verified",
            Self::HostShared => "host_shared",
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountIdentitySource {
    CliStatus,
    AcpSession,
    None,
}

impl AccountIdentitySource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CliStatus => "cli_status",
            Self::AcpSession => "acp_session",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountFailureClass {
    HostDisconnect,
    BrowserAuthFailed,
    MobileUnpaired,
    CliAuthExpired,
    AuthCheckDelayed,
    NetworkError,
    OsKeychainLocked,
    AccountOrgMismatch,
    ModelRestricted,
    WorkspacePermissionDenied,
    SubscriptionLimitExhausted,
    UsageApiFailed,
    BillingInactive,
}

impl AccountFailureClass {
    pub const ALL: [Self; 13] = [
        Self::HostDisconnect,
        Self::BrowserAuthFailed,
        Self::MobileUnpaired,
        Self::CliAuthExpired,
        Self::AuthCheckDelayed,
        Self::NetworkError,
        Self::OsKeychainLocked,
        Self::AccountOrgMismatch,
        Self::ModelRestricted,
        Self::WorkspacePermissionDenied,
        Self::SubscriptionLimitExhausted,
        Self::UsageApiFailed,
        Self::BillingInactive,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HostDisconnect => "host_disconnect",
            Self::BrowserAuthFailed => "browser_auth_failed",
            Self::MobileUnpaired => "mobile_unpaired",
            Self::CliAuthExpired => "cli_auth_expired",
            Self::AuthCheckDelayed => "auth_check_delayed",
            Self::NetworkError => "network_error",
            Self::OsKeychainLocked => "os_keychain_locked",
            Self::AccountOrgMismatch => "account_org_mismatch",
            Self::ModelRestricted => "model_restricted",
            Self::WorkspacePermissionDenied => "workspace_permission_denied",
            Self::SubscriptionLimitExhausted => "subscription_limit_exhausted",
            Self::UsageApiFailed => "usage_api_failed",
            Self::BillingInactive => "billing_inactive",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.as_str() == raw)
    }

    pub const fn requires_relogin(self) -> bool {
        matches!(self, Self::CliAuthExpired)
    }

    pub const fn is_transient_recheckable(self) -> bool {
        matches!(self, Self::AuthCheckDelayed | Self::NetworkError)
    }

    pub const fn is_permanent_exclusion(self) -> bool {
        matches!(self, Self::BillingInactive)
    }
}

pub const BILLING_DOWNGRADE_CONFIRMATION_THRESHOLD: u32 = 2;

const PERMANENT_ACCOUNT_EXCLUSION_SIGNALS: &[&str] = &[
    "billing_inactive",
    "billing inactive",
    "billing_error",
    "billing error",
    "no_allowance",
    "no allowance",
    "no subscription allowance",
    "subscription_inactive",
    "subscription inactive",
    "subscription_expired",
    "subscription expired",
    "subscription_canceled",
    "subscription canceled",
    "subscription_cancelled",
    "subscription cancelled",
    "no active subscription",
    "plan expired",
    "plan_expired",
    "payment required",
    "payment_required",
    "account_deactivated",
    "account deactivated",
    "account_suspended",
    "account suspended",
];

const SOFT_BILLING_DOWNGRADE_SIGNALS: &[&str] = &[
    "plan_downgraded",
    "plan downgraded",
    "free_tier_only",
    "free tier only",
    "subscription_grace_period",
    "subscription grace period",
    "billing_past_due",
    "billing past due",
    "payment_past_due",
    "payment past due",
    "seat_downgraded",
    "seat downgraded",
];

const HTTP_402_BILLING_WORDING_SIGNALS: &[&str] = &[
    "billing",
    "subscription",
    "payment",
    "plan expired",
    "plan_expired",
    "no active plan",
    "no_allowance",
    "no allowance",
    "allowance",
];

const CLIENT_ACCESS_DISABLED_SIGNALS: &[&str] = &[
    "client_disabled",
    "client disabled",
    "client_blocked",
    "client blocked",
    "client_access_disabled",
    "client access disabled",
    "client_version_blocked",
    "client not supported",
    "unsupported_client",
    "application_blocked",
    "app_blocked",
    "blocked by terms",
    "terms of service violation",
    "tos_violation",
    "access from this client is disabled",
    "this client has been disabled",
];

pub fn is_permanent_account_exclusion_error(raw: &str) -> bool {
    contains_any_ci(raw, PERMANENT_ACCOUNT_EXCLUSION_SIGNALS)
}

pub fn is_soft_billing_downgrade_error(raw: &str) -> bool {
    contains_any_ci(raw, SOFT_BILLING_DOWNGRADE_SIGNALS)
}

pub fn is_client_access_disabled_error(raw: &str) -> bool {
    contains_any_ci(raw, CLIENT_ACCESS_DISABLED_SIGNALS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillingExclusionStatus {
    Active,
    SoftWarning { consecutive_observations: u32 },
    ExcludedConfirmedDowngrade,
    ExcludedPermanent,
}

impl BillingExclusionStatus {
    pub const fn is_excluded(self) -> bool {
        matches!(
            self,
            Self::ExcludedConfirmedDowngrade | Self::ExcludedPermanent
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BillingAccountEntry {
    soft_observations: u32,
    permanent: bool,
}

impl BillingAccountEntry {
    fn status(self) -> BillingExclusionStatus {
        if self.permanent {
            BillingExclusionStatus::ExcludedPermanent
        } else if self.soft_observations >= BILLING_DOWNGRADE_CONFIRMATION_THRESHOLD {
            BillingExclusionStatus::ExcludedConfirmedDowngrade
        } else if self.soft_observations > 0 {
            BillingExclusionStatus::SoftWarning {
                consecutive_observations: self.soft_observations,
            }
        } else {
            BillingExclusionStatus::Active
        }
    }
}

#[derive(Debug, Default)]
pub struct BillingDowngradeTracker {
    entries: Mutex<HashMap<String, BillingAccountEntry>>,
}

impl BillingDowngradeTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_soft_downgrade(&self, account_id: &str) -> BillingExclusionStatus {
        let key = account_id.trim();
        if key.is_empty() {
            return BillingExclusionStatus::Active;
        }
        let Ok(mut guard) = self.entries.lock() else {
            return BillingExclusionStatus::Active;
        };
        let entry = guard.entry(key.to_string()).or_default();
        if !entry.permanent {
            entry.soft_observations = entry.soft_observations.saturating_add(1);
        }
        entry.status()
    }

    pub fn record_permanent_exclusion(&self, account_id: &str) -> BillingExclusionStatus {
        let key = account_id.trim();
        if key.is_empty() {
            return BillingExclusionStatus::Active;
        }
        let Ok(mut guard) = self.entries.lock() else {
            return BillingExclusionStatus::ExcludedPermanent;
        };
        let entry = guard.entry(key.to_string()).or_default();
        entry.permanent = true;
        entry.status()
    }

    pub fn record_error_hint(&self, account_id: &str, raw: &str) -> BillingExclusionStatus {
        if is_permanent_account_exclusion_error(raw) {
            self.record_permanent_exclusion(account_id)
        } else if is_soft_billing_downgrade_error(raw) {
            self.record_soft_downgrade(account_id)
        } else {
            self.status(account_id)
        }
    }

    pub fn record_verified(&self, account_id: &str) {
        let key = account_id.trim();
        if key.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.entries.lock() {
            guard.remove(key);
        }
    }

    pub fn status(&self, account_id: &str) -> BillingExclusionStatus {
        let key = account_id.trim();
        if key.is_empty() {
            return BillingExclusionStatus::Active;
        }
        self.entries
            .lock()
            .ok()
            .and_then(|guard| guard.get(key).copied())
            .map(BillingAccountEntry::status)
            .unwrap_or(BillingExclusionStatus::Active)
    }

    pub fn is_excluded(&self, account_id: &str) -> bool {
        self.status(account_id).is_excluded()
    }

    pub fn excluded_account_ids(&self) -> Vec<String> {
        let Ok(guard) = self.entries.lock() else {
            return Vec::new();
        };
        let mut ids: Vec<String> = guard
            .iter()
            .filter_map(|(id, entry)| entry.status().is_excluded().then_some(id.clone()))
            .collect();
        ids.sort();
        ids
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedCliFailure {
    pub code: &'static str,
    pub failure_class: AccountFailureClass,
    pub message_prefix: &'static str,
}

fn contains_any_ci(haystack: &str, needles: &[&str]) -> bool {
    let lower = haystack.to_ascii_lowercase();
    needles.iter().any(|n| lower.contains(n))
}

pub fn classify_cli_failure(
    status_code: Option<u16>,
    tags: &[String],
    raw_hint: Option<&str>,
    human_reason: Option<&str>,
    is_api_key_mode: bool,
) -> Option<ClassifiedCliFailure> {
    let combined = format!(
        "{} {}",
        raw_hint.unwrap_or_default(),
        human_reason.unwrap_or_default()
    );
    let tag_has = |needle: &str| {
        tags.iter()
            .any(|t| t.eq_ignore_ascii_case(needle) || t.to_ascii_lowercase().contains(needle))
    };

    if tag_has("os_keychain_locked")
        || tag_has("keychain_locked")
        || contains_any_ci(
            &combined,
            &[
                "errsecinteractionnotallowed",
                "user interaction is not allowed",
                "seckeychain",
                "keychain is locked",
                "keychain locked",
                "keyring is locked",
                "keyring locked",
                "secret service is locked",
                "unable to unlock keychain",
            ],
        )
    {
        return Some(ClassifiedCliFailure {
            code: "os_keychain_locked",
            failure_class: AccountFailureClass::OsKeychainLocked,
            message_prefix: "OS 키체인이 잠겨 있어 인증 정보를 확인할 수 없습니다",
        });
    }

    if tag_has("account_org_mismatch")
        || tag_has("org_mismatch")
        || tag_has("account_mismatch")
        || contains_any_ci(
            &combined,
            &[
                "organization mismatch",
                "org mismatch",
                "account mismatch",
                "wrong organization",
                "different organization",
                "wrong account",
            ],
        )
    {
        return Some(ClassifiedCliFailure {
            code: "account_org_mismatch",
            failure_class: AccountFailureClass::AccountOrgMismatch,
            message_prefix: "로그인된 계정 또는 조직이 이 대화에 고정된 계정과 다릅니다",
        });
    }

    let account_inactive_tag = tags.iter().any(|t| {
        matches!(
            t.to_ascii_lowercase().as_str(),
            "billing_inactive"
                | "subscription_inactive"
                | "subscription_expired"
                | "subscription_canceled"
                | "subscription_cancelled"
                | "plan_expired"
                | "payment_required"
                | "account_deactivated"
                | "account_suspended"
        )
    });
    let explicit_model_tag = tag_has("model_restricted") || tag_has("model_not_allowed");
    let model_restricted = !account_inactive_tag
        && !tag_has("unsupported_model")
        && (explicit_model_tag
            || contains_any_ci(
                &combined,
                &[
                    "model_restricted",
                    "does not have access to model",
                    "does not have access to this model",
                    "not have access to the model",
                    "no access to model",
                    "model is restricted",
                    "model access denied",
                    "model not available on your plan",
                    "model not available on your subscription",
                    "model is not supported on your plan",
                    "model is not supported on this plan",
                    "model is not supported on your subscription",
                    "model is not supported on this subscription",
                    "model is not supported for your account",
                    "not entitled to model",
                    "unsupported for your plan",
                ],
            ));
    if model_restricted {
        return Some(ClassifiedCliFailure {
            code: "model_restricted",
            failure_class: AccountFailureClass::ModelRestricted,
            message_prefix: "선택한 모델은 현재 계정 권한 또는 플랜에서 사용할 수 없습니다",
        });
    }

    let soft_billing_downgrade = is_soft_billing_downgrade_error(&combined)
        || tags.iter().any(|t| is_soft_billing_downgrade_error(t));
    let permanent_billing_inactive = account_inactive_tag
        || tags.iter().any(|t| {
            matches!(
                t.to_ascii_lowercase().as_str(),
                "billing_error" | "no_allowance"
            )
        })
        || is_permanent_account_exclusion_error(&combined);
    let billing_inactive = permanent_billing_inactive
        || (!soft_billing_downgrade
            && status_code == Some(402)
            && contains_any_ci(&combined, HTTP_402_BILLING_WORDING_SIGNALS));
    if billing_inactive {
        return Some(ClassifiedCliFailure {
            code: "billing_inactive",
            failure_class: AccountFailureClass::BillingInactive,
            message_prefix: "구독이 비활성화되었거나 계정이 정지되어 실행할 수 없습니다",
        });
    }

    if tag_has("usage_api_failed")
        || tag_has("usage_fetch_failed")
        || contains_any_ci(
            &combined,
            &[
                "usage api failed",
                "usage endpoint failed",
                "failed to fetch usage",
                "quota api unavailable",
            ],
        )
    {
        return Some(ClassifiedCliFailure {
            code: "usage_api_failed",
            failure_class: AccountFailureClass::UsageApiFailed,
            message_prefix: "사용량 조회에 일시적으로 실패했습니다(로그인은 유지됩니다)",
        });
    }

    let explicit_auth_expiry = tags.iter().any(|t| {
        matches!(
            t.as_str(),
            "token_expired"
                | "login_required"
                | "auth_expired"
                | "token_revoked"
                | "refresh_token_revoked"
                | "invalid_grant"
                | "unauthenticated"
                | "session_expired"
        ) || (is_api_key_mode && t == "invalid_api_key")
    }) || contains_any_ci(
        &combined,
        &[
            "not logged in",
            "please log in",
            "please login",
            "login required",
            "authentication expired",
            "auth expired",
            "token expired",
            "token has expired",
            "oauth token has expired",
            "refresh token expired",
            "refresh token revoked",
            "token_revoked",
            "invalid_grant",
            "re-authenticate",
            "reauthenticate",
            "not authenticated",
            "session has expired",
            "credentials expired",
            "cli login required",
        ],
    ) || (is_api_key_mode
        && contains_any_ci(
            &combined,
            &[
                "invalid api key",
                "invalid_api_key",
                "incorrect api key",
                "api key revoked",
            ],
        ));

    if explicit_auth_expiry {
        return Some(ClassifiedCliFailure {
            code: "auth_required",
            failure_class: AccountFailureClass::CliAuthExpired,
            message_prefix: "인증이 만료되었거나 로그인이 필요합니다",
        });
    }

    let workspace_permission_denied = status_code == Some(403)
        || tags.iter().any(|t| {
            matches!(
                t.as_str(),
                "permission_error"
                    | "permission_denied"
                    | "insufficient_permissions"
                    | "forbidden"
                    | "workspace_permission_denied"
                    | "access_denied"
            )
        })
        || contains_any_ci(
            &combined,
            &[
                "permission_error",
                "permission denied",
                "insufficient permissions",
                "insufficient scope",
                "forbidden",
                "access denied",
                "workspace permission",
                "not permitted to access",
            ],
        );

    if workspace_permission_denied {
        return Some(ClassifiedCliFailure {
            code: "workspace_permission_denied",
            failure_class: AccountFailureClass::WorkspacePermissionDenied,
            message_prefix: "작업 또는 워크스페이스 권한이 거부되었습니다(로그인은 유지됩니다)",
        });
    }

    let network_or_delay = matches!(status_code, Some(408 | 502 | 503 | 504))
        || tag_has("network_error")
        || tag_has("auth_check_delayed")
        || tag_has("timeout")
        || contains_any_ci(
            &combined,
            &[
                "timed out",
                "timeout",
                "econnreset",
                "econnrefused",
                "enotfound",
                "network error",
                "connection reset",
                "connection refused",
                "temporarily unavailable",
                "dns lookup failed",
            ],
        );
    if network_or_delay {
        return Some(ClassifiedCliFailure {
            code: "network_error",
            failure_class: AccountFailureClass::NetworkError,
            message_prefix: "일시적인 네트워크 또는 응답 지연으로 작업을 완료하지 못했습니다",
        });
    }

    if status_code == Some(401)
        || tags
            .iter()
            .any(|t| t == "unauthorized" || t == "authentication_error")
        || contains_any_ci(&combined, &["http 401", "status 401", "401 unauthorized"])
    {
        return Some(ClassifiedCliFailure {
            code: "auth_check_delayed",
            failure_class: AccountFailureClass::AuthCheckDelayed,
            message_prefix: "인증 상태를 확인하는 중 불분명한 401 응답이 발생했습니다(공식 상태를 다시 확인하세요)",
        });
    }

    None
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AuthCheckKey {
    pub host_id: String,
    pub owner_id: String,
    pub provider: String,
    pub account_id: String,
    pub profile_dir: String,
    pub auth_generation: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecheckBackoffState {
    pub attempt: u32,
    pub max_attempts: u32,
    pub next_retry_at: Option<String>,
    pub manual_recheck_required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthCheckResult {
    pub account_id: String,
    pub auth_generation: i64,
    pub verification_state: AccountVerificationState,
    pub isolation_status: AccountIsolationStatus,
    pub identity_source: AccountIdentitySource,
    pub identity_subject: Option<String>,
    pub identity_org: Option<String>,
    pub failure_class: Option<AccountFailureClass>,
    pub error_message: Option<String>,
    pub retry_after_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthCommitOutcome {
    Committed(AuthCheckResult),
    Cancelled,
    RejectedStaleGeneration {
        expected: i64,
        observed: i64,
    },
    RejectedAccountMismatch {
        expected: String,
        observed: String,
    },
    RejectedOrgMismatch {
        expected: String,
        observed: String,
    },
    RejectedDuplicateIdentity {
        existing_account_id: String,
        identity_subject: String,
        identity_org: Option<String>,
    },
}

/// Verified identity fields claimed by an existing provider account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountIdentityClaim<'a> {
    pub account_id: &'a str,
    pub provider_kind: &'a str,
    pub subject: Option<&'a str>,
    pub org: Option<&'a str>,
}

/// Existing account holding the same verified stable identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateAccountIdentity {
    pub existing_account_id: String,
    pub identity_subject: String,
    pub identity_org: Option<String>,
}

/// Normalizes a provider identity token for case-insensitive stable comparison.
pub fn normalize_identity_token(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Finds another non-self account of the same canonical provider claiming the same `(subject, org)`.
pub fn find_duplicate_account_identity(
    existing: &[AccountIdentityClaim<'_>],
    candidate_account_id: &str,
    candidate_provider: &str,
    candidate_subject: Option<&str>,
    candidate_org: Option<&str>,
) -> Option<DuplicateAccountIdentity> {
    let cand_id = candidate_account_id.trim();
    if cand_id.is_empty() {
        return None;
    }
    let cand_subject = normalize_identity_token(candidate_subject)?;
    let cand_org = normalize_identity_token(candidate_org);
    let cand_provider = af_protocol::normalize_provider_key(candidate_provider);
    existing.iter().find_map(|claim| {
        let other_id = claim.account_id.trim();
        if other_id.is_empty() || other_id == cand_id {
            return None;
        }
        if af_protocol::normalize_provider_key(claim.provider_kind) != cand_provider {
            return None;
        }
        let other_subject = normalize_identity_token(claim.subject)?;
        let other_org = normalize_identity_token(claim.org);
        let orgs_conflict = match (&other_org, &cand_org) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        if other_subject == cand_subject && orgs_conflict {
            Some(DuplicateAccountIdentity {
                existing_account_id: other_id.to_string(),
                identity_subject: cand_subject.clone(),
                identity_org: cand_org.clone(),
            })
        } else {
            None
        }
    })
}

const MAX_RETRY_WAIT_SECS: u64 = 86_400;

fn safe_add_secs(base: DateTime<Utc>, secs: u64) -> DateTime<Utc> {
    let clamped = secs.min(MAX_RETRY_WAIT_SECS) as i64;
    base.checked_add_signed(TimeDelta::seconds(clamped))
        .unwrap_or(base)
}

struct InFlightAuthCheck {
    notify: Arc<Notify>,
    result: Mutex<Option<AuthCommitOutcome>>,
}

struct AuthCheckInFlightGuard<'a> {
    in_flight: &'a Mutex<HashMap<AuthCheckKey, Arc<InFlightAuthCheck>>>,
    key: AuthCheckKey,
    slot: Arc<InFlightAuthCheck>,
}

impl Drop for AuthCheckInFlightGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.in_flight.lock()
            && map
                .get(&self.key)
                .is_some_and(|cur| Arc::ptr_eq(cur, &self.slot))
        {
            map.remove(&self.key);
        }
        self.slot.notify.notify_waiters();
    }
}

struct UsageFetchInFlightGuard<'a> {
    in_flight: &'a Mutex<HashMap<UsageCacheKey, Arc<InFlightUsageFetch>>>,
    key: UsageCacheKey,
    slot: Arc<InFlightUsageFetch>,
}

impl Drop for UsageFetchInFlightGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.in_flight.lock()
            && map
                .get(&self.key)
                .is_some_and(|cur| Arc::ptr_eq(cur, &self.slot))
        {
            map.remove(&self.key);
        }
        self.slot.notify.notify_waiters();
    }
}

struct AccountAuthTracker {
    current_generation: i64,
    pinned_subject: Option<String>,
    pinned_org: Option<String>,
    last_committed: Option<AuthCheckResult>,
    backoff_attempt: u32,
    next_retry_at: Option<DateTime<Utc>>,
    offline: bool,
}

impl Default for AccountAuthTracker {
    fn default() -> Self {
        Self {
            current_generation: 1,
            pinned_subject: None,
            pinned_org: None,
            last_committed: None,
            backoff_attempt: 0,
            next_retry_at: None,
            offline: false,
        }
    }
}

pub struct AuthCheckCoordinator {
    clock: Arc<dyn RuntimeClock>,
    in_flight: Mutex<HashMap<AuthCheckKey, Arc<InFlightAuthCheck>>>,
    trackers: Mutex<HashMap<String, AccountAuthTracker>>,
}

impl Default for AuthCheckCoordinator {
    fn default() -> Self {
        Self::with_clock(Arc::new(SystemRuntimeClock))
    }
}

impl AuthCheckCoordinator {
    pub fn with_clock(clock: Arc<dyn RuntimeClock>) -> Self {
        Self {
            clock,
            in_flight: Mutex::new(HashMap::new()),
            trackers: Mutex::new(HashMap::new()),
        }
    }

    pub fn current_generation(&self, account_id: &str) -> i64 {
        self.trackers
            .lock()
            .ok()
            .and_then(|g| g.get(account_id).map(|t| t.current_generation))
            .unwrap_or(1)
    }

    pub fn sync_generation(&self, account_id: &str, generation: i64) {
        if let Ok(mut guard) = self.trackers.lock() {
            let entry = guard.entry(account_id.to_string()).or_default();
            if generation > entry.current_generation {
                entry.current_generation = generation;
                entry.backoff_attempt = 0;
                entry.next_retry_at = None;
            }
        }
    }

    pub fn invalidate_account(&self, account_id: &str, next_generation: i64) {
        if let Ok(mut guard) = self.trackers.lock() {
            let entry = guard.entry(account_id.to_string()).or_default();
            entry.current_generation = entry
                .current_generation
                .saturating_add(1)
                .max(next_generation);
            entry.backoff_attempt = 0;
            entry.next_retry_at = None;
            entry.last_committed = None;
            entry.pinned_subject = None;
            entry.pinned_org = None;
            entry.offline = false;
        }
        if let Ok(mut map) = self.in_flight.lock() {
            map.retain(|k, _| k.account_id != account_id);
        }
    }

    pub fn clear_pin_at_generation(&self, account_id: &str, generation: i64) -> bool {
        if let Ok(mut guard) = self.trackers.lock() {
            let entry = guard.entry(account_id.to_string()).or_default();
            if entry.current_generation > generation {
                return false;
            }
            entry.current_generation = generation;
            entry.backoff_attempt = 0;
            entry.next_retry_at = None;
            entry.last_committed = None;
            entry.pinned_subject = None;
            entry.pinned_org = None;
            entry.offline = false;
        }
        if let Ok(mut map) = self.in_flight.lock() {
            map.retain(|k, _| k.account_id != account_id);
        }
        true
    }

    pub fn pin_expected_identity(
        &self,
        account_id: &str,
        subject: Option<String>,
        org: Option<String>,
    ) {
        if let Ok(mut guard) = self.trackers.lock() {
            let entry = guard.entry(account_id.to_string()).or_default();
            entry.pinned_subject = subject;
            entry.pinned_org = org;
        }
    }

    pub fn set_offline(&self, account_id: &str, offline: bool) {
        if let Ok(mut guard) = self.trackers.lock() {
            let entry = guard.entry(account_id.to_string()).or_default();
            entry.offline = offline;
            if offline {
                entry.next_retry_at = None;
            }
        }
    }

    pub fn reset_backoff_for_manual_recheck(&self, account_id: &str) {
        if let Ok(mut guard) = self.trackers.lock() {
            let entry = guard.entry(account_id.to_string()).or_default();
            entry.backoff_attempt = 0;
            entry.next_retry_at = None;
        }
    }

    pub fn backoff_state(&self, account_id: &str) -> Option<RecheckBackoffState> {
        let guard = self.trackers.lock().ok()?;
        let tracker = guard.get(account_id)?;
        if tracker.backoff_attempt == 0 && tracker.next_retry_at.is_none() {
            return None;
        }
        let max_attempts = AUTH_RECHECK_BACKOFF_SECS.len() as u32;
        Some(RecheckBackoffState {
            attempt: tracker.backoff_attempt,
            max_attempts,
            next_retry_at: tracker.next_retry_at.map(|t| t.to_rfc3339()),
            manual_recheck_required: tracker.backoff_attempt >= max_attempts || tracker.offline,
        })
    }

    pub fn can_auto_recheck_now(&self, account_id: &str) -> bool {
        let Ok(guard) = self.trackers.lock() else {
            return false;
        };
        let Some(tracker) = guard.get(account_id) else {
            return true;
        };
        if tracker.offline {
            return false;
        }
        if tracker.backoff_attempt as usize >= AUTH_RECHECK_BACKOFF_SECS.len() {
            return false;
        }
        match tracker.next_retry_at {
            Some(at) => self.clock.now() >= at,
            None => true,
        }
    }

    pub fn last_committed(&self, account_id: &str) -> Option<AuthCheckResult> {
        self.trackers
            .lock()
            .ok()
            .and_then(|g| g.get(account_id).and_then(|t| t.last_committed.clone()))
    }

    pub fn commit_result(
        &self,
        expected_account_id: &str,
        result: AuthCheckResult,
        provider_floor_secs: u64,
    ) -> AuthCommitOutcome {
        self.commit_result_with_guard(expected_account_id, result, provider_floor_secs, |_| None)
    }

    pub fn commit_result_with_guard<G>(
        &self,
        expected_account_id: &str,
        result: AuthCheckResult,
        provider_floor_secs: u64,
        duplicate_check: G,
    ) -> AuthCommitOutcome
    where
        G: FnOnce(&AuthCheckResult) -> Option<DuplicateAccountIdentity>,
    {
        if result.account_id != expected_account_id {
            return AuthCommitOutcome::RejectedAccountMismatch {
                expected: expected_account_id.to_string(),
                observed: result.account_id,
            };
        }
        let Ok(mut guard) = self.trackers.lock() else {
            return AuthCommitOutcome::Committed(result);
        };
        let entry = guard.entry(expected_account_id.to_string()).or_default();
        if result.auth_generation < entry.current_generation {
            return AuthCommitOutcome::RejectedStaleGeneration {
                expected: entry.current_generation,
                observed: result.auth_generation,
            };
        }
        let obs_org = result.identity_org.as_deref().unwrap_or_default().trim();
        if let Some(pinned_org) = entry.pinned_org.as_deref().map(str::trim)
            && !pinned_org.is_empty()
            && (result.verification_state == AccountVerificationState::Verified
                || !obs_org.is_empty())
            && !pinned_org.eq_ignore_ascii_case(obs_org)
        {
            let mut downgraded = result.clone();
            downgraded.verification_state = AccountVerificationState::Unverified;
            downgraded.failure_class = Some(AccountFailureClass::AccountOrgMismatch);
            entry.last_committed = Some(downgraded);
            entry.backoff_attempt = 0;
            entry.next_retry_at = None;
            return AuthCommitOutcome::RejectedOrgMismatch {
                expected: pinned_org.to_string(),
                observed: obs_org.to_string(),
            };
        }
        if let (Some(pinned_sub), Some(obs_sub)) = (
            entry.pinned_subject.as_deref(),
            result.identity_subject.as_deref(),
        ) && !pinned_sub.is_empty()
            && !obs_sub.is_empty()
            && !pinned_sub.eq_ignore_ascii_case(obs_sub)
        {
            let mut downgraded = result.clone();
            downgraded.verification_state = AccountVerificationState::Unverified;
            downgraded.failure_class = Some(AccountFailureClass::AccountOrgMismatch);
            entry.last_committed = Some(downgraded);
            entry.backoff_attempt = 0;
            entry.next_retry_at = None;
            return AuthCommitOutcome::RejectedAccountMismatch {
                expected: pinned_sub.to_string(),
                observed: obs_sub.to_string(),
            };
        }
        if result.verification_state == AccountVerificationState::Verified
            && result.identity_subject.is_some()
            && let Some(dup) = duplicate_check(&result)
        {
            let mut downgraded = result;
            downgraded.verification_state = AccountVerificationState::Unverified;
            downgraded.failure_class = Some(AccountFailureClass::AccountOrgMismatch);
            downgraded.identity_subject = None;
            downgraded.identity_org = None;
            entry.last_committed = Some(downgraded);
            entry.backoff_attempt = 0;
            entry.next_retry_at = None;
            return AuthCommitOutcome::RejectedDuplicateIdentity {
                existing_account_id: dup.existing_account_id,
                identity_subject: dup.identity_subject,
                identity_org: dup.identity_org,
            };
        }
        entry.current_generation = result.auth_generation;
        if result.failure_class == Some(AccountFailureClass::HostDisconnect) {
            entry.offline = true;
            entry.next_retry_at = None;
            entry.last_committed = Some(result.clone());
            return AuthCommitOutcome::Committed(result);
        }
        let is_transient = result
            .failure_class
            .is_some_and(AccountFailureClass::is_transient_recheckable);
        if is_transient && !entry.offline {
            let idx = entry.backoff_attempt as usize;
            if idx < AUTH_RECHECK_BACKOFF_SECS.len() {
                let base_delay = AUTH_RECHECK_BACKOFF_SECS[idx];
                let retry_after = result.retry_after_secs.unwrap_or(0);
                let delay = base_delay.max(provider_floor_secs).max(retry_after);
                entry.backoff_attempt = entry.backoff_attempt.saturating_add(1);
                entry.next_retry_at = Some(safe_add_secs(self.clock.now(), delay));
            } else {
                entry.next_retry_at = None;
            }
        } else {
            entry.backoff_attempt = 0;
            entry.next_retry_at = None;
            if result.verification_state == AccountVerificationState::Verified {
                entry.offline = false;
                if entry.pinned_subject.is_none() {
                    entry.pinned_subject = result.identity_subject.clone();
                }
                if entry.pinned_org.is_none() {
                    entry.pinned_org = result.identity_org.clone();
                }
            }
        }
        entry.last_committed = Some(result.clone());
        AuthCommitOutcome::Committed(result)
    }

    pub async fn coalesce_check<F, Fut>(
        &self,
        key: AuthCheckKey,
        provider_floor_secs: u64,
        run: F,
    ) -> AuthCommitOutcome
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = AuthCheckResult>,
    {
        self.coalesce_check_with_guard(key, provider_floor_secs, run, |_| None)
            .await
    }

    pub async fn coalesce_check_with_guard<F, Fut, G>(
        &self,
        key: AuthCheckKey,
        provider_floor_secs: u64,
        run: F,
        duplicate_check: G,
    ) -> AuthCommitOutcome
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = AuthCheckResult>,
        G: FnOnce(&AuthCheckResult) -> Option<DuplicateAccountIdentity>,
    {
        let (slot, is_leader) = {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = map.get(&key) {
                (Arc::clone(existing), false)
            } else {
                let created = Arc::new(InFlightAuthCheck {
                    notify: Arc::new(Notify::new()),
                    result: Mutex::new(None),
                });
                map.insert(key.clone(), Arc::clone(&created));
                (created, true)
            }
        };

        if !is_leader {
            let notified = slot.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let outcome = match slot.result.lock().ok().and_then(|g| g.clone()) {
                Some(r) => r,
                None => {
                    notified.await;
                    slot.result
                        .lock()
                        .ok()
                        .and_then(|g| g.clone())
                        .unwrap_or(AuthCommitOutcome::Cancelled)
                }
            };
            let current_gen = self.current_generation(&key.account_id);
            return match outcome {
                AuthCommitOutcome::Committed(ref res) if res.auth_generation < current_gen => {
                    AuthCommitOutcome::RejectedStaleGeneration {
                        expected: current_gen,
                        observed: res.auth_generation,
                    }
                }
                other => other,
            };
        }

        let _guard = AuthCheckInFlightGuard {
            in_flight: &self.in_flight,
            key: key.clone(),
            slot: Arc::clone(&slot),
        };
        let res = run().await;
        let outcome = self.commit_result_with_guard(
            &key.account_id,
            res,
            provider_floor_secs,
            duplicate_check,
        );
        if let Ok(mut guard) = slot.result.lock() {
            *guard = Some(outcome.clone());
        }
        outcome
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UsageCacheKey {
    pub org_id: Option<String>,
    pub host_id: String,
    pub provider: String,
    pub account_id: String,
    pub auth_generation: i64,
    pub window_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsagePolicySnapshot {
    pub data_source: String,
    pub fetched_at: Option<String>,
    pub next_fetch_allowed_at: Option<String>,
    pub resets_at: Option<String>,
    pub validity: String,
    pub unavailable_reason: Option<String>,
    pub min_interval_seconds: u64,
}

impl UsagePolicySnapshot {
    pub fn unavailable(reason: &str, min_interval_seconds: u64) -> Self {
        Self {
            data_source: "unavailable".to_string(),
            fetched_at: None,
            next_fetch_allowed_at: None,
            resets_at: None,
            validity: "unavailable".to_string(),
            unavailable_reason: Some(reason.to_string()),
            min_interval_seconds,
        }
    }
}

#[derive(Debug, Clone)]
pub struct UsageFetchOutcome {
    pub data_source: String,
    pub resets_at: Option<String>,
    pub unavailable_reason: Option<String>,
    pub retry_after_secs: Option<u64>,
    pub succeeded: bool,
}

#[derive(Debug, Clone)]
struct UsageCacheEntry {
    snapshot: UsagePolicySnapshot,
    next_fetch_allowed_at: DateTime<Utc>,
    resets_at: Option<DateTime<Utc>>,
    terminal_no_auto_retry: bool,
}

struct InFlightUsageFetch {
    notify: Arc<Notify>,
    result: Mutex<Option<UsagePolicySnapshot>>,
}

pub struct UsageQueryCache {
    clock: Arc<dyn RuntimeClock>,
    entries: Mutex<HashMap<UsageCacheKey, UsageCacheEntry>>,
    in_flight: Mutex<HashMap<UsageCacheKey, Arc<InFlightUsageFetch>>>,
}

impl Default for UsageQueryCache {
    fn default() -> Self {
        Self::with_clock(Arc::new(SystemRuntimeClock))
    }
}

impl UsageQueryCache {
    pub fn with_clock(clock: Arc<dyn RuntimeClock>) -> Self {
        Self {
            clock,
            entries: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    pub fn min_interval_secs_for_provider(provider: &str, provider_floor_secs: u64) -> u64 {
        let base = crate::providers::SupportedProvider::from_id(provider)
            .map(|p| p.min_usage_fetch_interval_secs())
            .unwrap_or(DEFAULT_USAGE_MIN_INTERVAL_SECS);
        base.max(provider_floor_secs)
    }

    pub fn invalidate_account(&self, account_id: &str) {
        if let Ok(mut guard) = self.in_flight.lock() {
            guard.retain(|k, _| k.account_id != account_id);
            if let Ok(mut entries) = self.entries.lock() {
                entries.retain(|k, _| k.account_id != account_id);
            }
        }
    }

    pub fn peek(&self, key: &UsageCacheKey) -> Option<UsagePolicySnapshot> {
        let now = self.clock.now();
        let guard = self.entries.lock().ok()?;
        let entry = guard.get(key)?;
        let mut snap = entry.snapshot.clone();
        if entry.resets_at.is_some_and(|r| now >= r) && snap.validity == "fresh" {
            snap.validity = "expired".to_string();
        } else if now >= entry.next_fetch_allowed_at && snap.validity == "fresh" {
            snap.validity = "stale".to_string();
        }
        Some(snap)
    }

    pub async fn get_or_fetch<F, Fut>(
        &self,
        key: UsageCacheKey,
        provider_floor_secs: u64,
        manual_refresh: bool,
        fetcher: F,
    ) -> UsagePolicySnapshot
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = UsageFetchOutcome>,
    {
        let min_interval = Self::min_interval_secs_for_provider(&key.provider, provider_floor_secs);
        let now = self.clock.now();

        if let Ok(guard) = self.entries.lock()
            && let Some(entry) = guard.get(&key)
        {
            if now < entry.next_fetch_allowed_at {
                return entry.snapshot.clone();
            }
            let reset_elapsed = entry.resets_at.is_some_and(|r| now >= r);
            if !manual_refresh && entry.terminal_no_auto_retry && !reset_elapsed {
                return entry.snapshot.clone();
            }
        }

        let (slot, is_leader) = {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = map.get(&key) {
                (Arc::clone(existing), false)
            } else {
                let created = Arc::new(InFlightUsageFetch {
                    notify: Arc::new(Notify::new()),
                    result: Mutex::new(None),
                });
                map.insert(key.clone(), Arc::clone(&created));
                (created, true)
            }
        };

        if !is_leader {
            let notified = slot.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(done) = slot.result.lock().ok().and_then(|g| g.clone()) {
                return done;
            }
            notified.await;
            return slot
                .result
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .unwrap_or_else(|| UsagePolicySnapshot::unavailable("fetch_failed", min_interval));
        }

        let _guard = UsageFetchInFlightGuard {
            in_flight: &self.in_flight,
            key: key.clone(),
            slot: Arc::clone(&slot),
        };
        let outcome = fetcher().await;
        let finished_at = self.clock.now();
        let prev_fetched_at = self
            .entries
            .lock()
            .ok()
            .and_then(|g| g.get(&key).and_then(|e| e.snapshot.fetched_at.clone()));

        let wait_secs = outcome
            .retry_after_secs
            .unwrap_or(min_interval)
            .max(min_interval);
        let next_allowed = safe_add_secs(finished_at, wait_secs);
        let resets_dt = outcome
            .resets_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc));

        let terminal_no_auto_retry = matches!(
            outcome.unavailable_reason.as_deref(),
            Some("auth_failed" | "manual_only" | "not_supported")
        );

        let snapshot = if outcome.succeeded {
            UsagePolicySnapshot {
                data_source: outcome.data_source,
                fetched_at: Some(finished_at.to_rfc3339()),
                next_fetch_allowed_at: Some(next_allowed.to_rfc3339()),
                resets_at: outcome.resets_at.clone(),
                validity: "fresh".to_string(),
                unavailable_reason: None,
                min_interval_seconds: min_interval,
            }
        } else {
            let validity = if prev_fetched_at.is_some() {
                "stale".to_string()
            } else {
                "unavailable".to_string()
            };
            UsagePolicySnapshot {
                data_source: if prev_fetched_at.is_some() {
                    outcome.data_source
                } else {
                    "unavailable".to_string()
                },
                fetched_at: prev_fetched_at,
                next_fetch_allowed_at: Some(next_allowed.to_rfc3339()),
                resets_at: outcome.resets_at.clone(),
                validity,
                unavailable_reason: outcome
                    .unavailable_reason
                    .or_else(|| Some("fetch_failed".to_string())),
                min_interval_seconds: min_interval,
            }
        };

        if let Ok(active) = self.in_flight.lock()
            && active
                .get(&key)
                .is_some_and(|current| Arc::ptr_eq(current, &slot))
            && let Ok(mut guard) = self.entries.lock()
        {
            guard.insert(
                key.clone(),
                UsageCacheEntry {
                    snapshot: snapshot.clone(),
                    next_fetch_allowed_at: next_allowed,
                    resets_at: resets_dt,
                    terminal_no_auto_retry,
                },
            );
        }
        if let Ok(mut guard) = slot.result.lock() {
            *guard = Some(snapshot.clone());
        }
        snapshot
    }
}

pub fn parse_retry_after_seconds(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs.min(MAX_RETRY_WAIT_SECS));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(trimmed) {
        let delta = dt.with_timezone(&Utc).signed_duration_since(Utc::now());
        return Some((delta.num_seconds().max(0) as u64).min(MAX_RETRY_WAIT_SECS));
    }
    for prefix in ["retry-after:", "retry_after:", "retry after "] {
        if let Some(pos) = trimmed.to_ascii_lowercase().find(prefix) {
            let tail = &trimmed[pos + prefix.len()..];
            let digits: String = tail
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(secs) = digits.parse::<u64>() {
                return Some(secs.min(MAX_RETRY_WAIT_SECS));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn classifies_403_and_permission_error_without_false_auth_required() {
        let perm = classify_cli_failure(
            Some(403),
            &["permission_error".to_string()],
            Some("permission_error: insufficient workspace scope"),
            None,
            false,
        )
        .expect("classified");
        assert_eq!(perm.code, "workspace_permission_denied");
        assert_eq!(
            perm.failure_class,
            AccountFailureClass::WorkspacePermissionDenied
        );
        assert!(!perm.failure_class.requires_relogin());

        let model = classify_cli_failure(
            Some(403),
            &[],
            Some("Your organization does not have access to model o3-pro"),
            None,
            false,
        )
        .expect("classified");
        assert_eq!(model.code, "model_restricted");
        assert_eq!(model.failure_class, AccountFailureClass::ModelRestricted);
        assert!(!model.failure_class.requires_relogin());

        let keychain = classify_cli_failure(
            None,
            &[],
            Some("Keychain is locked (errSecInteractionNotAllowed)"),
            None,
            false,
        )
        .expect("classified");
        assert_eq!(keychain.code, "os_keychain_locked");
        assert_eq!(
            keychain.failure_class,
            AccountFailureClass::OsKeychainLocked
        );

        let ambiguous_401 = classify_cli_failure(
            Some(401),
            &["unauthorized".to_string()],
            Some("HTTP 401 gateway blip"),
            None,
            false,
        )
        .expect("classified");
        assert_eq!(ambiguous_401.code, "auth_check_delayed");
        assert_eq!(
            ambiguous_401.failure_class,
            AccountFailureClass::AuthCheckDelayed
        );
        assert!(!ambiguous_401.failure_class.requires_relogin());

        let expired = classify_cli_failure(
            Some(401),
            &["token_expired".to_string()],
            Some("OAuth token has expired, please log in"),
            None,
            false,
        )
        .expect("classified");
        assert_eq!(expired.code, "auth_required");
        assert_eq!(expired.failure_class, AccountFailureClass::CliAuthExpired);
        assert!(expired.failure_class.requires_relogin());
    }

    #[test]
    fn classifies_billing_inactive_permanent_exclusions_client_blocks_and_downgrade_tracker() {
        assert_eq!(AccountFailureClass::ALL.len(), 13);
        assert_eq!(
            AccountFailureClass::parse("billing_inactive"),
            Some(AccountFailureClass::BillingInactive)
        );
        assert_eq!(
            AccountFailureClass::BillingInactive.as_str(),
            "billing_inactive"
        );
        assert!(AccountFailureClass::BillingInactive.is_permanent_exclusion());

        for sample in [
            "billing_inactive",
            "billing_error",
            "no_allowance",
            "no subscription allowance",
            "billing_error: quota api unavailable",
            "subscription_inactive",
            "subscription_expired",
            "No active subscription found",
            "Your plan expired yesterday",
            "HTTP 402 Payment Required",
            "account_deactivated by workspace admin",
            "account_suspended",
        ] {
            assert!(is_permanent_account_exclusion_error(sample), "{sample}");
            let classified = classify_cli_failure(None, &[], Some(sample), None, false)
                .expect("classified billing inactive");
            assert_eq!(classified.code, "billing_inactive", "{sample}");
            assert_eq!(
                classified.failure_class,
                AccountFailureClass::BillingInactive,
                "{sample}"
            );
        }

        for auth_sample in [
            "token_revoked",
            "refresh_token_revoked",
            "invalid_grant: token_revoked, please re-authenticate",
        ] {
            assert!(
                !is_permanent_account_exclusion_error(auth_sample),
                "{auth_sample}"
            );
            let classified = classify_cli_failure(None, &[], Some(auth_sample), None, false)
                .expect("classified auth expired");
            assert_eq!(classified.code, "auth_required", "{auth_sample}");
            assert_eq!(
                classified.failure_class,
                AccountFailureClass::CliAuthExpired,
                "{auth_sample}"
            );
        }

        assert!(
            classify_cli_failure(Some(402), &[], Some("upstream glitch"), None, false).is_none()
        );
        for soft_402 in [
            "billing_past_due",
            "payment_past_due",
            "subscription_grace_period",
            "plan_downgraded: billing tier changed",
        ] {
            assert!(
                classify_cli_failure(Some(402), &[], Some(soft_402), None, false).is_none(),
                "{soft_402}"
            );
        }
        let http_402 =
            classify_cli_failure(Some(402), &[], Some("billing payment overdue"), None, false)
                .expect("402 with billing wording classified");
        assert_eq!(http_402.failure_class, AccountFailureClass::BillingInactive);

        for (tags, msg) in [
            (
                vec!["model_restricted".to_string()],
                "billing_error: restricted model",
            ),
            (vec![], "model_restricted for requested tier"),
            (vec![], "model not available on your subscription"),
            (vec![], "model is not supported on this subscription"),
        ] {
            let classified = classify_cli_failure(Some(402), &tags, Some(msg), None, false)
                .expect("402 model restricted classified");
            assert_eq!(classified.code, "model_restricted", "{msg}");
            assert_eq!(
                classified.failure_class,
                AccountFailureClass::ModelRestricted,
                "{msg}"
            );
        }
        for msg in ["billing_error", "no_allowance"] {
            let classified = classify_cli_failure(Some(402), &[], Some(msg), None, false)
                .expect("402 billing classified");
            assert_eq!(classified.code, "billing_inactive", "{msg}");
            assert_eq!(
                classified.failure_class,
                AccountFailureClass::BillingInactive,
                "{msg}"
            );
        }

        for (status, tags, msg) in [
            (
                Some(402),
                vec!["subscription_expired".to_string()],
                "Your organization does not have access to this service because your subscription expired.",
            ),
            (
                None,
                vec!["subscription_expired".to_string()],
                "organization does not have access to this workspace",
            ),
            (
                Some(402),
                vec![],
                "billing payment required: organization does not have access to this workspace",
            ),
            (
                Some(402),
                vec!["billing_inactive".to_string()],
                "model not available on your subscription",
            ),
            (
                None,
                vec!["account_suspended".to_string()],
                "organization does not have access to model gpt-x",
            ),
        ] {
            let classified = classify_cli_failure(status, &tags, Some(msg), None, false)
                .expect("permanent billing must not be shadowed");
            assert_eq!(classified.code, "billing_inactive", "{msg}");
            assert_eq!(
                classified.failure_class,
                AccountFailureClass::BillingInactive,
                "{msg}"
            );
        }
        for (status, tags, msg) in [
            (
                None,
                vec![],
                "organization does not have access to model gpt-x",
            ),
            (
                None,
                vec![],
                "organization does not have access to this model",
            ),
            (Some(402), vec![], "model not available on your plan"),
            (
                Some(402),
                vec![],
                "model not available on your subscription",
            ),
            (
                Some(402),
                vec!["model_restricted".to_string()],
                "billing payment required",
            ),
            (Some(402), vec![], "model is not supported on your plan"),
            (Some(402), vec![], "model is not supported on this plan"),
            (
                Some(402),
                vec![],
                "model is not supported on your subscription",
            ),
            (Some(402), vec![], "model is not supported for your account"),
        ] {
            let classified = classify_cli_failure(status, &tags, Some(msg), None, false)
                .expect("model-specific restriction classified");
            assert_eq!(classified.code, "model_restricted", "{msg}");
            assert_eq!(
                classified.failure_class,
                AccountFailureClass::ModelRestricted,
                "{msg}"
            );
        }

        for (status, tags, msg) in [
            (
                Some(400),
                vec!["unsupported_model".to_string()],
                "model is not supported",
            ),
            (
                Some(400),
                vec!["unsupported_model".to_string()],
                "model is not supported on your plan",
            ),
            (Some(400), vec![], "model is not supported"),
        ] {
            assert!(
                classify_cli_failure(status, &tags, Some(msg), None, false).is_none(),
                "unsupported_model must not be classified as model_restricted: {msg}"
            );
        }

        for block_msg in [
            "client_access_disabled: third-party client blocked",
            "client_blocked due to policy",
            "Blocked by terms of service",
            "tos_violation detected",
            "Access from this client is disabled",
        ] {
            assert!(is_client_access_disabled_error(block_msg), "{block_msg}");
        }
        assert!(!is_client_access_disabled_error("rate limit exceeded"));
        assert!(!is_permanent_account_exclusion_error("rate limit exceeded"));

        let tracker = BillingDowngradeTracker::new();
        assert_eq!(tracker.status("acc-1"), BillingExclusionStatus::Active);
        assert!(!tracker.is_excluded("acc-1"));

        assert_eq!(
            tracker.record_error_hint("acc-unrelated", "rate limit exceeded"),
            BillingExclusionStatus::Active
        );
        assert_eq!(
            tracker.record_error_hint("acc-unrelated", "rate limit exceeded"),
            BillingExclusionStatus::Active
        );
        assert!(!tracker.is_excluded("acc-unrelated"));

        let first = tracker.record_error_hint("acc-1", "billing_past_due");
        assert_eq!(
            first,
            BillingExclusionStatus::SoftWarning {
                consecutive_observations: 1
            }
        );
        assert!(!tracker.is_excluded("acc-1"));

        let second = tracker.record_error_hint("acc-1", "plan_downgraded");
        assert_eq!(second, BillingExclusionStatus::ExcludedConfirmedDowngrade);
        assert!(tracker.is_excluded("acc-1"));
        assert_eq!(tracker.excluded_account_ids(), vec!["acc-1".to_string()]);

        tracker.record_verified("acc-1");
        assert_eq!(tracker.status("acc-1"), BillingExclusionStatus::Active);
        assert!(!tracker.is_excluded("acc-1"));

        let perm = tracker.record_error_hint("acc-2", "subscription_expired");
        assert_eq!(perm, BillingExclusionStatus::ExcludedPermanent);
        assert!(tracker.is_excluded("acc-2"));

        tracker.record_verified("acc-2");
        assert!(!tracker.is_excluded("acc-2"));
    }

    #[tokio::test]
    async fn four_concurrent_clients_coalesce_auth_check_and_respect_backoff_and_generation() {
        let start = DateTime::parse_from_rfc3339("2026-12-20T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let clock = Arc::new(ManualRuntimeClock::new(start));
        let coord = Arc::new(AuthCheckCoordinator::with_clock(clock.clone()));
        let calls = Arc::new(AtomicUsize::new(0));
        let key = AuthCheckKey {
            host_id: "host-1".to_string(),
            owner_id: "owner-1".to_string(),
            provider: "codex".to_string(),
            account_id: "acc-1".to_string(),
            profile_dir: "profiles/acc-1".to_string(),
            auth_generation: 1,
        };
        let mut handles = Vec::new();
        for _ in 0..4 {
            let c = Arc::clone(&coord);
            let k = key.clone();
            let counter = Arc::clone(&calls);
            handles.push(tokio::spawn(async move {
                c.coalesce_check(k, 0, || async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    AuthCheckResult {
                        account_id: "acc-1".to_string(),
                        auth_generation: 1,
                        verification_state: AccountVerificationState::Unverified,
                        isolation_status: AccountIsolationStatus::IsolatedVerified,
                        identity_source: AccountIdentitySource::CliStatus,
                        identity_subject: None,
                        identity_org: None,
                        failure_class: Some(AccountFailureClass::NetworkError),
                        error_message: Some("timeout".to_string()),
                        retry_after_secs: None,
                    }
                })
                .await
            }));
        }
        for h in handles {
            let _ = h.await.expect("join");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let b1 = coord.backoff_state("acc-1").expect("backoff 1");
        assert_eq!(b1.attempt, 1);
        assert!(!b1.manual_recheck_required);
        assert!(!coord.can_auto_recheck_now("acc-1"));
        clock.advance_secs(2);
        assert!(coord.can_auto_recheck_now("acc-1"));

        for expected_delay in [10_i64, 30_i64] {
            let _ = coord.commit_result(
                "acc-1",
                AuthCheckResult {
                    account_id: "acc-1".to_string(),
                    auth_generation: 1,
                    verification_state: AccountVerificationState::Unverified,
                    isolation_status: AccountIsolationStatus::IsolatedVerified,
                    identity_source: AccountIdentitySource::CliStatus,
                    identity_subject: None,
                    identity_org: None,
                    failure_class: Some(AccountFailureClass::NetworkError),
                    error_message: Some("timeout".to_string()),
                    retry_after_secs: None,
                },
                0,
            );
            assert!(!coord.can_auto_recheck_now("acc-1"));
            clock.advance_secs(expected_delay);
        }
        let b3 = coord.backoff_state("acc-1").expect("backoff 3");
        assert_eq!(b3.attempt, 3);
        assert!(b3.manual_recheck_required);
        assert!(!coord.can_auto_recheck_now("acc-1"));

        coord.invalidate_account("acc-1", 2);
        let stale = coord.commit_result(
            "acc-1",
            AuthCheckResult {
                account_id: "acc-1".to_string(),
                auth_generation: 1,
                verification_state: AccountVerificationState::NeedsLogin,
                isolation_status: AccountIsolationStatus::IsolatedVerified,
                identity_source: AccountIdentitySource::CliStatus,
                identity_subject: None,
                identity_org: None,
                failure_class: Some(AccountFailureClass::CliAuthExpired),
                error_message: Some("late stale failure".to_string()),
                retry_after_secs: None,
            },
            0,
        );
        assert!(matches!(
            stale,
            AuthCommitOutcome::RejectedStaleGeneration {
                expected: 2,
                observed: 1
            }
        ));

        let wrong_account = coord.commit_result(
            "acc-1",
            AuthCheckResult {
                account_id: "acc-2".to_string(),
                auth_generation: 2,
                verification_state: AccountVerificationState::Verified,
                isolation_status: AccountIsolationStatus::IsolatedVerified,
                identity_source: AccountIdentitySource::CliStatus,
                identity_subject: Some("user2@example.com".to_string()),
                identity_org: Some("org-2".to_string()),
                failure_class: None,
                error_message: None,
                retry_after_secs: None,
            },
            0,
        );
        assert!(matches!(
            wrong_account,
            AuthCommitOutcome::RejectedAccountMismatch { .. }
        ));

        coord.pin_expected_identity(
            "acc-1",
            Some("user1@example.com".to_string()),
            Some("org-1".to_string()),
        );
        for (verification_state, failure_class, subject, org) in [
            (
                AccountVerificationState::NeedsLogin,
                AccountFailureClass::CliAuthExpired,
                "user1@example.com",
                None,
            ),
            (
                AccountVerificationState::Unverified,
                AccountFailureClass::OsKeychainLocked,
                "user-1",
                None,
            ),
            (
                AccountVerificationState::Unverified,
                AccountFailureClass::AuthCheckDelayed,
                "user-1",
                Some(" "),
            ),
        ] {
            let id = failure_class.as_str();
            coord.pin_expected_identity(id, Some(subject.into()), Some("org-1".into()));
            let result = AuthCheckResult {
                account_id: id.into(),
                auth_generation: 2,
                verification_state,
                isolation_status: AccountIsolationStatus::Unverified,
                identity_source: AccountIdentitySource::CliStatus,
                identity_subject: Some(subject.into()),
                identity_org: org.map(str::to_owned),
                failure_class: Some(failure_class),
                error_message: None,
                retry_after_secs: None,
            };
            let AuthCommitOutcome::Committed(preserved) =
                coord.commit_result(id, result.clone(), 0)
            else {
                panic!("lost {failure_class:?}");
            };
            assert_eq!(preserved.verification_state, verification_state);
            assert_eq!(preserved.failure_class, Some(failure_class));
            assert!(matches!(
                coord.commit_result(
                    id,
                    AuthCheckResult {
                        identity_org: Some("org-2".into()),
                        ..result
                    },
                    0
                ),
                AuthCommitOutcome::RejectedOrgMismatch { .. }
            ));
        }
        for org in [Some("org-wrong"), None, Some(" ")] {
            let wrong_org = coord.commit_result(
                "acc-1",
                AuthCheckResult {
                    account_id: "acc-1".to_string(),
                    auth_generation: 2,
                    verification_state: AccountVerificationState::Verified,
                    isolation_status: AccountIsolationStatus::IsolatedVerified,
                    identity_source: AccountIdentitySource::CliStatus,
                    identity_subject: Some("user1@example.com".to_string()),
                    identity_org: org.map(str::to_owned),
                    failure_class: None,
                    error_message: None,
                    retry_after_secs: None,
                },
                0,
            );
            assert!(matches!(
                wrong_org,
                AuthCommitOutcome::RejectedOrgMismatch { .. }
            ));
        }
        assert_eq!(
            coord
                .last_committed("acc-1")
                .expect("downgraded state")
                .verification_state,
            AccountVerificationState::Unverified
        );
    }

    #[tokio::test]
    async fn usage_cache_coalesces_four_clients_and_enforces_60s_and_300s_agy_floors() {
        let start = DateTime::parse_from_rfc3339("2026-12-20T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let clock = Arc::new(ManualRuntimeClock::new(start));
        let cache = Arc::new(UsageQueryCache::with_clock(clock.clone()));
        let calls = Arc::new(AtomicUsize::new(0));
        let key = UsageCacheKey {
            org_id: None,
            host_id: "host-1".to_string(),
            provider: "agy".to_string(),
            account_id: "acc-agy-1".to_string(),
            auth_generation: 1,
            window_scope: "default".to_string(),
        };
        let mut handles = Vec::new();
        for _ in 0..4 {
            let c = Arc::clone(&cache);
            let k = key.clone();
            let counter = Arc::clone(&calls);
            handles.push(tokio::spawn(async move {
                c.get_or_fetch(k, 300, false, || async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    UsageFetchOutcome {
                        data_source: "official_cli".to_string(),
                        resets_at: Some("2026-12-20T05:00:00Z".to_string()),
                        unavailable_reason: None,
                        retry_after_secs: None,
                        succeeded: true,
                    }
                })
                .await
            }));
        }
        for h in handles {
            let snap = h.await.expect("join");
            assert_eq!(snap.min_interval_seconds, 300);
            assert_eq!(snap.validity, "fresh");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        clock.advance_secs(299);
        let cached = cache
            .get_or_fetch(key.clone(), 300, true, || async {
                calls.fetch_add(1, Ordering::SeqCst);
                UsageFetchOutcome {
                    data_source: "official_cli".to_string(),
                    resets_at: None,
                    unavailable_reason: None,
                    retry_after_secs: None,
                    succeeded: true,
                }
            })
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(cached.validity, "fresh");

        clock.advance_secs(2);
        let _ = cache
            .get_or_fetch(key, 300, true, || async {
                calls.fetch_add(1, Ordering::SeqCst);
                UsageFetchOutcome {
                    data_source: "official_cli".to_string(),
                    resets_at: None,
                    unavailable_reason: Some("rate_limited".to_string()),
                    retry_after_secs: Some(600),
                    succeeded: false,
                }
            })
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn cancelled_leader_wakes_followers_and_follower_sees_org_mismatch_rejection() {
        let start = DateTime::parse_from_rfc3339("2026-12-20T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let clock = Arc::new(ManualRuntimeClock::new(start));
        let coord = Arc::new(AuthCheckCoordinator::with_clock(clock.clone()));
        let key = AuthCheckKey {
            host_id: "h1".to_string(),
            owner_id: "o1".to_string(),
            provider: "claude".to_string(),
            account_id: "acc-cancel".to_string(),
            profile_dir: "profiles/acc-cancel".to_string(),
            auth_generation: 1,
        };

        let leader_started = Arc::new(Notify::new());
        let c1 = Arc::clone(&coord);
        let k1 = key.clone();
        let ls = Arc::clone(&leader_started);
        let leader = tokio::spawn(async move {
            c1.coalesce_check(k1, 0, || async move {
                ls.notify_one();
                tokio::time::sleep(Duration::from_secs(60)).await;
                AuthCheckResult {
                    account_id: "acc-cancel".to_string(),
                    auth_generation: 1,
                    verification_state: AccountVerificationState::Verified,
                    isolation_status: AccountIsolationStatus::IsolatedVerified,
                    identity_source: AccountIdentitySource::CliStatus,
                    identity_subject: None,
                    identity_org: None,
                    failure_class: None,
                    error_message: None,
                    retry_after_secs: None,
                }
            })
            .await
        });
        leader_started.notified().await;

        let c2 = Arc::clone(&coord);
        let k2 = key.clone();
        let follower = tokio::spawn(async move {
            c2.coalesce_check(k2, 0, || async move {
                panic!("follower must not run leader closure while leader is active");
            })
            .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        leader.abort();
        let follower_res = tokio::time::timeout(Duration::from_secs(2), follower)
            .await
            .expect("follower must wake when leader is cancelled")
            .expect("join");
        assert!(matches!(follower_res, AuthCommitOutcome::Cancelled));

        let host_down = coord.commit_result(
            "acc-cancel",
            AuthCheckResult {
                account_id: "acc-cancel".to_string(),
                auth_generation: 1,
                verification_state: AccountVerificationState::Unverified,
                isolation_status: AccountIsolationStatus::IsolatedVerified,
                identity_source: AccountIdentitySource::None,
                identity_subject: None,
                identity_org: None,
                failure_class: Some(AccountFailureClass::HostDisconnect),
                error_message: Some("host disconnected".to_string()),
                retry_after_secs: None,
            },
            0,
        );
        assert!(matches!(host_down, AuthCommitOutcome::Committed(_)));
        assert!(!coord.can_auto_recheck_now("acc-cancel"));
        coord.invalidate_account("acc-cancel", 2);
        assert!(coord.can_auto_recheck_now("acc-cancel"));

        coord.pin_expected_identity(
            "acc-org",
            Some("u1@example.com".to_string()),
            Some("org-good".to_string()),
        );
        let org_key = AuthCheckKey {
            host_id: "h1".to_string(),
            owner_id: "o1".to_string(),
            provider: "claude".to_string(),
            account_id: "acc-org".to_string(),
            profile_dir: "profiles/acc-org".to_string(),
            auth_generation: 1,
        };
        let ca = Arc::clone(&coord);
        let ka = org_key.clone();
        let cb = Arc::clone(&coord);
        let kb = org_key;
        let (out_a, out_b) = tokio::join!(
            ca.coalesce_check(ka, 0, || async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                AuthCheckResult {
                    account_id: "acc-org".to_string(),
                    auth_generation: 1,
                    verification_state: AccountVerificationState::Verified,
                    isolation_status: AccountIsolationStatus::IsolatedVerified,
                    identity_source: AccountIdentitySource::CliStatus,
                    identity_subject: Some("u1@example.com".to_string()),
                    identity_org: Some("org-bad".to_string()),
                    failure_class: None,
                    error_message: None,
                    retry_after_secs: None,
                }
            }),
            cb.coalesce_check(kb, 0, || async {
                AuthCheckResult {
                    account_id: "acc-org".to_string(),
                    auth_generation: 1,
                    verification_state: AccountVerificationState::Verified,
                    isolation_status: AccountIsolationStatus::IsolatedVerified,
                    identity_source: AccountIdentitySource::CliStatus,
                    identity_subject: Some("u1@example.com".to_string()),
                    identity_org: Some("org-bad".to_string()),
                    failure_class: None,
                    error_message: None,
                    retry_after_secs: None,
                }
            })
        );
        assert!(matches!(
            out_a,
            AuthCommitOutcome::RejectedOrgMismatch { .. }
        ));
        assert!(matches!(
            out_b,
            AuthCommitOutcome::RejectedOrgMismatch { .. }
        ));

        let cache = UsageQueryCache::with_clock(clock.clone());
        let ukey = UsageCacheKey {
            org_id: None,
            host_id: "h1".to_string(),
            provider: "claude".to_string(),
            account_id: "acc-past-reset".to_string(),
            auth_generation: 1,
            window_scope: "default".to_string(),
        };
        let fetch_count = Arc::new(AtomicUsize::new(0));
        let fc1 = Arc::clone(&fetch_count);
        let _ = cache
            .get_or_fetch(ukey.clone(), 60, false, || async move {
                fc1.fetch_add(1, Ordering::SeqCst);
                UsageFetchOutcome {
                    data_source: "official_cli".to_string(),
                    resets_at: Some("2020-01-01T00:00:00Z".to_string()),
                    unavailable_reason: None,
                    retry_after_secs: Some(u64::MAX),
                    succeeded: true,
                }
            })
            .await;
        let fc2 = Arc::clone(&fetch_count);
        let _ = cache
            .get_or_fetch(ukey, 60, true, || async move {
                fc2.fetch_add(1, Ordering::SeqCst);
                UsageFetchOutcome {
                    data_source: "official_cli".to_string(),
                    resets_at: None,
                    unavailable_reason: None,
                    retry_after_secs: None,
                    succeeded: true,
                }
            })
            .await;
        assert_eq!(
            fetch_count.load(Ordering::SeqCst),
            1,
            "past resets_at must never bypass min-interval or Retry-After floor"
        );
    }

    #[test]
    fn duplicate_identity_detection_scopes_by_provider_subject_and_org() {
        let existing = vec![
            AccountIdentityClaim {
                account_id: "acc-1",
                provider_kind: "claude",
                subject: Some("user-a@example.test"),
                org: Some("org-1"),
            },
            AccountIdentityClaim {
                account_id: "acc-2",
                provider_kind: "codex",
                subject: Some("user-b@example.test"),
                org: None,
            },
            AccountIdentityClaim {
                account_id: "acc-3",
                provider_kind: "claude",
                subject: None,
                org: Some("org-1"),
            },
        ];

        let dup = find_duplicate_account_identity(
            &existing,
            "acc-new",
            "claude-code",
            Some("  USER-A@Example.Test "),
            Some(" ORG-1 "),
        )
        .expect("canonical alias with same subject and org must collide");
        assert_eq!(dup.existing_account_id, "acc-1");
        assert_eq!(dup.identity_subject, "user-a@example.test");
        assert_eq!(dup.identity_org.as_deref(), Some("org-1"));

        assert!(
            find_duplicate_account_identity(
                &existing,
                "acc-1",
                "claude",
                Some("user-a@example.test"),
                Some("org-1"),
            )
            .is_none()
        );
        assert!(
            find_duplicate_account_identity(
                &existing,
                "acc-new",
                "claude",
                Some("user-a@example.test"),
                Some("org-2"),
            )
            .is_none()
        );
        assert!(
            find_duplicate_account_identity(
                &existing,
                "acc-new",
                "codex",
                Some("user-a@example.test"),
                Some("org-1"),
            )
            .is_none()
        );
        assert!(
            find_duplicate_account_identity(&existing, "acc-new", "claude", None, Some("org-1"))
                .is_none()
        );
        assert!(
            find_duplicate_account_identity(
                &existing,
                "acc-new",
                "claude",
                Some("   "),
                Some("org-1"),
            )
            .is_none()
        );
        let missing_org_dup = find_duplicate_account_identity(
            &existing,
            "acc-new",
            "claude",
            Some("user-a@example.test"),
            None,
        )
        .expect("missing org must fail closed against existing same subject");
        assert_eq!(missing_org_dup.existing_account_id, "acc-1");
    }

    #[test]
    fn commit_result_with_guard_rejects_duplicate_without_poisoning_pin() {
        let clock = Arc::new(ManualRuntimeClock::new(Utc::now()));
        let coord = AuthCheckCoordinator::with_clock(clock);
        coord.sync_generation("acc-2", 1);

        let dup_attempt = AuthCheckResult {
            account_id: "acc-2".to_string(),
            auth_generation: 1,
            verification_state: AccountVerificationState::Verified,
            isolation_status: AccountIsolationStatus::IsolatedVerified,
            identity_source: AccountIdentitySource::CliStatus,
            identity_subject: Some("dup@example.test".to_string()),
            identity_org: Some("org-1".to_string()),
            failure_class: None,
            error_message: None,
            retry_after_secs: None,
        };
        let outcome = coord.commit_result_with_guard("acc-2", dup_attempt, 60, |res| {
            find_duplicate_account_identity(
                &[AccountIdentityClaim {
                    account_id: "acc-1",
                    provider_kind: "claude",
                    subject: Some("dup@example.test"),
                    org: Some("org-1"),
                }],
                "acc-2",
                "claude",
                res.identity_subject.as_deref(),
                res.identity_org.as_deref(),
            )
        });
        assert!(matches!(
            outcome,
            AuthCommitOutcome::RejectedDuplicateIdentity {
                existing_account_id,
                ..
            } if existing_account_id == "acc-1"
        ));

        let valid_retry = AuthCheckResult {
            account_id: "acc-2".to_string(),
            auth_generation: 1,
            verification_state: AccountVerificationState::Verified,
            isolation_status: AccountIsolationStatus::IsolatedVerified,
            identity_source: AccountIdentitySource::CliStatus,
            identity_subject: Some("fresh@example.test".to_string()),
            identity_org: Some("org-2".to_string()),
            failure_class: None,
            error_message: None,
            retry_after_secs: None,
        };
        let retry_outcome = coord.commit_result_with_guard("acc-2", valid_retry, 60, |_| None);
        assert!(matches!(
            retry_outcome,
            AuthCommitOutcome::Committed(res)
                if res.verification_state == AccountVerificationState::Verified
                    && res.identity_subject.as_deref() == Some("fresh@example.test")
        ));
    }

    #[test]
    fn clear_pin_at_generation_never_rewinds_after_concurrent_logout() {
        let clock = Arc::new(ManualRuntimeClock::new(Utc::now()));
        let coord = AuthCheckCoordinator::with_clock(clock);
        coord.sync_generation("acc-r", 2);
        coord.pin_expected_identity("acc-r", Some("old@example.test".to_string()), None);

        coord.invalidate_account("acc-r", 3);
        assert_eq!(coord.current_generation("acc-r"), 3);

        assert!(!coord.clear_pin_at_generation("acc-r", 2));
        assert_eq!(coord.current_generation("acc-r"), 3);

        let stale = AuthCheckResult {
            account_id: "acc-r".to_string(),
            auth_generation: 2,
            verification_state: AccountVerificationState::Verified,
            isolation_status: AccountIsolationStatus::IsolatedVerified,
            identity_source: AccountIdentitySource::CliStatus,
            identity_subject: Some("old@example.test".to_string()),
            identity_org: None,
            failure_class: None,
            error_message: None,
            retry_after_secs: None,
        };
        assert!(matches!(
            coord.commit_result("acc-r", stale, 60),
            AuthCommitOutcome::RejectedStaleGeneration {
                expected: 3,
                observed: 2
            }
        ));
    }
}
