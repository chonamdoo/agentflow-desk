use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use af_desk_db::write::{new_uuid, now_iso};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::watch;
use uuid::Uuid;

use crate::auth::SessionSubscription;
use crate::features::af_cli::context::MobileTokenVerifier;

pub use crate::features::af_cli::context::DiagnosticsState;
pub use crate::http_primitives::{
    SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE, VerifiedMobileSession,
    is_valid_mobile_scope,
};

#[derive(Default, Clone)]
pub struct ClaudeSdkRuntimeState {
    pub installing: bool,
    pub progress: Option<String>,
    pub error: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default, Clone)]
pub struct ImageTestOverrides {
    pub openai_base_url: Option<String>,
    pub gemini_base_url: Option<String>,
}

const GRANT_TTL: Duration = Duration::from_secs(60);
pub const MAX_REMOTE_IMAGE_GRANTS: usize = 200;
const PAIR_CODE_TTL: Duration = Duration::from_secs(300);
const MOBILE_SESSION_DAYS: i64 = 30;
const MAX_ACTIVE_PAIR_CODES: usize = 64;

struct PairCodeGrant {
    pair_id: String,
    code_digest: [u8; 32],
    bound_host: String,
    environment_id: String,
    scope: String,
    node_id: Option<String>,
    allowed_project_ids: Vec<String>,
    allowed_platforms: Vec<String>,
    expires_at: Instant,
    expires_at_rfc3339: String,
}

struct MobileSessionRecord {
    personal: Option<(String, Uuid)>,
    token_digest: [u8; 32],
    ws_tickets: HashMap<String, Instant>,
    active: watch::Sender<bool>,
    scope_version: watch::Sender<u64>,
    label: String,
    scope: String,
    bound_host: String,
    node_id: Option<String>,
    allowed_project_ids: Vec<String>,
    project_scope_restricted: bool,
    allowed_platforms: Vec<String>,
    expires_at: Instant,
}

impl Drop for MobileSessionRecord {
    fn drop(&mut self) {
        self.active.send_replace(false);
    }
}

impl MobileSessionRecord {
    fn subscribe(&self) -> SessionSubscription {
        SessionSubscription::new(self.active.subscribe(), self.expires_at)
            .with_scope_version(self.scope_version.subscribe())
    }
}

#[derive(Debug, Clone, Default)]
pub struct QaNodeGrantScope {
    pub node_id: Option<String>,
    pub project_ids: Vec<String>,
    pub platforms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivePairCodeSummary {
    pub pair_id: String,
    pub scope: String,
    pub expires_at: String,
}

pub struct IssuedPairCode {
    pub pair_id: String,
    pub code: String,
    pub expires_at: String,
    pub expires_at_ms: i64,
    pub scope: String,
    pub bound_host: String,
    pub environment_id: String,
    pub node_id: Option<String>,
    pub allowed_project_ids: Vec<String>,
    pub allowed_platforms: Vec<String>,
}

pub struct PairExchangeInput {
    pub code: String,
    pub device_name: String,
    pub platform: Option<String>,
    pub requested_scope: Option<String>,
    pub env: Option<String>,
    pub host: Option<String>,
    pub biometric_public_key: Option<String>,
    pub node_id: Option<String>,
    pub requested_project_ids: Option<Vec<String>>,
    pub requested_platforms: Option<Vec<String>>,
}

pub struct PairExchangeOutput {
    pub session_id: String,
    pub session_token: String,
    pub scope: String,
    pub bound_host: String,
    pub expires_at: String,
    pub host_id: String,
    pub server_version: &'static str,
    pub device_record: Value,
    pub node_id: Option<String>,
    pub allowed_project_ids: Vec<String>,
    pub allowed_platforms: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairExchangeError {
    InvalidCode,
    ScopeDenied,
    NodeIdentityMismatch,
    QaNodeScopeMismatch,
}

#[derive(Debug)]
pub enum PairExchangeTxError<E> {
    Exchange(PairExchangeError),
    Persist(E),
}

pub enum MobileSessionChange<'a> {
    Revoked(Option<&'a str>),
    ScopeChanged(&'a str),
}

type MobileRevokeHook = Arc<dyn Fn(MobileSessionChange<'_>) + Send + Sync>;

#[derive(Default)]
struct RevokedCleanupState {
    ids: std::collections::HashSet<String>,
    retry_after: Option<Instant>,
}

#[derive(Default)]
pub struct Batch2State {
    pub remote_image_grants: Mutex<HashMap<String, (String, Instant)>>,
    #[cfg(any(test, feature = "test-support"))]
    remote_image_connect_overrides: Mutex<HashMap<String, std::net::SocketAddr>>,
    #[cfg(any(test, feature = "test-support"))]
    remote_image_resolve_overrides: Mutex<HashMap<String, Vec<std::net::SocketAddr>>>,
    #[cfg(any(test, feature = "test-support"))]
    remote_image_grant_ttl: Mutex<Option<Duration>>,
    pub ws_tickets: Mutex<HashMap<String, Instant>>,
    pub diagnostics: Mutex<DiagnosticsState>,
    pub setup_recovery_scope: Option<String>,
    pub setup_status_cache: Arc<crate::setup_status::SetupStatusCache>,
    pub provider_update: Arc<crate::provider_update::ProviderUpdateManager>,
    pub provider_login_sessions: Arc<crate::provider_login_sessions::ProviderLoginSessionManager>,
    pub auth_checks: Arc<crate::account_auth_runtime::AuthCheckCoordinator>,
    pub usage_cache: Arc<crate::account_auth_runtime::UsageQueryCache>,
    pub github_connection: Arc<crate::github_gh::ConnectionDisplayCache>,
    pub active_account_turns: Arc<Mutex<HashMap<String, HashMap<String, String>>>>,
    pub logging_out_accounts: Arc<Mutex<std::collections::HashSet<String>>>,
    account_op_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub composition_locks: Arc<Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>>,
    pub power_gate: Mutex<Option<Arc<crate::power_gate::PowerGate>>>,
    pub limit_resume_policy_lock: Mutex<Option<Arc<tokio::sync::Mutex<()>>>>,
    pair_codes: Mutex<HashMap<String, PairCodeGrant>>,
    mobile_sessions: Mutex<HashMap<String, MobileSessionRecord>>,
    encrypted_remote_hub:
        Mutex<Option<Arc<Mutex<crate::encrypted_remote_ingress::EncryptedRemoteSessionHub>>>>,
    pending_expired_devices: Mutex<std::collections::HashSet<String>>,
    pending_revoked_cleanup: Mutex<RevokedCleanupState>,
    mobile_revoke_hook: Mutex<Option<MobileRevokeHook>>,
    pub personal: crate::personal_access::PersonalAccess,
    pub(crate) personal_device_queries: crate::personal_connections::device::DeviceQueryService,
    remote_access_lock: Mutex<()>,
    pub secrets_lock: Mutex<()>,
    pub direct_api_lock: Arc<tokio::sync::Mutex<()>>,
    pub direct_api: Arc<crate::direct_api::DirectApiRuntimeState>,
    pub mcp_install_lock: Arc<tokio::sync::Mutex<()>>,
    pub mcp_install_intents: crate::mcp_marketplace_runtime::McpInstallIntentStore,
    pub mcp_remote_catalog: crate::mcp_marketplace_runtime::McpRemoteCatalogCache,
    pub claude_sdk: Mutex<ClaudeSdkRuntimeState>,
    #[cfg(any(test, feature = "test-support"))]
    pub image_test_overrides: Mutex<ImageTestOverrides>,
    #[cfg(any(test, feature = "test-support"))]
    material_ref_guard_disabled: std::sync::atomic::AtomicBool,
}

pub struct AccountLogoutInProgressGuard {
    set: Arc<Mutex<std::collections::HashSet<String>>>,
    account_id: String,
}

impl Drop for AccountLogoutInProgressGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.account_id);
        }
    }
}

impl crate::mobile_project_guard::DeviceTokens for Batch2State {
    fn verify_cds_token(&self, token: &str) -> Option<VerifiedMobileSession> {
        Batch2State::verify_cds_token(self, token)
    }
}

impl crate::project_materials::MaterialGuardHost for Batch2State {
    fn is_material_ref_guard_test_disabled(&self) -> bool {
        Batch2State::is_material_ref_guard_test_disabled(self)
    }
}

impl crate::runtime_state::RoomDeviceRoster for Batch2State {
    fn has_room_mobile_sender(&self, valid: &dyn Fn(&str) -> bool) -> bool {
        self.has_mobile_sender(valid)
    }

    fn live_standard_mobile_device_ids(&self) -> std::collections::HashSet<String> {
        Batch2State::live_standard_mobile_device_ids(self)
    }

    fn sweep_expired_mobile_device_ids(&self) -> Vec<String> {
        Batch2State::sweep_expired_mobile_device_ids(self)
    }

    fn record_expired_mobile_device_ids(&self, ids: Vec<String>) {
        Batch2State::record_expired_mobile_device_ids(self, ids);
    }
}

impl Batch2State {
    pub fn begin_account_logout(&self, account_id: &str) -> AccountLogoutInProgressGuard {
        if let Ok(mut guard) = self.logging_out_accounts.lock() {
            guard.insert(account_id.to_string());
        }
        AccountLogoutInProgressGuard {
            set: Arc::clone(&self.logging_out_accounts),
            account_id: account_id.to_string(),
        }
    }

    pub fn account_op_lock(&self, account_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .account_op_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            guard
                .entry(account_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub fn direct_api_keystore(&self) -> Arc<dyn af_vault::keystore::MasterKeyStore> {
        self.direct_api.keystore()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_keystore(
        &self,
        keystore: Arc<dyn af_vault::keystore::MasterKeyStore>,
    ) {
        self.direct_api.set_keystore(keystore);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_provider_login_sessions(
        mut self,
        manager: Arc<crate::provider_login_sessions::ProviderLoginSessionManager>,
    ) -> Self {
        self.provider_login_sessions = manager;
        self
    }

    pub fn issue_remote_image_grant(&self, url: String) -> (String, String) {
        let id = new_uuid();
        let now = Instant::now();
        let ttl = self.remote_image_grant_ttl();
        let expires_at = (Utc::now() + chrono::Duration::milliseconds(ttl.as_millis() as i64))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        if let Ok(mut map) = self.remote_image_grants.lock() {
            map.retain(|_, (_, exp)| *exp > now);
            while map.len() >= MAX_REMOTE_IMAGE_GRANTS {
                let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, (_, exp))| *exp)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                map.remove(&oldest);
            }
            map.insert(id.clone(), (url, now + ttl));
        }
        (id, expires_at)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn remote_image_grant_ttl(&self) -> Duration {
        self.remote_image_grant_ttl
            .lock()
            .ok()
            .and_then(|ttl| *ttl)
            .unwrap_or(GRANT_TTL)
    }

    #[cfg(not(any(test, feature = "test-support")))]
    fn remote_image_grant_ttl(&self) -> Duration {
        GRANT_TTL
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_remote_image_grant_ttl(&self, ttl: Option<Duration>) {
        if let Ok(mut guard) = self.remote_image_grant_ttl.lock() {
            *guard = ttl;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_material_ref_guard_disabled(&self, disabled: bool) {
        self.material_ref_guard_disabled
            .store(disabled, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn is_material_ref_guard_test_disabled(&self) -> bool {
        self.material_ref_guard_disabled
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(not(any(test, feature = "test-support")))]
    pub(crate) fn is_material_ref_guard_test_disabled(&self) -> bool {
        false
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_image_api_bases(
        &self,
        openai_base_url: Option<String>,
        gemini_base_url: Option<String>,
    ) {
        if let Ok(mut guard) = self.image_test_overrides.lock() {
            guard.openai_base_url = openai_base_url;
            guard.gemini_base_url = gemini_base_url;
        }
    }

    pub fn take_remote_image_grant(&self, id: &str) -> Option<String> {
        let now = Instant::now();
        let mut map = self.remote_image_grants.lock().ok()?;
        map.retain(|_, (_, exp)| *exp > now);
        map.remove(id).map(|(url, _)| url)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_remote_image_connect_override(
        &self,
        authority: &str,
        addr: Option<std::net::SocketAddr>,
    ) {
        if let Ok(mut map) = self.remote_image_connect_overrides.lock() {
            match addr {
                Some(addr) => {
                    map.insert(authority.to_string(), addr);
                }
                None => {
                    map.remove(authority);
                }
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn remote_image_connect_override(&self, authority: &str) -> Option<std::net::SocketAddr> {
        self.remote_image_connect_overrides
            .lock()
            .ok()?
            .get(authority)
            .copied()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_remote_image_resolution(
        &self,
        authority: &str,
        addrs: Option<Vec<std::net::SocketAddr>>,
    ) {
        if let Ok(mut map) = self.remote_image_resolve_overrides.lock() {
            match addrs {
                Some(addrs) => {
                    map.insert(authority.to_string(), addrs);
                }
                None => {
                    map.remove(authority);
                }
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn remote_image_resolution(&self, authority: &str) -> Option<Vec<std::net::SocketAddr>> {
        self.remote_image_resolve_overrides
            .lock()
            .ok()?
            .get(authority)
            .cloned()
    }

    pub fn issue_ws_ticket(&self) -> String {
        let ticket = new_uuid();
        let now = Instant::now();
        if let Ok(mut map) = self.ws_tickets.lock() {
            map.retain(|_, exp| *exp > now);
            map.insert(ticket.clone(), now + GRANT_TTL);
        }
        ticket
    }

    pub fn take_ws_ticket(&self, ticket: &str) -> bool {
        let now = Instant::now();
        let Ok(mut map) = self.ws_tickets.lock() else {
            return false;
        };
        map.retain(|_, exp| *exp > now);
        map.remove(ticket).is_some()
    }

    fn prune_expired_sessions_locked(
        &self,
        sessions: &mut HashMap<String, MobileSessionRecord>,
        now: Instant,
    ) {
        let mut expired = Vec::new();
        sessions.retain(|id, session| {
            if session.expires_at > now {
                true
            } else {
                expired.push(id.clone());
                false
            }
        });
        if !expired.is_empty() {
            self.record_expired_mobile_device_ids(expired);
        }
    }

    pub fn record_expired_mobile_device_ids(&self, ids: impl IntoIterator<Item = String>) {
        let mut pending = self
            .pending_expired_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for id in ids {
            if !id.is_empty() {
                pending.insert(id);
            }
        }
    }

    pub fn take_expired_mobile_device_ids(&self) -> Vec<String> {
        let mut pending = self
            .pending_expired_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pending.drain().collect()
    }

    pub fn clear_pending_expired_mobile_device_ids(&self, ids: &[String]) {
        let mut pending = self
            .pending_expired_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for id in ids {
            pending.remove(id);
        }
        drop(pending);
        let mut cleanup = self
            .pending_revoked_cleanup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for id in ids {
            cleanup.ids.remove(id);
        }
    }

    pub fn record_revoked_cleanup_ids(&self, ids: impl IntoIterator<Item = String>) {
        let mut cleanup = self
            .pending_revoked_cleanup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for id in ids {
            if !id.is_empty() {
                cleanup.ids.insert(id);
            }
        }
    }

    pub fn defer_revoked_cleanup_ids(&self, ids: impl IntoIterator<Item = String>) {
        let mut cleanup = self
            .pending_revoked_cleanup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for id in ids {
            if !id.is_empty() {
                cleanup.ids.insert(id);
            }
        }
        cleanup.retry_after = Some(Instant::now() + Duration::from_secs(5));
    }

    pub fn defer_expired_revoked_cleanup_ids(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        self.defer_revoked_cleanup_ids(ids.iter().cloned());
        let mut pending = self
            .pending_expired_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for id in ids {
            pending.remove(id);
        }
    }

    pub fn has_pending_expired_or_revoked_cleanup(&self, respect_backoff: bool) -> bool {
        let now = Instant::now();
        if let Ok(mut sessions) = self.mobile_sessions.lock() {
            self.prune_expired_sessions_locked(&mut sessions, now);
        }
        let has_expired = !self
            .pending_expired_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty();
        if has_expired {
            return true;
        }
        let cleanup = self
            .pending_revoked_cleanup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        !cleanup.ids.is_empty()
            && (!respect_backoff || cleanup.retry_after.is_none_or(|until| now >= until))
    }

    pub fn clear_all_revoked_cleanup(&self) {
        let mut cleanup = self
            .pending_revoked_cleanup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cleanup.ids.clear();
        cleanup.retry_after = None;
    }

    pub fn take_revoked_cleanup_ids(&self, respect_backoff: bool) -> Vec<String> {
        let mut cleanup = self
            .pending_revoked_cleanup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if respect_backoff
            && cleanup
                .retry_after
                .is_some_and(|until| Instant::now() < until)
        {
            return Vec::new();
        }
        cleanup.retry_after = None;
        cleanup.ids.drain().collect()
    }

    pub fn sweep_expired_mobile_device_ids(&self) -> Vec<String> {
        let now = Instant::now();
        if let Ok(mut sessions) = self.mobile_sessions.lock() {
            self.prune_expired_sessions_locked(&mut sessions, now);
        }
        self.take_expired_mobile_device_ids()
    }

    pub fn drop_revoked_mobile_sessions(&self, revoked_ids: &std::collections::HashSet<String>) {
        if revoked_ids.is_empty() {
            return;
        }
        for did in revoked_ids {
            self.personal_device_queries.revoke_device(did);
        }
        if let Ok(mut sessions) = self.mobile_sessions.lock() {
            sessions.retain(|id, _| !revoked_ids.contains(id));
        }
        if let Some(hook) = self.mobile_revoke_hook.lock().ok().and_then(|g| g.clone()) {
            for did in revoked_ids {
                hook(MobileSessionChange::Revoked(Some(did)));
            }
        }
    }

    fn with_mobile_session<T>(
        &self,
        token: &str,
        f: impl FnOnce(&mut MobileSessionRecord) -> T,
    ) -> Option<T> {
        let digest = sha256_digest(token.trim().as_bytes());
        let mut sessions = self.mobile_sessions.lock().ok()?;
        let now = Instant::now();
        self.prune_expired_sessions_locked(&mut sessions, now);
        let session = sessions.values_mut().find(|s| {
            is_valid_mobile_scope(&s.scope) && bool::from(s.token_digest.ct_eq(&digest))
        })?;
        Some(f(session))
    }

    pub fn issue_mobile_ws_ticket(&self, token: &str) -> Option<String> {
        self.with_mobile_session(token, |session| {
            let now = Instant::now();
            session.ws_tickets.retain(|_, expiry| *expiry > now);
            let ticket = new_uuid();
            session.ws_tickets.insert(ticket.clone(), now + GRANT_TTL);
            ticket
        })
    }

    pub fn take_mobile_ws_ticket_for_host(
        &self,
        ticket: &str,
        request_host: &str,
    ) -> Option<(String, SessionSubscription)> {
        let mut sessions = self.mobile_sessions.lock().ok()?;
        let now = Instant::now();
        self.prune_expired_sessions_locked(&mut sessions, now);
        sessions.iter_mut().find_map(|(id, session)| {
            if !is_valid_mobile_scope(&session.scope)
                || !hosts_match(&session.bound_host, request_host)
            {
                return None;
            }
            let expiry = session.ws_tickets.remove(ticket)?;
            (expiry > now).then(|| (id.clone(), session.subscribe()))
        })
    }

    pub fn mobile_subscription(&self, token: &str) -> Option<SessionSubscription> {
        self.with_mobile_session(token, |session| session.subscribe())
    }

    pub fn mobile_subscription_by_id(&self, session_id: &str) -> Option<SessionSubscription> {
        let now = Instant::now();
        let mut sessions = self.mobile_sessions.lock().ok()?;
        self.prune_expired_sessions_locked(&mut sessions, now);
        sessions
            .get(session_id)
            .filter(|s| is_valid_mobile_scope(&s.scope))
            .map(MobileSessionRecord::subscribe)
    }

    pub fn set_mobile_revoke_hook(&self, hook: MobileRevokeHook) {
        if let Ok(mut guard) = self.mobile_revoke_hook.lock() {
            *guard = Some(hook);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_mobile_session_allowed_projects(
        &self,
        session_id: &str,
        project_ids: Vec<String>,
    ) -> bool {
        let updated = {
            let Ok(mut sessions) = self.mobile_sessions.lock() else {
                return false;
            };
            let Some(record) = sessions.get_mut(session_id) else {
                return false;
            };
            record.project_scope_restricted =
                record.project_scope_restricted || !project_ids.is_empty();
            record.allowed_project_ids = project_ids;
            record.scope_version.send_modify(|v| *v = v.wrapping_add(1));
            true
        };
        if updated && let Some(hook) = self.mobile_revoke_hook.lock().ok().and_then(|g| g.clone()) {
            hook(MobileSessionChange::ScopeChanged(session_id));
        }
        updated
    }

    pub fn set_power_gate(&self, power_gate: Option<Arc<crate::power_gate::PowerGate>>) {
        if let Ok(mut guard) = self.power_gate.lock() {
            *guard = power_gate;
        }
    }

    pub fn power_gate(&self) -> Option<Arc<crate::power_gate::PowerGate>> {
        self.power_gate.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn set_limit_resume_policy_lock(&self, lock: Option<Arc<tokio::sync::Mutex<()>>>) {
        if let Ok(mut guard) = self.limit_resume_policy_lock.lock() {
            *guard = lock;
        }
    }

    pub fn limit_resume_policy_lock(&self) -> Option<Arc<tokio::sync::Mutex<()>>> {
        self.limit_resume_policy_lock
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn issue_pair_code(
        &self,
        bound_host: String,
        environment_id: String,
        scope: String,
    ) -> IssuedPairCode {
        self.issue_pair_code_with_qa_grant(
            bound_host,
            environment_id,
            scope,
            QaNodeGrantScope::default(),
        )
    }

    pub fn issue_pair_code_with_qa_grant(
        &self,
        bound_host: String,
        environment_id: String,
        scope: String,
        qa_grant: QaNodeGrantScope,
    ) -> IssuedPairCode {
        let pair_id = new_uuid();
        let code = format!("afp_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let code_digest = sha256_digest(code.as_bytes());
        let code_key = encode_hex(&code_digest);
        let now = Instant::now();
        let expires_instant = now + PAIR_CODE_TTL;
        let expires_utc = Utc::now() + chrono::Duration::seconds(PAIR_CODE_TTL.as_secs() as i64);
        let expires_at = expires_utc.to_rfc3339_opts(SecondsFormat::Millis, true);
        let expires_at_ms = expires_utc.timestamp_millis();
        let (bound_node_id, allowed_project_ids, allowed_platforms) = if scope == SCOPE_QA_NODE {
            let nid = qa_grant
                .node_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("qa-node-{}", new_uuid()));
            let plats = if qa_grant.platforms.is_empty() {
                vec!["android".to_string(), "ios".to_string()]
            } else {
                qa_grant.platforms
            };
            (Some(nid), qa_grant.project_ids, plats)
        } else {
            (None, qa_grant.project_ids, Vec::new())
        };

        if let Ok(mut map) = self.pair_codes.lock() {
            map.retain(|_, grant| grant.expires_at > now);
            while map.len() >= MAX_ACTIVE_PAIR_CODES {
                let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, grant)| grant.expires_at)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                map.remove(&oldest_key);
            }
            map.insert(
                code_key,
                PairCodeGrant {
                    pair_id: pair_id.clone(),
                    code_digest,
                    bound_host: bound_host.clone(),
                    environment_id: environment_id.clone(),
                    scope: scope.clone(),
                    node_id: bound_node_id.clone(),
                    allowed_project_ids: allowed_project_ids.clone(),
                    allowed_platforms: allowed_platforms.clone(),
                    expires_at: expires_instant,
                    expires_at_rfc3339: expires_at.clone(),
                },
            );
        }

        IssuedPairCode {
            pair_id,
            code,
            expires_at,
            expires_at_ms,
            scope,
            bound_host,
            environment_id,
            node_id: bound_node_id,
            allowed_project_ids,
            allowed_platforms,
        }
    }

    pub fn with_remote_access_lock<R>(&self, f: impl FnOnce() -> R) -> R {
        let _guard = self
            .remote_access_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn exchange_pair_code(
        &self,
        input: PairExchangeInput,
    ) -> Result<PairExchangeOutput, PairExchangeError> {
        self.exchange_pair_code_with_persist(input, |_| Ok::<(), std::convert::Infallible>(()))
            .map_err(|err| match err {
                PairExchangeTxError::Exchange(e) => e,
                PairExchangeTxError::Persist(infallible) => match infallible {},
            })
    }

    pub fn exchange_pair_code_with_persist<E>(
        &self,
        input: PairExchangeInput,
        persist: impl FnOnce(&Value) -> Result<(), E>,
    ) -> Result<PairExchangeOutput, PairExchangeTxError<E>> {
        let _tx_guard = self
            .remote_access_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let trimmed_code = input.code.trim();
        if !trimmed_code.starts_with("afp_") || trimmed_code.len() <= 4 {
            return Err(PairExchangeTxError::Exchange(
                PairExchangeError::InvalidCode,
            ));
        }
        if let Some(ref req_scope) = input.requested_scope
            && !is_valid_pair_scope(req_scope)
        {
            return Err(PairExchangeTxError::Exchange(
                PairExchangeError::ScopeDenied,
            ));
        }
        let candidate_digest = sha256_digest(trimmed_code.as_bytes());
        let now = Instant::now();
        let (
            key,
            bound_host,
            environment_id,
            effective_scope,
            bound_node_id,
            allowed_project_ids,
            allowed_platforms,
        ) = {
            let Ok(mut map) = self.pair_codes.lock() else {
                return Err(PairExchangeTxError::Exchange(
                    PairExchangeError::InvalidCode,
                ));
            };
            map.retain(|_, g| g.expires_at > now);
            let matched_key = map
                .iter()
                .find(|(_, g)| bool::from(g.code_digest.ct_eq(&candidate_digest)))
                .map(|(k, _)| k.clone());
            let Some(key) = matched_key else {
                return Err(PairExchangeTxError::Exchange(
                    PairExchangeError::InvalidCode,
                ));
            };
            let Some(grant) = map.get(&key) else {
                return Err(PairExchangeTxError::Exchange(
                    PairExchangeError::InvalidCode,
                ));
            };
            if let Some(ref env) = input.env
                && env != &grant.environment_id
            {
                return Err(PairExchangeTxError::Exchange(
                    PairExchangeError::InvalidCode,
                ));
            }
            if let Some(ref host) = input.host
                && !hosts_match(&grant.bound_host, host)
            {
                return Err(PairExchangeTxError::Exchange(
                    PairExchangeError::InvalidCode,
                ));
            }
            let effective_scope = match input.requested_scope {
                Some(ref req_scope) => {
                    if grant.scope == SCOPE_QA_NODE {
                        if req_scope != SCOPE_QA_NODE {
                            return Err(PairExchangeTxError::Exchange(
                                PairExchangeError::ScopeDenied,
                            ));
                        }
                    } else if req_scope == SCOPE_QA_NODE
                        || (grant.scope == SCOPE_MOBILE_READONLY
                            && req_scope != SCOPE_MOBILE_READONLY)
                    {
                        return Err(PairExchangeTxError::Exchange(
                            PairExchangeError::ScopeDenied,
                        ));
                    }
                    req_scope.clone()
                }
                None => grant.scope.clone(),
            };
            let (bound_node_id, allowed_project_ids, allowed_platforms) =
                if effective_scope == SCOPE_QA_NODE {
                    let assigned = grant
                        .node_id
                        .clone()
                        .unwrap_or_else(|| format!("qa-node-{}", new_uuid()));
                    if let Some(ref req_nid) = input.node_id
                        && req_nid.trim() != assigned
                    {
                        return Err(PairExchangeTxError::Exchange(
                            PairExchangeError::NodeIdentityMismatch,
                        ));
                    }
                    if let Some(ref req_projs) = input.requested_project_ids
                        && req_projs
                            .iter()
                            .any(|p| !grant.allowed_project_ids.contains(p))
                    {
                        return Err(PairExchangeTxError::Exchange(
                            PairExchangeError::QaNodeScopeMismatch,
                        ));
                    }
                    if let Some(ref req_plats) = input.requested_platforms
                        && req_plats
                            .iter()
                            .any(|p| !grant.allowed_platforms.contains(p))
                    {
                        return Err(PairExchangeTxError::Exchange(
                            PairExchangeError::QaNodeScopeMismatch,
                        ));
                    }
                    (
                        Some(assigned),
                        grant.allowed_project_ids.clone(),
                        grant.allowed_platforms.clone(),
                    )
                } else {
                    (None, grant.allowed_project_ids.clone(), Vec::new())
                };
            (
                key,
                grant.bound_host.clone(),
                grant.environment_id.clone(),
                effective_scope,
                bound_node_id,
                allowed_project_ids,
                allowed_platforms,
            )
        };

        let session_id = new_uuid();
        let session_token = format!("cds_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let token_digest = sha256_digest(session_token.as_bytes());
        let token_hash_hex = encode_hex(&token_digest);
        let now_utc = Utc::now();
        let exp_utc = now_utc + chrono::Duration::days(MOBILE_SESSION_DAYS);
        let created_at = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);
        let expires_at = exp_utc.to_rfc3339_opts(SecondsFormat::Millis, true);
        let expires_instant =
            now + Duration::from_secs((MOBILE_SESSION_DAYS as u64) * 24 * 60 * 60);

        let bounded_biometric_key = input.biometric_public_key.filter(|k| k.len() <= 4096);
        let mut device_record = json!({
            "id": session_id,
            "tokenHash": token_hash_hex,
            "label": input.device_name,
            "platform": input.platform,
            "scope": effective_scope,
            "boundHost": bound_host,
            "createdAt": created_at,
            "last_seen_at": now_iso(),
            "expiresAt": expires_at,
            "biometricKeyRegistered": bounded_biometric_key.is_some(),
            "biometricPublicKey": bounded_biometric_key,
        });
        if bound_node_id.is_some() || !allowed_project_ids.is_empty() {
            device_record["projectIds"] = json!(allowed_project_ids);
        }
        if let Some(nid) = &bound_node_id {
            device_record["nodeId"] = json!(nid);
            device_record["platforms"] = json!(allowed_platforms);
        }

        persist(&device_record).map_err(PairExchangeTxError::Persist)?;

        if let Ok(mut map) = self.pair_codes.lock() {
            map.remove(&key);
        }
        if let Ok(mut sessions) = self.mobile_sessions.lock() {
            self.prune_expired_sessions_locked(&mut sessions, now);
            sessions.insert(
                session_id.clone(),
                MobileSessionRecord {
                    personal: None,
                    token_digest,
                    ws_tickets: HashMap::new(),
                    active: watch::channel(true).0,
                    scope_version: watch::channel(0).0,
                    label: input.device_name,
                    scope: effective_scope.clone(),
                    bound_host: bound_host.clone(),
                    node_id: bound_node_id.clone(),
                    allowed_project_ids: allowed_project_ids.clone(),
                    project_scope_restricted: !allowed_project_ids.is_empty(),
                    allowed_platforms: allowed_platforms.clone(),
                    expires_at: expires_instant,
                },
            );
        }

        Ok(PairExchangeOutput {
            session_id,
            session_token,
            scope: effective_scope,
            bound_host,
            expires_at,
            host_id: environment_id,
            server_version: env!("CARGO_PKG_VERSION"),
            device_record,
            node_id: bound_node_id,
            allowed_project_ids,
            allowed_platforms,
        })
    }

    pub fn verify_cds_token(&self, token: &str) -> Option<VerifiedMobileSession> {
        let trimmed = token.trim();
        if !trimmed.starts_with("cds_") || trimmed.len() <= 4 {
            return None;
        }
        let candidate_digest = sha256_digest(trimmed.as_bytes());
        let now = Instant::now();
        let mut sessions = self.mobile_sessions.lock().ok()?;
        self.prune_expired_sessions_locked(&mut sessions, now);
        sessions.iter().find_map(|(id, record)| {
            if bool::from(record.token_digest.ct_eq(&candidate_digest)) {
                Some(VerifiedMobileSession {
                    session_id: id.clone(),
                    label: record.label.clone(),
                    scope: record.scope.clone(),
                    bound_host: record.bound_host.clone(),
                    node_id: record.node_id.clone(),
                    allowed_project_ids: record.allowed_project_ids.clone(),
                    project_scope_restricted: record.project_scope_restricted,
                    allowed_platforms: record.allowed_platforms.clone(),
                })
            } else {
                None
            }
        })
    }

    pub fn attach_encrypted_remote_hub(
        &self,
        hub: Arc<Mutex<crate::encrypted_remote_ingress::EncryptedRemoteSessionHub>>,
    ) {
        if let Ok(mut guard) = self.encrypted_remote_hub.lock() {
            *guard = Some(hub);
        }
    }

    fn encrypted_remote_hub_handle(
        &self,
    ) -> Option<Arc<Mutex<crate::encrypted_remote_ingress::EncryptedRemoteSessionHub>>> {
        self.encrypted_remote_hub
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    fn current_unix_ms() -> u64 {
        u64::try_from(Utc::now().timestamp_millis()).unwrap_or(0)
    }

    pub fn verified_mobile_session_by_id(&self, session_id: &str) -> Option<VerifiedMobileSession> {
        let now = Instant::now();
        let cds_match = {
            let mut sessions = self.mobile_sessions.lock().ok()?;
            self.prune_expired_sessions_locked(&mut sessions, now);
            sessions
                .get(session_id)
                .map(|record| VerifiedMobileSession {
                    session_id: session_id.to_string(),
                    label: record.label.clone(),
                    scope: record.scope.clone(),
                    bound_host: record.bound_host.clone(),
                    node_id: record.node_id.clone(),
                    allowed_project_ids: record.allowed_project_ids.clone(),
                    project_scope_restricted: record.project_scope_restricted,
                    allowed_platforms: record.allowed_platforms.clone(),
                })
        };
        if cds_match.is_some() {
            return cds_match;
        }
        let hub = self.encrypted_remote_hub_handle()?;
        let guard = hub.lock().ok()?;
        guard.active_mobile_device_session_by_id(session_id, Self::current_unix_ms())
    }

    pub fn verify_cds_session_for_host(
        &self,
        token: &str,
        request_host: &str,
    ) -> Option<VerifiedMobileSession> {
        let session = self.verify_cds_token(token)?;
        hosts_match(&session.bound_host, request_host).then_some(session)
    }

    pub fn verify_cds_token_for_host(&self, token: &str, request_host: &str) -> Option<String> {
        self.verify_cds_session_for_host(token, request_host)
            .map(|session| session.scope)
    }

    pub fn live_cds_mobile_device_ids(&self) -> std::collections::HashSet<String> {
        let now = Instant::now();
        let Ok(mut sessions) = self.mobile_sessions.lock() else {
            return std::collections::HashSet::new();
        };
        self.prune_expired_sessions_locked(&mut sessions, now);
        sessions.keys().cloned().collect()
    }

    pub fn live_encrypted_remote_mobile_device_ids(&self) -> Vec<String> {
        let Some(hub) = self.encrypted_remote_hub_handle() else {
            return Vec::new();
        };
        let Ok(guard) = hub.lock() else {
            return Vec::new();
        };
        guard
            .active_mobile_device_sessions(Self::current_unix_ms())
            .into_iter()
            .map(|session| session.session_id)
            .collect()
    }

    pub fn live_mobile_device_ids(&self) -> std::collections::HashSet<String> {
        let mut ids = self.live_cds_mobile_device_ids();
        for id in self.live_encrypted_remote_mobile_device_ids() {
            ids.insert(id);
        }
        ids
    }

    pub fn live_standard_mobile_device_ids(&self) -> std::collections::HashSet<String> {
        let now = Instant::now();
        let mut ids: std::collections::HashSet<String> = {
            let Ok(mut sessions) = self.mobile_sessions.lock() else {
                return std::collections::HashSet::new();
            };
            self.prune_expired_sessions_locked(&mut sessions, now);
            sessions
                .iter()
                .filter_map(|(id, record)| {
                    (record.scope == SCOPE_MOBILE_STANDARD).then_some(id.clone())
                })
                .collect()
        };
        if let Some(hub) = self.encrypted_remote_hub_handle()
            && let Ok(guard) = hub.lock()
        {
            for session in guard.active_mobile_device_sessions(Self::current_unix_ms()) {
                if session.scope == SCOPE_MOBILE_STANDARD {
                    ids.insert(session.session_id);
                }
            }
        }
        ids
    }

    pub fn revoke_device(&self, device_id: &str) -> bool {
        self.revoke_device_with_persist(device_id, || Ok::<(), std::convert::Infallible>(()))
            .unwrap_or(false)
    }

    pub fn revoke_device_with_persist<E>(
        &self,
        device_id: &str,
        persist: impl FnOnce() -> Result<(), E>,
    ) -> Result<bool, E> {
        let _tx_guard = self
            .remote_access_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        persist()?;
        self.personal_device_queries.revoke_device(device_id);
        let removed = {
            let Ok(mut sessions) = self.mobile_sessions.lock() else {
                return Ok(false);
            };
            sessions.remove(device_id).is_some()
        };
        if let Some(hook) = self.mobile_revoke_hook.lock().ok().and_then(|g| g.clone()) {
            hook(MobileSessionChange::Revoked(Some(device_id)));
        }
        Ok(removed)
    }

    pub fn revoke_devices_with_persist<E>(
        &self,
        device_ids: &[String],
        persist: impl FnOnce() -> Result<(), E>,
    ) -> Result<Vec<String>, E> {
        let _tx_guard = self
            .remote_access_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        persist()?;
        for did in device_ids {
            self.personal_device_queries.revoke_device(did);
        }
        let mut removed = Vec::new();
        if let Ok(mut sessions) = self.mobile_sessions.lock() {
            for did in device_ids {
                if sessions.remove(did).is_some() {
                    removed.push(did.clone());
                }
            }
        }
        if let Some(hook) = self.mobile_revoke_hook.lock().ok().and_then(|g| g.clone()) {
            for did in device_ids {
                hook(MobileSessionChange::Revoked(Some(did)));
            }
        }
        Ok(removed)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn revoke_all_devices(&self) {
        let _ = self.revoke_all_devices_with_persist(|| Ok::<(), std::convert::Infallible>(()));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn revoke_all_devices_with_persist<E>(
        &self,
        persist: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let _ = self.revoke_all_devices_with_persist_and_ids(persist)?;
        Ok(())
    }

    pub fn revoke_all_devices_with_persist_and_ids<E>(
        &self,
        persist: impl FnOnce() -> Result<(), E>,
    ) -> Result<Vec<String>, E> {
        let _tx_guard = self
            .remote_access_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        persist()?;
        self.personal_device_queries.revoke_all();
        let mut removed = Vec::new();
        if let Ok(mut sessions) = self.mobile_sessions.lock() {
            removed.extend(sessions.keys().cloned());
            sessions.clear();
        }
        if let Some(hook) = self.mobile_revoke_hook.lock().ok().and_then(|g| g.clone()) {
            hook(MobileSessionChange::Revoked(None));
        }
        Ok(removed)
    }

    pub(crate) fn personal_mobile(
        &self,
        id: &str,
        account: &str,
        decision: Option<bool>,
    ) -> Option<(Option<Uuid>, bool)> {
        let now = Instant::now();
        let mut sessions = self.mobile_sessions.lock().ok()?;
        self.prune_expired_sessions_locked(&mut sessions, now);
        let session = sessions.get_mut(id)?;
        if session.scope != SCOPE_MOBILE_STANDARD
            || session
                .personal
                .as_ref()
                .is_some_and(|(owner, _)| owner != account)
        {
            return None;
        }
        let was_allowed = session.personal.is_some();
        match decision {
            Some(true) if !was_allowed => {
                session.personal = Some((account.to_owned(), Uuid::new_v4()))
            }
            Some(false) => {
                session.personal = None;
                self.personal_device_queries.revoke_device(id);
            }
            _ => {}
        }
        Some((
            session.personal.as_ref().map(|(_, generation)| *generation),
            was_allowed && session.personal.is_none(),
        ))
    }

    pub(crate) fn has_mobile_sender(&self, valid: impl Fn(&str) -> bool) -> bool {
        let now = Instant::now();
        let found_cds = {
            let Ok(mut sessions) = self.mobile_sessions.lock() else {
                return false;
            };
            self.prune_expired_sessions_locked(&mut sessions, now);
            sessions
                .iter()
                .any(|(id, record)| record.scope == "mobile:standard" && valid(id))
        };
        if found_cds {
            return true;
        }
        if let Some(hub) = self.encrypted_remote_hub_handle()
            && let Ok(guard) = hub.lock()
        {
            return guard
                .active_mobile_device_sessions(Self::current_unix_ms())
                .iter()
                .any(|session| {
                    session.scope == SCOPE_MOBILE_STANDARD && valid(&session.session_id)
                });
        }
        false
    }

    pub fn mobile_session_count(&self) -> u32 {
        let now = Instant::now();
        let Ok(mut sessions) = self.mobile_sessions.lock() else {
            return 0;
        };
        self.prune_expired_sessions_locked(&mut sessions, now);
        u32::try_from(sessions.len()).unwrap_or(u32::MAX)
    }

    pub fn active_pair_code_count(&self) -> usize {
        let now = Instant::now();
        let Ok(mut codes) = self.pair_codes.lock() else {
            return 0;
        };
        codes.retain(|_, g| g.expires_at > now);
        codes.len()
    }

    pub fn active_pair_codes_for_host(&self, expected_host: &str) -> Vec<ActivePairCodeSummary> {
        let now = Instant::now();
        let Ok(mut codes) = self.pair_codes.lock() else {
            return Vec::new();
        };
        codes.retain(|_, g| g.expires_at > now);
        let mut active: Vec<&PairCodeGrant> = codes
            .values()
            .filter(|g| {
                !is_loopback_bound_host(&g.bound_host) && hosts_match(&g.bound_host, expected_host)
            })
            .collect();
        active.sort_by(|a, b| {
            b.expires_at
                .cmp(&a.expires_at)
                .then_with(|| b.pair_id.cmp(&a.pair_id))
        });
        active
            .into_iter()
            .map(|g| ActivePairCodeSummary {
                pair_id: g.pair_id.clone(),
                scope: g.scope.clone(),
                expires_at: g.expires_at_rfc3339.clone(),
            })
            .collect()
    }

    pub fn peek_pair_code_bound_host(&self, code: &str) -> Option<String> {
        let trimmed_code = code.trim();
        if !trimmed_code.starts_with("afp_") || trimmed_code.len() <= 4 {
            return None;
        }
        let candidate_digest = sha256_digest(trimmed_code.as_bytes());
        let now = Instant::now();
        let mut map = self.pair_codes.lock().ok()?;
        map.retain(|_, g| g.expires_at > now);
        map.values()
            .find(|g| bool::from(g.code_digest.ct_eq(&candidate_digest)))
            .map(|g| g.bound_host.clone())
    }

    pub fn revoke_non_loopback_pair_codes(&self) {
        let now = Instant::now();
        if let Ok(mut map) = self.pair_codes.lock() {
            map.retain(|_, g| g.expires_at > now && is_loopback_bound_host(&g.bound_host));
        }
    }

    pub fn load_mobile_sessions(&self, data_dir: &Path) {
        let path = data_dir.join("remote-access.json");
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(devices) = parsed.get("devices").and_then(Value::as_array) else {
            return;
        };
        let now_utc = Utc::now();
        let now_inst = Instant::now();
        let mut expired_ids = Vec::new();
        let Ok(mut sessions) = self.mobile_sessions.lock() else {
            return;
        };
        for item in devices {
            let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(hash_hex) = item.get("tokenHash").and_then(Value::as_str) else {
                continue;
            };
            let Some(token_digest) = decode_hex_32(hash_hex) else {
                continue;
            };
            let Some(exp_str) = item.get("expiresAt").and_then(Value::as_str) else {
                continue;
            };
            let Ok(exp_dt) = DateTime::parse_from_rfc3339(exp_str) else {
                continue;
            };
            let exp_utc = exp_dt.with_timezone(&Utc);
            if exp_utc <= now_utc {
                expired_ids.push(id.to_string());
                continue;
            }
            let Ok(rem) = (exp_utc - now_utc).to_std() else {
                continue;
            };
            let Some(scope) = item
                .get("scope")
                .and_then(Value::as_str)
                .filter(|s| is_valid_pair_scope(s))
                .map(ToString::to_string)
            else {
                continue;
            };
            let node_id = item
                .get("nodeId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if scope == SCOPE_QA_NODE && node_id.is_none() {
                continue;
            }
            let allowed_project_ids = item
                .get("projectIds")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let allowed_platforms = item
                .get("platforms")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| matches!(*s, "android" | "ios"))
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let bound_host = item
                .get("boundHost")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if bound_host.is_empty() {
                continue;
            }
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Mobile Device")
                .to_string();
            sessions.insert(
                id.to_string(),
                MobileSessionRecord {
                    personal: None,
                    token_digest,
                    ws_tickets: HashMap::new(),
                    active: watch::channel(true).0,
                    scope_version: watch::channel(0).0,
                    label,
                    scope,
                    bound_host,
                    node_id,
                    project_scope_restricted: !allowed_project_ids.is_empty(),
                    allowed_project_ids,
                    allowed_platforms,
                    expires_at: now_inst + rem,
                },
            );
        }
        drop(sessions);
        if !expired_ids.is_empty() {
            self.record_expired_mobile_device_ids(expired_ids);
        }
    }
}

pub fn is_valid_pair_scope(scope: &str) -> bool {
    matches!(
        scope,
        SCOPE_MOBILE_STANDARD | SCOPE_MOBILE_READONLY | SCOPE_QA_NODE
    )
}

pub const PAIR_VERIFICATION_VERSION: u8 = 1;

pub fn pair_verification_code(code: &str, host: &str, env: &str, scope: &str) -> String {
    let preimage = format!(
        "af-pair-sas-v1|{}|{}|{}|{}",
        code.trim(),
        normalize_pair_host(host),
        env.trim(),
        normalize_pair_scope(scope)
    );
    let digest = sha256_digest(preimage.as_bytes());
    let hex = encode_hex(&digest[..3]).to_ascii_uppercase();
    format!("{} \u{2014} {}", &hex[..3], &hex[3..])
}

pub fn normalize_pair_host(host: &str) -> String {
    let trimmed = host.trim().trim_end_matches('/');
    if trimmed.contains("://")
        && let Ok(parsed) = url::Url::parse(trimmed)
        && let Some(hostname) = parsed.host_str()
    {
        let scheme = parsed.scheme().to_ascii_lowercase();
        let hostname = hostname.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "https" => Some(443),
            "http" => Some(80),
            _ => None,
        };
        return match parsed.port().filter(|port| Some(*port) != default_port) {
            Some(port) => format!("{scheme}://{hostname}:{port}"),
            None => format!("{scheme}://{hostname}"),
        };
    }
    trimmed.to_ascii_lowercase()
}

pub fn normalize_pair_scope(scope: &str) -> &'static str {
    match scope {
        SCOPE_MOBILE_READONLY => SCOPE_MOBILE_READONLY,
        SCOPE_QA_NODE => SCOPE_QA_NODE,
        _ => SCOPE_MOBILE_STANDARD,
    }
}

pub fn is_loopback_bound_host(host: &str) -> bool {
    let (hostname, _) = split_authority(host);
    matches!(
        hostname.as_str(),
        "127.0.0.1" | "[::1]" | "::1" | "localhost"
    )
}

pub fn hosts_match(bound_host: &str, request_host: &str) -> bool {
    let (bh, bp) = split_authority(bound_host);
    let (ch, cp) = split_authority(request_host);
    if bh.is_empty() || ch.is_empty() || bp != cp {
        return false;
    }
    bh == ch || (is_loopback_authority_host(&bh) && is_loopback_authority_host(&ch))
}

fn is_loopback_authority_host(host: &str) -> bool {
    matches!(
        host,
        "127.0.0.1" | "localhost" | "[::1]" | "::1" | "10.0.2.2"
    )
}

fn split_authority(raw: &str) -> (String, Option<u16>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), None);
    }
    if trimmed.contains("://")
        && let Ok(parsed) = url::Url::parse(trimmed)
        && let Some(host) = parsed.host_str()
    {
        return (host.to_ascii_lowercase(), parsed.port());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with('[') {
        let Some(close) = lower.find(']') else {
            return (lower, None);
        };
        let host = lower[..=close].to_string();
        let rest = &lower[close + 1..];
        let port = rest.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
        return (host, port);
    }
    let colon_count = lower.bytes().filter(|&b| b == b':').count();
    if colon_count == 1
        && let Some((host, port_str)) = lower.split_once(':')
    {
        return (host.to_string(), port_str.parse::<u16>().ok());
    }
    if colon_count > 1 {
        return (format!("[{lower}]"), None);
    }
    (lower, None)
}

fn sha256_digest(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for (idx, chunk) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[idx] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

impl MobileTokenVerifier for Batch2State {
    fn verify_cds_token(&self, token: &str) -> Option<VerifiedMobileSession> {
        Batch2State::verify_cds_token(self, token)
    }
}

pub struct Batch2RequestContext<'a> {
    pub db: &'a Arc<af_desk_db::DeskDb>,
    pub state: &'a Arc<Batch2State>,
    pub ssh_attach: Option<&'a Arc<crate::ssh_attach::SshAttachManager>>,
    pub ingress_mode: &'a crate::auth::IngressMode,
    pub attach_session: Option<&'a crate::auth::VerifiedAttachSession>,
    pub actor: &'a str,
    pub origin: Option<&'a str>,
    pub peer_ip: Option<std::net::IpAddr>,
    pub bearer_token: Option<&'a str>,
    pub tailscale_ingress_host: Option<&'a str>,
    pub tailscale_authenticated: bool,
    pub data_dir: &'a Path,
    pub host_state: &'a crate::routes_wave0::HostRuntimeState,
    pub model_discovery: Option<&'a Arc<crate::model_discovery::ModelDiscoveryCache>>,
    pub install_token: &'a str,
    pub version: &'a str,
    pub port: u16,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
}

impl<'a> Batch2RequestContext<'a> {
    pub fn as_af(&self) -> crate::features::af_cli::context::AfHttpContext<'a> {
        crate::features::af_cli::context::AfHttpContext {
            db: self.db,
            actor: self.actor,
            bearer_token: self.bearer_token,
            recall_scope_override: match self.ingress_mode {
                crate::auth::IngressMode::EncryptedRemote { session } => {
                    Some(session.recall_project_scope())
                }
                _ => None,
            },
            data_dir: self.data_dir,
            version: self.version,
            install_token: self.install_token,
            host_state: self.host_state,
            model_discovery: self.model_discovery,
            usage_cache: &self.state.usage_cache,
            setup_status_cache: &self.state.setup_status_cache,
            provider_update: &self.state.provider_update,
            diagnostics: &self.state.diagnostics,
            mobile_tokens: self.state.as_ref(),
            attach_view: None,
            af_attach: None,
            af_projector: None,
            af_cli_probe: None,
            pty_sessions: None,
            session_cleanup: None,
            publish_credential: None,
            composition_locks: Arc::clone(&self.state.composition_locks),
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
            raw_query: self.raw_query,
            body: self.body,
        }
    }

    pub fn as_batch1(&self) -> crate::batch1_context::Batch1Context<'a> {
        crate::batch1_context::Batch1Context {
            grant: crate::policy_shadow::elevation_grant_for_actor(self.actor),
            actor: self.actor,
            db: self.db,
            af_attach: None,
            data_dir: self.data_dir,
            version: self.version,
            started_at: Instant::now(),
            host_state: self.host_state,
            model_discovery: self.model_discovery,
            usage_cache: Some(&self.state.usage_cache),
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
            host_mode: self.host_state.current_mode(),
            raw_query: self.raw_query,
            capability_probe: crate::capability::ProbeCtx::default(),
            recall_scope: crate::mobile_project_guard::ingress_session_scope(
                self.ingress_mode,
                self.actor,
                self.bearer_token,
                |token| self.state.verify_cds_token(token),
            ),
            subagent_control: None,
            work_tasks: None,
            session: None,
        }
    }
}

impl crate::personal_access::InstallOwnerContext for Batch2RequestContext<'_> {
    fn personal_state(&self) -> &Arc<Batch2State> {
        self.state
    }

    fn ingress_mode(&self) -> &crate::auth::IngressMode {
        self.ingress_mode
    }

    fn actor(&self) -> &str {
        self.actor
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Batch2State, MAX_REMOTE_IMAGE_GRANTS, normalize_pair_host, normalize_pair_scope,
        pair_verification_code,
    };

    #[test]
    fn remote_image_grants_are_capped_and_evict_the_oldest_first() {
        let state = Batch2State::default();
        let (first, _) = state.issue_remote_image_grant("https://img.example/first.png".into());
        std::thread::sleep(std::time::Duration::from_millis(2));
        let (second, _) = state.issue_remote_image_grant("https://img.example/second.png".into());
        std::thread::sleep(std::time::Duration::from_millis(2));
        let mut last = String::new();
        for n in 0..MAX_REMOTE_IMAGE_GRANTS - 1 {
            last = state
                .issue_remote_image_grant(format!("https://img.example/{n}.png"))
                .0;
        }
        let held = state.remote_image_grants.lock().expect("grants").len();
        assert_eq!(held, MAX_REMOTE_IMAGE_GRANTS);
        assert_eq!(state.take_remote_image_grant(&first), None);
        assert_eq!(
            state.take_remote_image_grant(&second).as_deref(),
            Some("https://img.example/second.png")
        );
        assert!(state.take_remote_image_grant(&last).is_some());
    }

    #[test]
    fn remote_image_grant_expires_after_its_ttl() {
        let state = Batch2State::default();
        state.set_test_remote_image_grant_ttl(Some(std::time::Duration::from_millis(30)));
        let (expired, _) = state.issue_remote_image_grant("https://img.example/old.png".into());
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert_eq!(state.take_remote_image_grant(&expired), None);
        state.set_test_remote_image_grant_ttl(None);
        let (live, _) = state.issue_remote_image_grant("https://img.example/live.png".into());
        assert_eq!(
            state.take_remote_image_grant(&live).as_deref(),
            Some("https://img.example/live.png")
        );
    }

    #[test]
    fn pair_verification_code_matches_golden_vector() {
        assert_eq!(
            pair_verification_code(
                "afp_test_0123456789abcdef",
                "https://macbookpro.tail64535c.ts.net",
                "env-test-1",
                "mobile:standard",
            ),
            "9ED \u{2014} CA4"
        );
    }

    #[test]
    fn pair_verification_code_is_stable_across_equivalent_inputs() {
        let golden = pair_verification_code(
            "afp_test_0123456789abcdef",
            "https://macbookpro.tail64535c.ts.net",
            "env-test-1",
            "mobile:standard",
        );
        assert_eq!(
            pair_verification_code(
                "  afp_test_0123456789abcdef ",
                "HTTPS://MacBookPro.tail64535c.ts.net:443/",
                " env-test-1 ",
                "anything-else",
            ),
            golden
        );
        assert_ne!(
            pair_verification_code(
                "afp_test_0123456789abcdef",
                "https://macbookpro.tail64535c.ts.net",
                "env-test-1",
                "mobile:readonly",
            ),
            golden
        );
        assert_ne!(
            pair_verification_code(
                "afp_test_0123456789abcdef",
                "https://macbookpro.tail64535c.ts.net:8443",
                "env-test-1",
                "mobile:standard",
            ),
            golden
        );
    }

    #[test]
    fn normalize_pair_host_drops_default_ports_only() {
        assert_eq!(
            normalize_pair_host("http://127.0.0.1:80/"),
            "http://127.0.0.1"
        );
        assert_eq!(
            normalize_pair_host("http://127.0.0.1:4327"),
            "http://127.0.0.1:4327"
        );
        assert_eq!(
            normalize_pair_host("https://Desk.example:443"),
            "https://desk.example"
        );
        assert_eq!(
            normalize_pair_host("https://desk.example:80"),
            "https://desk.example:80"
        );
        assert_eq!(
            normalize_pair_host("http://[::1]:4327/"),
            "http://[::1]:4327"
        );
    }

    #[test]
    fn normalize_pair_scope_defaults_to_standard() {
        assert_eq!(normalize_pair_scope("mobile:readonly"), "mobile:readonly");
        assert_eq!(normalize_pair_scope("mobile:standard"), "mobile:standard");
        assert_eq!(normalize_pair_scope(" mobile:readonly"), "mobile:standard");
        assert_eq!(normalize_pair_scope(""), "mobile:standard");
    }
}
