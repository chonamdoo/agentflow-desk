pub use crate::features::af_cli::cli as af_cli;
pub use crate::features::af_cli::compositions as af_compositions;
pub mod automations_github_qa;
mod empty_project;
pub mod network_mobile_config;
pub mod projects_settings;
pub mod providers_secrets;
pub(crate) mod setup_recovery;
pub mod smalls;
pub mod smalls_history;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::write::{new_uuid, now_iso};
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::watch;
use uuid::Uuid;

use crate::auth::SessionSubscription;
use crate::capability::ProbeCtx;
use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_batch1::Batch1Context;
use crate::routes_wave0::{HostRuntimeState, json_error_opts};

const GRANT_TTL: Duration = Duration::from_secs(60);
pub const MAX_REMOTE_IMAGE_GRANTS: usize = 200;
const PAIR_CODE_TTL: Duration = Duration::from_secs(300);
const MOBILE_SESSION_DAYS: i64 = 30;
const MAX_ACTIVE_PAIR_CODES: usize = 64;

pub const SCOPE_MOBILE_STANDARD: &str = "mobile:standard";
pub const SCOPE_MOBILE_READONLY: &str = "mobile:readonly";
pub const SCOPE_QA_NODE: &str = "qa:node";

#[derive(Default)]
pub struct DiagnosticsState {
    pub enabled: bool,
    pub traces: Vec<Value>,
}

struct PairCodeGrant {
    code_digest: [u8; 32],
    bound_host: String,
    environment_id: String,
    scope: String,
    node_id: Option<String>,
    allowed_project_ids: Vec<String>,
    allowed_platforms: Vec<String>,
    expires_at: Instant,
}

struct MobileSessionRecord {
    personal: Option<(String, Uuid)>,
    token_digest: [u8; 32],
    ws_tickets: HashMap<String, Instant>,
    active: watch::Sender<bool>,
    label: String,
    scope: String,
    bound_host: String,
    node_id: Option<String>,
    allowed_project_ids: Vec<String>,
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
    }
}

#[derive(Debug, Clone, Default)]
pub struct QaNodeGrantScope {
    pub node_id: Option<String>,
    pub project_ids: Vec<String>,
    pub platforms: Vec<String>,
}

pub struct IssuedPairCode {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedMobileSession {
    pub session_id: String,
    pub label: String,
    pub scope: String,
    pub bound_host: String,
    pub node_id: Option<String>,
    pub allowed_project_ids: Vec<String>,
    pub allowed_platforms: Vec<String>,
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
    pub(crate) setup_recovery_scope: Option<String>,
    pub setup_status_cache: Arc<crate::setup_status::SetupStatusCache>,
    pub provider_update: Arc<crate::provider_update::ProviderUpdateManager>,
    pub auth_checks: Arc<crate::account_auth_runtime::AuthCheckCoordinator>,
    pub usage_cache: Arc<crate::account_auth_runtime::UsageQueryCache>,
    pub active_account_turns: Arc<Mutex<HashMap<String, HashMap<String, String>>>>,
    pub logging_out_accounts: Arc<Mutex<std::collections::HashSet<String>>>,
    account_op_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub power_gate: Mutex<Option<Arc<crate::power_gate::PowerGate>>>,
    pair_codes: Mutex<HashMap<String, PairCodeGrant>>,
    mobile_sessions: Mutex<HashMap<String, MobileSessionRecord>>,
    pub(crate) personal: crate::personal_access::PersonalAccess,
    pub(crate) personal_device_queries: crate::personal_connections::device::DeviceQueryService,
    remote_access_lock: Mutex<()>,
    pub(crate) secrets_lock: Mutex<()>,
    pub(crate) direct_api_lock: Arc<tokio::sync::Mutex<()>>,
    pub(crate) direct_api: Arc<crate::direct_api::DirectApiRuntimeState>,
    pub mcp_install_intents: crate::mcp_marketplace_runtime::McpInstallIntentStore,
    pub mcp_remote_catalog: crate::mcp_marketplace_runtime::McpRemoteCatalogCache,
    pub claude_sdk: Mutex<smalls::ClaudeSdkRuntimeState>,
    #[cfg(any(test, feature = "test-support"))]
    pub image_test_overrides: Mutex<smalls::ImageTestOverrides>,
    #[cfg(any(test, feature = "test-support"))]
    material_ref_guard_disabled: std::sync::atomic::AtomicBool,
}

pub(crate) struct AccountLogoutInProgressGuard {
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

impl Batch2State {
    pub(crate) fn begin_account_logout(&self, account_id: &str) -> AccountLogoutInProgressGuard {
        if let Ok(mut guard) = self.logging_out_accounts.lock() {
            guard.insert(account_id.to_string());
        }
        AccountLogoutInProgressGuard {
            set: Arc::clone(&self.logging_out_accounts),
            account_id: account_id.to_string(),
        }
    }

    pub(crate) fn account_op_lock(&self, account_id: &str) -> Arc<tokio::sync::Mutex<()>> {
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

    pub(crate) fn direct_api_keystore(&self) -> Arc<dyn af_vault::keystore::MasterKeyStore> {
        self.direct_api.keystore()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_direct_api_keystore(
        &self,
        keystore: Arc<dyn af_vault::keystore::MasterKeyStore>,
    ) {
        self.direct_api.set_keystore(keystore);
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
    pub(crate) fn set_test_material_ref_guard_disabled(&self, disabled: bool) {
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
    pub(crate) fn remote_image_connect_override(
        &self,
        authority: &str,
    ) -> Option<std::net::SocketAddr> {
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
    pub(crate) fn remote_image_resolution(
        &self,
        authority: &str,
    ) -> Option<Vec<std::net::SocketAddr>> {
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

    fn with_mobile_session<T>(
        &self,
        token: &str,
        f: impl FnOnce(&mut MobileSessionRecord) -> T,
    ) -> Option<T> {
        let digest = sha256_digest(token.trim().as_bytes());
        let mut sessions = self.mobile_sessions.lock().ok()?;
        let now = Instant::now();
        let session = sessions.values_mut().find(|s| {
            s.expires_at > now
                && is_valid_mobile_scope(&s.scope)
                && bool::from(s.token_digest.ct_eq(&digest))
        })?;
        Some(f(session))
    }

    fn issue_mobile_ws_ticket(&self, token: &str) -> Option<String> {
        self.with_mobile_session(token, |session| {
            let now = Instant::now();
            session.ws_tickets.retain(|_, expiry| *expiry > now);
            let ticket = new_uuid();
            session.ws_tickets.insert(ticket.clone(), now + GRANT_TTL);
            ticket
        })
    }

    pub(crate) fn take_mobile_ws_ticket_for_host(
        &self,
        ticket: &str,
        request_host: &str,
    ) -> Option<(String, SessionSubscription)> {
        let mut sessions = self.mobile_sessions.lock().ok()?;
        let now = Instant::now();
        sessions.iter_mut().find_map(|(id, session)| {
            if !is_valid_mobile_scope(&session.scope)
                || session.expires_at <= now
                || !hosts_match(&session.bound_host, request_host)
            {
                return None;
            }
            let expiry = session.ws_tickets.remove(ticket)?;
            (expiry > now).then(|| (id.clone(), session.subscribe()))
        })
    }

    pub(crate) fn mobile_subscription(&self, token: &str) -> Option<SessionSubscription> {
        self.with_mobile_session(token, |session| session.subscribe())
    }

    pub fn set_power_gate(&self, power_gate: Option<Arc<crate::power_gate::PowerGate>>) {
        if let Ok(mut guard) = self.power_gate.lock() {
            *guard = power_gate;
        }
    }

    pub fn power_gate(&self) -> Option<Arc<crate::power_gate::PowerGate>> {
        self.power_gate.lock().ok().and_then(|guard| guard.clone())
    }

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
                    code_digest,
                    bound_host: bound_host.clone(),
                    environment_id: environment_id.clone(),
                    scope: scope.clone(),
                    node_id: bound_node_id.clone(),
                    allowed_project_ids: allowed_project_ids.clone(),
                    allowed_platforms: allowed_platforms.clone(),
                    expires_at: expires_instant,
                },
            );
        }

        IssuedPairCode {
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
            sessions.retain(|_, s| s.expires_at > now);
            sessions.insert(
                session_id.clone(),
                MobileSessionRecord {
                    personal: None,
                    token_digest,
                    ws_tickets: HashMap::new(),
                    active: watch::channel(true).0,
                    label: input.device_name,
                    scope: effective_scope.clone(),
                    bound_host: bound_host.clone(),
                    node_id: bound_node_id.clone(),
                    allowed_project_ids: allowed_project_ids.clone(),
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
        sessions.retain(|_, s| s.expires_at > now);
        sessions.iter().find_map(|(id, record)| {
            if bool::from(record.token_digest.ct_eq(&candidate_digest)) {
                Some(VerifiedMobileSession {
                    session_id: id.clone(),
                    label: record.label.clone(),
                    scope: record.scope.clone(),
                    bound_host: record.bound_host.clone(),
                    node_id: record.node_id.clone(),
                    allowed_project_ids: record.allowed_project_ids.clone(),
                    allowed_platforms: record.allowed_platforms.clone(),
                })
            } else {
                None
            }
        })
    }

    pub fn verified_mobile_session_by_id(&self, session_id: &str) -> Option<VerifiedMobileSession> {
        let now = Instant::now();
        let mut sessions = self.mobile_sessions.lock().ok()?;
        sessions.retain(|_, s| s.expires_at > now);
        sessions
            .get(session_id)
            .map(|record| VerifiedMobileSession {
                session_id: session_id.to_string(),
                label: record.label.clone(),
                scope: record.scope.clone(),
                bound_host: record.bound_host.clone(),
                node_id: record.node_id.clone(),
                allowed_project_ids: record.allowed_project_ids.clone(),
                allowed_platforms: record.allowed_platforms.clone(),
            })
    }

    pub fn verify_cds_token_for_host(&self, token: &str, request_host: &str) -> Option<String> {
        let session = self.verify_cds_token(token)?;
        if hosts_match(&session.bound_host, request_host) {
            Some(session.scope)
        } else {
            None
        }
    }

    pub fn live_mobile_device_ids(&self) -> std::collections::HashSet<String> {
        let now = Instant::now();
        let Ok(mut sessions) = self.mobile_sessions.lock() else {
            return std::collections::HashSet::new();
        };
        sessions.retain(|_, s| s.expires_at > now);
        sessions.keys().cloned().collect()
    }

    pub fn live_standard_mobile_device_ids(&self) -> std::collections::HashSet<String> {
        let now = Instant::now();
        let Ok(mut sessions) = self.mobile_sessions.lock() else {
            return std::collections::HashSet::new();
        };
        sessions.retain(|_, s| s.expires_at > now);
        sessions
            .iter()
            .filter_map(|(id, record)| {
                (record.scope == SCOPE_MOBILE_STANDARD).then_some(id.clone())
            })
            .collect()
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
        let Ok(mut sessions) = self.mobile_sessions.lock() else {
            return Ok(false);
        };
        Ok(sessions.remove(device_id).is_some())
    }

    pub fn revoke_all_devices(&self) {
        let _ = self.revoke_all_devices_with_persist(|| Ok::<(), std::convert::Infallible>(()));
    }

    pub fn revoke_all_devices_with_persist<E>(
        &self,
        persist: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let _tx_guard = self
            .remote_access_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        persist()?;
        self.personal_device_queries.revoke_all();
        if let Ok(mut sessions) = self.mobile_sessions.lock() {
            sessions.clear();
        }
        Ok(())
    }

    pub(crate) fn personal_mobile(
        &self,
        id: &str,
        account: &str,
        decision: Option<bool>,
    ) -> Option<(Option<Uuid>, bool)> {
        let mut sessions = self.mobile_sessions.lock().ok()?;
        let session = sessions.get_mut(id)?;
        if session.scope != SCOPE_MOBILE_STANDARD
            || session.expires_at <= Instant::now()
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
        self.mobile_sessions.lock().is_ok_and(|sessions| {
            sessions.iter().any(|(id, record)| {
                record.scope == "mobile:standard" && record.expires_at > Instant::now() && valid(id)
            })
        })
    }

    pub fn mobile_session_count(&self) -> u32 {
        let now = Instant::now();
        let Ok(mut sessions) = self.mobile_sessions.lock() else {
            return 0;
        };
        sessions.retain(|_, s| s.expires_at > now);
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
                    label,
                    scope,
                    bound_host,
                    node_id,
                    allowed_project_ids,
                    allowed_platforms,
                    expires_at: now_inst + rem,
                },
            );
        }
    }
}

pub fn is_valid_mobile_scope(scope: &str) -> bool {
    matches!(scope, SCOPE_MOBILE_STANDARD | SCOPE_MOBILE_READONLY)
}

pub fn is_valid_pair_scope(scope: &str) -> bool {
    matches!(
        scope,
        SCOPE_MOBILE_STANDARD | SCOPE_MOBILE_READONLY | SCOPE_QA_NODE
    )
}

/// Version of the pairing verification code scheme returned as `verificationVersion`.
pub const PAIR_VERIFICATION_VERSION: u8 = 1;

/// Derives the 6-character pairing verification code (`ABC — DEF`) shown on both the desktop and the phone.
///
/// The preimage is `af-pair-sas-v1|{code}|{host}|{env}|{scope}` with the code and env trimmed,
/// the host normalized by [`normalize_pair_host`] and the scope normalized by [`normalize_pair_scope`].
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

/// Normalizes a pairing host to lowercase `scheme://host[:port]` without a trailing slash or a default port.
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

/// Maps any scope other than an exact `mobile:readonly` to `mobile:standard`.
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
    for (idx, chunk) in bytes.chunks_exact(2).enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[idx] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

pub struct Batch2Context<'a> {
    pub db: &'a Arc<DeskDb>,
    pub state: &'a Arc<Batch2State>,
    pub server_state: Option<Arc<crate::server::ServerState>>,
    pub tailscale_serve: Option<&'a Arc<crate::tailscale_serve::TailscaleServeManager>>,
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
    pub host_state: &'a HostRuntimeState,
    pub model_discovery: Option<&'a Arc<ModelDiscoveryCache>>,
    pub install_token: &'a str,
    pub version: &'a str,
    pub port: u16,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
}

impl<'a> Batch2Context<'a> {
    pub fn as_batch1(&self) -> Batch1Context<'a> {
        Batch1Context {
            grant: crate::policy_shadow::elevation_grant_for_actor(self.actor),
            actor: self.actor,
            db: self.db,
            af_attach: self
                .server_state
                .as_ref()
                .map(|state| state.af_attach_read_view()),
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
            capability_probe: ProbeCtx::default(),
            recall_scope: crate::approved_recall::recall_scope_for_bearer(
                self.actor,
                self.bearer_token,
                |token| self.state.verify_cds_token(token),
            ),
            subagent_control: None,
            work_tasks: None,
        }
    }
}

pub fn parse_json_body(
    body: &[u8],
    ctx: &Batch2Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if body.is_empty() {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected JSON request body",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(val) => Ok(val),
        Err(err) => Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            &format!("Invalid JSON: {err}"),
            ctx.csp_host,
            ctx.skip_csp,
        ))),
    }
}

#[cfg(feature = "skills-sync")]
async fn handle_skills_sync_route(
    method: &Method,
    trimmed: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    crate::skills_sync::handle(method, trimmed, ctx).await
}

#[cfg(not(feature = "skills-sync"))]
async fn handle_skills_sync_route(
    _method: &Method,
    _trimmed: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    Some(json_error_opts(
        StatusCode::NOT_FOUND,
        "feature_disabled",
        "skills-sync feature is disabled in this build",
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

pub fn parse_json_body_or_empty_obj(
    body: &[u8],
    ctx: &Batch2Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if body.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    parse_json_body(body, ctx)
}

async fn evaluate_policy(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let target = match serde_json::from_slice::<crate::policy_api::Target>(ctx.body) {
        Ok(target) => target,
        Err(err) => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &err.to_string(),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let data_dir = ctx.data_dir.to_path_buf();
    let grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let mode = ctx.host_state.current_mode();
    let direct_api = Arc::clone(&ctx.state.direct_api);
    let keystore = ctx.state.direct_api_keystore();
    let res = crate::routes_batch1::run_db(ctx.db, move |db| {
        let direct_api_probe =
            direct_api.probe_snapshot(Some(db), Some(&data_dir), Some(Arc::clone(&keystore)));
        let direct_api_account_ready = crate::capability::Capability::for_direct_api_runtime(
            &target.provider,
        )
        .is_some_and(|cap| {
            cap.direct_api_runtime_id().is_some_and(|runtime_id| {
                direct_api.is_account_ready(
                    db,
                    &data_dir,
                    runtime_id,
                    target.account_id.as_deref(),
                    Arc::clone(&keystore),
                )
            })
        });
        let direct_api_pricing = direct_api.pricing_catalog();
        crate::policy_api::evaluate_with_direct_api(
            db,
            &data_dir,
            mode,
            grant,
            &target,
            crate::policy_api::DirectApiInputs {
                probe: Some(direct_api_probe),
                account_ready: direct_api_account_ready,
                pricing: Some(direct_api_pricing.as_ref()),
            },
        )
    })
    .await;
    match res {
        Ok(crate::policy_api::Evaluation::Slot(slot)) => crate::routes_wave0::json_response_opts(
            StatusCode::OK,
            &slot,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok(crate::policy_api::Evaluation::CapabilityUnavailable(capability, reason)) => {
            crate::capability::unavailable_response(capability, reason, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => crate::routes_batch1::db_error_response(err, &ctx.as_batch1()),
    }
}

pub async fn try_handle_batch2(
    method: &Method,
    decoded_path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let trimmed = decoded_path.strip_prefix("/api")?;

    if trimmed == "/policy/evaluate" && *method == Method::POST {
        return Some(evaluate_policy(ctx).await);
    }
    if trimmed.starts_with("/af/")
        && let Some(refusal) = crate::features::af_cli::access::refuse(method, trimmed, ctx).await
    {
        return Some(refusal);
    }
    if trimmed == "/af/review" || trimmed.starts_with("/af/review/") {
        return crate::features::af_cli::review::handle(method, trimmed, ctx).await;
    }
    if trimmed == "/af/start" && *method == Method::POST {
        let preflight = crate::features::af_cli::review::collect_start_preflight_for_ctx(ctx).await;
        let mut resp = af_cli::handle(method, trimmed, ctx).await?;
        if let Some(pf) = preflight {
            crate::features::af_cli::review::attach_start_preflight_value(pf, &mut resp).await;
        }
        return Some(resp);
    }
    if trimmed.starts_with("/af/") || trimmed == "/af" {
        return af_cli::handle(method, trimmed, ctx).await;
    }
    if let Some(resp) = smalls::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if let Some(resp) = smalls_history::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if trimmed.starts_with("/skills/sync/") {
        return handle_skills_sync_route(method, trimmed, ctx).await;
    }
    if let Some(resp) = crate::starter_issues::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if let Some(resp) = crate::project_materials::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if trimmed == "/projects/empty" && *method == Method::POST {
        return Some(empty_project::create(ctx).await);
    }
    if let Some(resp) = crate::completion_checks::handle(method, trimmed, ctx).await {
        return Some(resp);
    }
    if trimmed == "/projects"
        || trimmed.starts_with("/projects/")
            && !trimmed.contains("/automations")
            && !trimmed.contains("/github")
        || trimmed == "/settings"
        || trimmed == "/settings/feature-status"
        || trimmed == "/shutdown"
        || trimmed == "/files"
        || trimmed == "/files/walkthrough"
    {
        return projects_settings::handle(method, trimmed, ctx).await;
    }
    if trimmed.starts_with("/provider-accounts")
        || trimmed.starts_with("/providers")
        || trimmed.starts_with("/setup")
        || trimmed.starts_with("/secrets")
        || trimmed.starts_with("/updates")
    {
        return providers_secrets::handle(method, trimmed, ctx).await;
    }
    if trimmed.starts_with("/network")
        || trimmed.starts_with("/auth")
        || trimmed.starts_with("/mobile")
        || trimmed.starts_with("/agent-config")
        || trimmed.ends_with("/agent-config/loaded")
        || trimmed.starts_with("/mcp-marketplace")
        || trimmed == "/mcp/preview"
    {
        return network_mobile_config::handle(method, trimmed, ctx).await;
    }
    automations_github_qa::handle(method, trimmed, ctx).await
}

pub(crate) fn bad_request(message: &str, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        message,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub(crate) fn decode_project_id(
    raw: &str,
    ctx: &Batch2Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    let decoded = crate::auth::decode_uri_component_strict(raw.as_bytes())
        .map_err(|()| Box::new(bad_request("Invalid percent-encoding in project id", ctx)))?;
    let trimmed = decoded.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed == "."
        || trimmed.contains("..")
    {
        return Err(Box::new(bad_request("Project id is invalid", ctx)));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn query_param(raw_query: Option<&str>, key: &str) -> Option<String> {
    let q = raw_query?;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

pub fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

pub(crate) fn parse_limit_param(
    raw_query: Option<&str>,
    default_limit: usize,
    max_limit: usize,
    ctx: &Batch2Context<'_>,
) -> Result<usize, Box<Response<Full<Bytes>>>> {
    let Some(raw) = query_param(raw_query, "limit") else {
        return Ok(default_limit);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Box::new(bad_request(
            "Query parameter 'limit' must be a positive integer",
            ctx,
        )));
    }
    let parsed = trimmed
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| {
            Box::new(bad_request(
                "Query parameter 'limit' must be a positive integer",
                ctx,
            ))
        })?;
    Ok(parsed.clamp(1, max_limit))
}

pub(crate) fn parse_bool_param(
    raw_query: Option<&str>,
    key: &str,
    ctx: &Batch2Context<'_>,
) -> Result<bool, Box<Response<Full<Bytes>>>> {
    let Some(raw) = query_param(raw_query, key) else {
        return Ok(false);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Ok(true),
        "0" | "false" => Ok(false),
        _ => Err(Box::new(bad_request(
            &format!("Query parameter '{key}' must be a boolean"),
            ctx,
        ))),
    }
}

pub(crate) fn verify_non_qa_cds_token(
    b2: &Batch2State,
    bearer_token: Option<&str>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<Option<VerifiedMobileSession>, Box<Response<Full<Bytes>>>> {
    let Some(bearer) = bearer_token.filter(|tok| tok.starts_with("cds_")) else {
        return Ok(None);
    };
    let Some(verified) = b2.verify_cds_token(bearer) else {
        return Err(Box::new(json_error_opts(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Missing or invalid token",
            csp_host,
            skip_csp,
        )));
    };
    if verified.scope == SCOPE_QA_NODE {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This endpoint is not permitted for a qa:node session.",
            csp_host,
            skip_csp,
        )));
    }
    Ok(Some(verified))
}

pub(crate) fn enforce_cds_project_scope(
    project_id: &str,
    allowed_project_ids: &[String],
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    if allowed_project_ids.is_empty() {
        return Ok(());
    }
    let scope = crate::approved_recall::RecallProjectScope::from_allowed(Some(
        allowed_project_ids.to_vec(),
    ));
    let aliases =
        crate::features::read_api::registry::Registry::aliases(ctx.db).unwrap_or_default();
    if !scope.allows(Some(project_id), &aliases) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "This session is not permitted to access this project.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    Ok(())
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
