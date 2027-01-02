use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use af_desk_db::write::{now_iso, write_json_atomic};
use af_desk_db::{is_provider_disabled, read_disabled_providers};
use af_protocol::pm_delegation::OrchestrationCapability;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{ChildStdout, Command};

mod outcomes;
mod process;

pub use outcomes::{
    DiscoveryBatch, DiscoveryFailure, DiscoveryFailureKind, OmittedModelCollector,
    OmittedModelReason, OmittedModelReasonSummary,
};
pub(crate) use outcomes::{
    MAX_DISCOVERY_ITEMS, MAX_DISCOVERY_LINES, MAX_DISCOVERY_VALID_MODELS, is_placeholder_model_key,
    resolve_discovery_fallback, validate_discovered_model_id,
};
use outcomes::{finalize_discovery_batch, normalize_persisted_entry};

pub(crate) use process::{
    DiscoveryReader, read_discovery_json_line_matching, run_discovery_cli,
    run_discovery_cli_with_auth_check, run_discovery_rpc,
};

pub use crate::account_selection::select_active_account_for_provider;
use crate::agy_account::{resolve_agy_account_env, resolve_user_home_dir};
use crate::providers::drivers::{
    build_enriched_path, probe_installed_provider_binary, resolve_account_env_for_spec,
};
use crate::providers::{
    DiscoveryContext, ModelOrchestrationQuery, ModelRefreshPolicy,
    ObservedNativeOrchestrationSignal, ProfileDirEnv, QuotaRefreshPolicy, SupportedProvider,
};

pub use crate::providers::agy::parse_agy_models_output;
pub use crate::providers::claude::parse_claude_control_models;
pub use crate::providers::codex::parse_codex_model_list_page;

const CACHE_FILE_NAME: &str = "provider-models-cache.json";
const CACHE_SCHEMA_VERSION: u32 = 2;
pub(crate) const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(12);
const MODEL_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const FAILED_RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const CLI_FINGERPRINT_CACHE_TTL: Duration = Duration::from_secs(5);
const CLI_FINGERPRINT_CACHE_MAX_ENTRIES: usize = 8;
const HOST_QUOTA_PROBE_COOLDOWN: Duration = Duration::from_secs(60);
const HOST_QUOTA_MAX_BACKOFF_SHIFT: u32 = 4;
const HOST_QUOTA_FRESH_TTL: Duration = Duration::from_secs(300);
pub(crate) const CODEX_MAX_PAGES: usize = 10;

/// Binary and environment fingerprint used to invalidate cached live model discovery results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryFingerprint {
    pub binary_path: String,
    pub file_size_bytes: u64,
    pub mtime_unix_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_agy_home: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_scope_hash: Option<String>,
}

/// Cached live or failed model discovery state for a single provider CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedProviderModels {
    pub provider: String,
    pub fingerprint: BinaryFingerprint,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
    #[serde(default)]
    pub models: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_model_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted_model_reasons: Vec<OmittedModelReasonSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<DiscoveryFailureKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredServiceTier {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModel {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_id: Option<String>,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    #[serde(default, rename = "serviceTiers")]
    pub service_tiers: Vec<DiscoveredServiceTier>,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionModel {
    #[serde(skip)]
    pub host_default: bool,
    #[serde(skip)]
    pub model_alias: Option<String>,
    #[serde(skip)]
    pub is_default: bool,
    pub account_id: String,
    pub provider: String,
    pub provider_label: String,
    pub model: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    #[serde(default, rename = "serviceTiers")]
    pub service_tiers: Vec<DiscoveredServiceTier>,
    pub supports_boxing: bool,
    pub supports_horizontal: bool,
}

/// Result returned by `POST /api/providers/:id/refresh-models`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshProviderModelsResult {
    pub id: String,
    pub models: Vec<Value>,
    pub status: String,
    pub error: Option<String>,
    pub fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_model_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted_model_reasons: Vec<OmittedModelReasonSummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "discoveryFailureKind"
    )]
    pub failure_kind: Option<DiscoveryFailureKind>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedModelCacheFile {
    version: u32,
    providers: HashMap<String, CachedProviderModels>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    accounts: HashMap<String, CachedProviderModels>,
}

/// Returns `true` when a cached provider entry has exceeded its TTL or lacks a valid RFC-3339 timestamp.
pub fn is_entry_stale(
    entry: &CachedProviderModels,
    now_utc: chrono::DateTime<chrono::Utc>,
    live_ttl: Duration,
    failed_ttl: Duration,
) -> bool {
    let Some(raw) = entry.fetched_at.as_deref() else {
        return true;
    };
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return true;
    };
    let fetched_utc = parsed.with_timezone(&chrono::Utc);
    let ttl = if entry.status == "live" {
        live_ttl
    } else {
        failed_ttl
    };
    let Ok(ttl_chrono) = chrono::Duration::from_std(ttl) else {
        return true;
    };
    now_utc.signed_duration_since(fetched_utc) >= ttl_chrono
}

struct InFlightGuard {
    in_flight: Arc<Mutex<HashSet<String>>>,
    provider: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.in_flight.lock() {
            guard.remove(&self.provider);
        }
    }
}

struct QuotaProbeInFlightGuard {
    cache: Arc<ModelDiscoveryCache>,
    provider: String,
}

impl Drop for QuotaProbeInFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.cache.quota_probe_in_flight.lock() {
            guard.remove(&self.provider);
        }
    }
}

fn is_live_provider_entry(entry: &CachedProviderModels, provider: SupportedProvider) -> bool {
    entry.provider == provider.id() && entry.status == "live" && !entry.models.is_empty()
}

fn has_fresh_host_quota_window(
    limits: &af_desk_db::RateLimitsResponse,
    provider_id: &str,
    account_id: &str,
    now_utc: chrono::DateTime<chrono::Utc>,
) -> bool {
    let Ok(fresh_ttl) = chrono::Duration::from_std(HOST_QUOTA_FRESH_TTL) else {
        return false;
    };
    limits.windows.iter().any(|w| {
        if w.provider != provider_id
            || w.account_id != account_id
            || w.stale
            || matches!(w.status.as_str(), "stale" | "expired")
        {
            return false;
        }
        if let Some(resets_at) = w.resets_at.as_deref()
            && !chrono::DateTime::parse_from_rfc3339(resets_at)
                .is_ok_and(|dt| dt.with_timezone(&chrono::Utc) > now_utc)
        {
            return false;
        }
        chrono::DateTime::parse_from_rfc3339(&w.observed_at).is_ok_and(|dt| {
            now_utc.signed_duration_since(dt.with_timezone(&chrono::Utc)) < fresh_ttl
        })
    })
}

/// Notification payload emitted when live model discovery updates a provider entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvidersUpdatedEvent {
    pub provider: String,
    pub status: String,
    pub model_count: usize,
    pub fetched_at: Option<String>,
    pub reason: &'static str,
}

/// Async hook invoked after `ModelDiscoveryCache` persists an updated provider entry.
pub type ProvidersUpdatedNotifier =
    Arc<dyn Fn(ProvidersUpdatedEvent) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

pub type ModelsDiscoveredEnroller =
    Arc<dyn Fn(String, Vec<String>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

const DERIVED_MODEL_TRAIT_KEYS: &[&str] =
    &["contextWindow", "family", "visualDecision", "orchestration"];

fn live_model_ids<'a>(
    entries: impl Iterator<Item = &'a CachedProviderModels>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut ids = BTreeMap::<String, BTreeSet<String>>::new();
    for entry in entries.filter(|e| e.status == "live") {
        for model in &entry.models {
            for key in ["id", "resolvedId"] {
                if let Some(id) = non_empty_str(model.get(key))
                    && af_protocol::policy::is_valid_model_id(id)
                {
                    ids.entry(entry.provider.clone())
                        .or_default()
                        .insert(id.to_owned());
                }
            }
        }
    }
    ids
}

fn strip_derived_model_traits(mut models: Vec<Value>) -> Vec<Value> {
    for model in &mut models {
        if let Some(entry) = model.as_object_mut() {
            for key in DERIVED_MODEL_TRAIT_KEYS {
                entry.remove(*key);
            }
        }
    }
    models
}

pub fn ensure_model_labels(mut models: Vec<Value>) -> Vec<Value> {
    for model in &mut models {
        let Some(entry) = model.as_object_mut() else {
            continue;
        };
        let id_name = non_empty_str(entry.get("id")).map(ToString::to_string);
        if non_empty_str(entry.get("label")).is_none()
            && let Some(label) = non_empty_str(entry.get("displayName"))
                .map(ToString::to_string)
                .or(id_name)
        {
            entry.insert("label".to_string(), Value::String(label));
        }
    }
    models
}

struct CachedCliFingerprint {
    data_dir: PathBuf,
    accounts_key: [u8; 32],
    settings_fp: (u64, u64, u32),
    revision: u64,
    expires_at: Instant,
    digest: String,
}

fn file_meta_fingerprint(path: &Path) -> (u64, u64, u32) {
    match fs::metadata(path) {
        Ok(meta) => {
            let (secs, nanos) = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| (d.as_secs(), d.subsec_nanos()))
                .unwrap_or((0, 0));
            (meta.len(), secs, nanos)
        }
        Err(_) => (0, 0, 0),
    }
}

fn hash_accounts_key(accounts: &[Value]) -> [u8; 32] {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    if let Ok(encoded) = serde_json::to_vec(accounts) {
        hasher.update(encoded);
    }
    hasher.finalize().into()
}

/// Thread-safe cache of zero-turn live CLI model discovery results backed by `provider-models-cache.json`.
pub struct ModelDiscoveryCache {
    catalog: Arc<ModelCatalog>,
    in_flight: Arc<Mutex<HashSet<String>>>,
    quota_probe_in_flight: Mutex<HashSet<String>>,
    quota_probe_backoff: Mutex<HashMap<String, (Instant, u32)>>,
    provider_locks: Arc<[tokio::sync::Mutex<()>; SupportedProvider::ALL.len()]>,
    home_override: Option<PathBuf>,
    path_override: Option<String>,
    live_discovery_disabled: AtomicBool,
    #[cfg(any(test, feature = "test-support"))]
    isolated_bin_dir: Option<PathBuf>,
}

struct AccountUpdate {
    id: String,
    generation: Option<i64>,
    entry: CachedProviderModels,
}

#[derive(Default)]
struct AccountBatch {
    accounts: Vec<AccountUpdate>,
    replace_accounts: bool,
    active: Option<ActiveProfiles>,
    invalidation: u64,
}

type ActiveProfiles = HashMap<String, (&'static str, Option<i64>)>;

impl AccountUpdate {
    fn is_current(&self, active: &ActiveProfiles) -> bool {
        active.get(&self.id).is_some_and(|(kind, current)| {
            *kind == self.entry.provider && self.generation.is_none_or(|g| Some(g) == *current)
        })
    }
}

fn active_profiles(accounts: &[Value]) -> ActiveProfiles {
    SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| {
            subscription_profiles(provider, accounts)
                .into_iter()
                .map(move |(id, row)| {
                    (
                        id,
                        (
                            provider.id(),
                            row.and_then(|a| a["authGeneration"].as_i64()),
                        ),
                    )
                })
        })
        .collect()
}

#[derive(Default)]
struct ModelCatalog {
    account_db: std::sync::OnceLock<std::sync::Weak<af_desk_db::DeskDb>>,
    invalidation: std::sync::atomic::AtomicU64,
    state: Mutex<PersistedModelCacheFile>,
    writer: Mutex<()>,
    revision: std::sync::atomic::AtomicU64,
    cli_fingerprint_cache: Mutex<Vec<CachedCliFingerprint>>,
    failed_revalidation_cooldowns: Mutex<HashMap<String, Instant>>,
    on_updated: Mutex<Option<ProvidersUpdatedNotifier>>,
    on_models_discovered: Mutex<Option<ModelsDiscoveredEnroller>>,
}

impl ModelCatalog {
    async fn notify_models_discovered(&self, provider: String, ids: BTreeSet<String>) {
        let enroller = self
            .on_models_discovered
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(cb) = enroller {
            cb(provider, ids.into_iter().collect()).await;
        }
    }

    async fn commit_entries(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        primary: Option<(CachedProviderModels, &'static str)>,
        mut accounts: Vec<AccountUpdate>,
        replace_accounts: bool,
    ) {
        let invalidation = self.invalidation.load(Ordering::Acquire);
        let active = if let Some(db) = self.account_db.get().and_then(std::sync::Weak::upgrade) {
            let rows =
                match crate::http_primitives::run_db(&db, |d| d.list_provider_accounts()).await {
                    Ok(rows) => rows,
                    Err(err) => {
                        eprintln!("model cache account reconciliation failed: {err}");
                        return;
                    }
                };
            let active = active_profiles(&rows);
            accounts.retain(|update| update.is_current(&active));
            Some(active)
        } else {
            None
        };
        let updates = primary
            .iter()
            .map(|(entry, _)| entry)
            .chain(accounts.iter().map(|update| &update.entry));
        for (id, ids) in live_model_ids(updates) {
            self.notify_models_discovered(id, ids).await;
        }
        let event = primary
            .as_ref()
            .map(|(entry, reason)| ProvidersUpdatedEvent {
                provider: entry.provider.clone(),
                status: entry.status.clone(),
                model_count: entry.models.len(),
                fetched_at: entry.fetched_at.clone(),
                reason,
            });
        self.persist(
            data_dir,
            provider,
            primary.map(|(entry, _)| entry),
            AccountBatch {
                accounts,
                replace_accounts,
                active,
                invalidation,
            },
        );
        let notifier = self.on_updated.lock().ok().and_then(|guard| guard.clone());
        if let (Some(cb), Some(event)) = (notifier, event) {
            cb(event).await;
        }
    }

    fn persist(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        primary: Option<CachedProviderModels>,
        batch: AccountBatch,
    ) {
        self.update(data_dir, |state| {
            let AccountBatch {
                mut accounts,
                replace_accounts,
                mut active,
                invalidation,
            } = batch;
            if self.invalidation.load(Ordering::Acquire) != invalidation {
                let Some(db) = self.account_db.get().and_then(std::sync::Weak::upgrade) else {
                    return false;
                };
                let Ok(rows) = db.list_provider_accounts() else {
                    return false;
                };
                let latest = active_profiles(&rows);
                accounts.retain(|update| update.is_current(&latest));
                active = Some(latest);
            }
            if let Some(active) = active {
                self.prune(state, &active);
            }
            if let Some(entry) = primary {
                state.providers.insert(entry.provider.clone(), entry);
            }
            if replace_accounts {
                state.accounts.retain(|id, entry| {
                    entry.provider != provider.id()
                        || accounts.iter().any(|update| &update.id == id)
                });
            }
            for AccountUpdate { id, entry, .. } in accounts {
                let key = format!("account:{id}");
                if entry.status == "live" {
                    self.clear_failed_revalidation(&key);
                } else {
                    self.record_failed_revalidation(&key);
                    if entry.failure_kind != Some(DiscoveryFailureKind::AuthRequired)
                        && state.accounts.get(&id).is_some_and(|prev| {
                            is_live_provider_entry(prev, provider)
                                && prev.fingerprint == entry.fingerprint
                        })
                    {
                        continue;
                    }
                }
                state.accounts.insert(id, entry);
            }
            true
        });
    }

    fn prune(&self, state: &mut PersistedModelCacheFile, active: &ActiveProfiles) -> bool {
        let before = state.accounts.len();
        state.accounts.retain(|id, entry| {
            let keep = active
                .get(id)
                .is_some_and(|(kind, _)| *kind == entry.provider);
            if !keep {
                self.clear_failed_revalidation(&format!("account:{id}"));
            }
            keep
        });
        before != state.accounts.len()
    }

    fn update(&self, data_dir: &Path, change: impl FnOnce(&mut PersistedModelCacheFile) -> bool) {
        let Ok(_writer) = self.writer.lock() else {
            return;
        };
        let mut snapshot = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if !change(&mut state) {
                return;
            }
            state.version = CACHE_SCHEMA_VERSION;
            self.revision.fetch_add(1, Ordering::Release);
            if let Ok(mut guard) = self.cli_fingerprint_cache.lock() {
                guard.clear();
            }
            state.clone()
        };
        for entry in snapshot
            .providers
            .values_mut()
            .chain(snapshot.accounts.values_mut())
        {
            entry.models =
                strip_derived_model_traits(ensure_model_labels(std::mem::take(&mut entry.models)));
        }
        if let Ok(val) = serde_json::to_value(snapshot)
            && let Err(err) = write_json_atomic(&data_dir.join(CACHE_FILE_NAME), &val)
        {
            eprintln!("model cache write failed: {err}");
        }
    }

    fn record_failed_revalidation(&self, provider: &str) {
        if let Ok(mut guard) = self.failed_revalidation_cooldowns.lock() {
            guard.insert(provider.to_string(), Instant::now());
        }
    }

    fn clear_failed_revalidation(&self, provider: &str) {
        if let Ok(mut guard) = self.failed_revalidation_cooldowns.lock() {
            guard.remove(provider);
        }
    }
}

impl ModelDiscoveryCache {
    /// Creates a new cache and synchronously loads any persisted entries from `<data_dir>/provider-models-cache.json`.
    pub fn new(data_dir: Option<&Path>) -> Self {
        Self::new_with_env(data_dir, None, None)
    }

    /// Creates a cache with explicit `HOME` and `PATH` overrides for deterministic unit and integration tests.
    pub fn new_with_env(
        data_dir: Option<&Path>,
        home_override: Option<PathBuf>,
        path_override: Option<String>,
    ) -> Self {
        let disabled = std::env::var("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY").as_deref() == Ok("1");
        Self::new_with_isolation(data_dir, home_override, path_override, disabled)
    }

    /// Creates a cache with explicit `HOME`, `PATH`, and live-discovery disable flag for isolated tests.
    pub fn new_with_isolation(
        data_dir: Option<&Path>,
        home_override: Option<PathBuf>,
        path_override: Option<String>,
        live_discovery_disabled: bool,
    ) -> Self {
        let initial = data_dir
            .map(|dir| load_persisted_cache(dir, home_override.as_deref()))
            .unwrap_or_default();
        Self {
            catalog: Arc::new(ModelCatalog {
                state: Mutex::new(initial),
                revision: std::sync::atomic::AtomicU64::new(1),
                ..Default::default()
            }),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            quota_probe_in_flight: Mutex::new(HashSet::new()),
            quota_probe_backoff: Mutex::new(HashMap::new()),
            provider_locks: Arc::new(std::array::from_fn(|_| tokio::sync::Mutex::new(()))),
            home_override,
            path_override,
            live_discovery_disabled: AtomicBool::new(live_discovery_disabled),
            #[cfg(any(test, feature = "test-support"))]
            isolated_bin_dir: None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn new_with_isolated_live_enabled(
        data_dir: &Path,
        home_override: PathBuf,
        bin_dir: &Path,
    ) -> Self {
        let mut cache = Self::new_with_isolation(
            Some(data_dir),
            Some(home_override),
            Some(bin_dir.display().to_string()),
            false,
        );
        cache.isolated_bin_dir = Some(bin_dir.to_path_buf());
        cache
    }

    /// Returns `true` when live model discovery has been disabled by environment or test isolation.
    pub fn is_live_discovery_disabled(&self) -> bool {
        if self.live_discovery_disabled.load(Ordering::Relaxed) {
            return true;
        }
        #[cfg(any(test, feature = "test-support"))]
        if self.isolated_bin_dir.is_some() {
            return false;
        }
        std::env::var("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY").as_deref() == Ok("1")
    }

    fn resolve_binary(
        &self,
        provider: SupportedProvider,
        home_dir: Option<&Path>,
        env_path: Option<&str>,
    ) -> Option<PathBuf> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(bin_dir) = self.isolated_bin_dir.as_deref() {
            return resolve_binary_in_dir(provider, bin_dir);
        }
        resolve_discovery_binary(provider, home_dir, env_path)
    }

    fn child_discovery_env(&self, home_dir: &Path, env_path: Option<&str>) -> ChildDiscoveryEnv {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(bin_dir) = self.isolated_bin_dir.as_deref() {
            return isolated_child_discovery_env(home_dir, bin_dir);
        }
        build_child_discovery_env(home_dir, env_path)
    }

    fn subscription_child_env_for(
        &self,
        data: &Path,
        home: &Path,
        path: Option<&str>,
        provider: &str,
        account: Option<&Value>,
    ) -> Option<ChildDiscoveryEnv> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(bin_dir) = self.isolated_bin_dir.as_deref() {
            return isolated_subscription_child_env(data, home, bin_dir, provider, account);
        }
        subscription_child_env(data, home, path, provider, account)
    }

    fn env_agy_home(&self) -> Option<String> {
        #[cfg(any(test, feature = "test-support"))]
        if self.isolated_bin_dir.is_some() {
            return None;
        }
        std::env::var("AGY_HOME").ok()
    }

    fn resolve_agy_env_for(
        &self,
        provider: SupportedProvider,
        data_dir: &Path,
        home_dir: &Path,
        accounts: &[Value],
    ) -> Option<(String, std::collections::BTreeMap<String, String>)> {
        if provider.descriptor().account_env.profile_dir != ProfileDirEnv::AgyHome {
            return None;
        }
        let matched = select_active_account_for_provider(accounts, provider.id(), None);
        let env_agy_home = self.env_agy_home();
        let resolved = resolve_agy_account_env(
            data_dir,
            home_dir,
            env_agy_home.as_deref(),
            matched.as_ref(),
        );
        Some((resolved.agy_home, resolved.env))
    }

    pub fn isolated_probe_env(
        &self,
        data_dir: &Path,
    ) -> Option<crate::setup_status::SetupProbeEnv> {
        if self.home_override.is_none() && self.path_override.is_none() {
            return None;
        }
        let home = self
            .home_override
            .clone()
            .unwrap_or_else(|| crate::agy_account::resolve_user_home_dir(data_dir));
        let bin_dir = self
            .path_override
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_default();
        Some(crate::setup_status::SetupProbeEnv::for_isolated_path(
            bin_dir,
            home,
            crate::setup_status::DEFAULT_COMMAND_TIMEOUT,
        ))
    }

    /// Registers an async callback invoked whenever live discovery updates a cached provider entry.
    pub fn set_on_updated(&self, notifier: Option<ProvidersUpdatedNotifier>) {
        if let Ok(mut guard) = self.catalog.on_updated.lock() {
            *guard = notifier;
        }
    }

    pub fn set_on_models_discovered(&self, enroller: Option<ModelsDiscoveredEnroller>) {
        if let Ok(mut guard) = self.catalog.on_models_discovered.lock() {
            *guard = enroller;
        }
    }

    pub fn cached_live_model_ids_by_provider(&self) -> Vec<(String, Vec<String>)> {
        let Ok(state) = self.catalog.state.lock() else {
            return Vec::new();
        };
        live_model_ids(state.providers.values().chain(state.accounts.values()))
            .into_iter()
            .map(|(provider, ids)| (provider, ids.into_iter().collect()))
            .collect()
    }

    fn effective_env(&self, data_dir: &Path) -> (PathBuf, Option<String>) {
        let home_dir = self
            .home_override
            .clone()
            .unwrap_or_else(|| resolve_user_home_dir(data_dir));
        let env_path = self
            .path_override
            .clone()
            .or_else(|| std::env::var("PATH").ok());
        (home_dir, env_path)
    }

    fn provider_lock(&self, provider: SupportedProvider) -> &tokio::sync::Mutex<()> {
        &self.provider_locks[provider.ordinal()]
    }

    pub fn remove_account(&self, data_dir: &Path, account_id: &str) {
        self.catalog.update(data_dir, |state| {
            self.catalog.invalidation.fetch_add(1, Ordering::Release);
            self.catalog
                .clear_failed_revalidation(&format!("account:{account_id}"));
            state.accounts.remove(account_id).is_some()
        });
    }

    pub fn bind_account_db(
        &self,
        data_dir: &Path,
        db: &Arc<af_desk_db::DeskDb>,
        accounts: &[Value],
    ) {
        let _ = self.catalog.account_db.set(Arc::downgrade(db));
        let active = active_profiles(accounts);
        self.catalog
            .update(data_dir, |state| self.catalog.prune(state, &active));
    }

    pub fn get_cached(&self, provider: &str) -> Option<CachedProviderModels> {
        self.catalog
            .state
            .lock()
            .ok()
            .and_then(|guard| guard.providers.get(provider).cloned())
    }

    #[cfg(all(feature = "test-support", feature = "synthetic-provider"))]
    pub async fn seed_test_synthetic_account_models(
        &self,
        data_dir: &Path,
        account_id: &str,
        provider: SupportedProvider,
    ) -> Result<(), String> {
        let (home, path) = self.effective_env(data_dir);
        let binary = self
            .resolve_binary(provider, Some(&home), path.as_deref())
            .ok_or_else(|| format!("Provider CLI '{}' is not installed", provider.id()))?;
        let child_env = self
            .subscription_child_env_for(data_dir, &home, path.as_deref(), provider.id(), None)
            .ok_or_else(|| format!("Failed to build discovery env for {}", provider.id()))?;
        let active_home = child_env
            .extra
            .get(provider.descriptor().account_env.profile_dir.env_var_name())
            .cloned();
        let fingerprint = compute_fingerprint(&binary, active_home, provider, &child_env)
            .ok_or_else(|| format!("Failed to stat provider binary {}", binary.display()))?;
        let batch = crate::providers::synthetic::discover_models_for_test(
            provider,
            &DiscoveryContext {
                bin_path: &binary,
                child_env: &child_env,
                extra_env: None,
            },
        )
        .await
        .map_err(|err| err.message().to_owned())?;
        let entry =
            finalize_discovery_batch(provider.id().to_string(), fingerprint, now_iso(), batch);
        self.catalog
            .commit_entries(
                data_dir,
                provider,
                None,
                vec![AccountUpdate {
                    id: account_id.to_owned(),
                    generation: None,
                    entry,
                }],
                false,
            )
            .await;
        Ok(())
    }

    fn is_in_revalidation_cooldown(&self, provider: &str, now_instant: Instant) -> bool {
        self.catalog
            .failed_revalidation_cooldowns
            .lock()
            .ok()
            .and_then(|guard| guard.get(provider).copied())
            .is_some_and(|last| now_instant.saturating_duration_since(last) < FAILED_RETRY_COOLDOWN)
    }

    pub fn revision(&self) -> u64 {
        self.catalog.revision.load(Ordering::Acquire)
    }

    pub fn cli_fingerprint_digest(&self, data_dir: &Path, accounts: &[Value]) -> String {
        self.cli_fingerprint_digest_with_hit(data_dir, accounts).0
    }

    pub fn cli_fingerprint_digest_with_hit(
        &self,
        data_dir: &Path,
        accounts: &[Value],
    ) -> (String, bool) {
        if self.is_live_discovery_disabled() {
            return (
                self.compute_cli_fingerprint_digest(data_dir, accounts),
                false,
            );
        }
        let accounts_key = hash_accounts_key(accounts);
        let settings_fp = file_meta_fingerprint(&data_dir.join("settings.json"));
        let revision = self.revision();
        let now = Instant::now();
        if let Ok(guard) = self.catalog.cli_fingerprint_cache.lock()
            && let Some(hit) = guard.iter().find(|entry| {
                entry.revision == revision
                    && entry.settings_fp == settings_fp
                    && entry.accounts_key == accounts_key
                    && entry.data_dir == data_dir
                    && now < entry.expires_at
            })
        {
            return (hit.digest.clone(), true);
        }
        let digest = self.compute_cli_fingerprint_digest(data_dir, accounts);
        if self.revision() == revision
            && let Ok(mut guard) = self.catalog.cli_fingerprint_cache.lock()
        {
            guard.retain(|entry| {
                now < entry.expires_at
                    && !(entry.data_dir == data_dir && entry.accounts_key == accounts_key)
            });
            guard.push(CachedCliFingerprint {
                data_dir: data_dir.to_path_buf(),
                accounts_key,
                settings_fp,
                revision,
                expires_at: now + CLI_FINGERPRINT_CACHE_TTL,
                digest: digest.clone(),
            });
            if guard.len() > CLI_FINGERPRINT_CACHE_MAX_ENTRIES {
                let overflow = guard.len() - CLI_FINGERPRINT_CACHE_MAX_ENTRIES;
                guard.drain(0..overflow);
            }
        }
        (digest, false)
    }

    fn compute_cli_fingerprint_digest(&self, data_dir: &Path, accounts: &[Value]) -> String {
        use sha2::{Digest, Sha256};

        let disabled = read_disabled_providers(data_dir);
        let (home_dir, env_path) = self.effective_env(data_dir);
        let mut hasher = Sha256::new();
        for provider in SupportedProvider::ALL {
            let id = provider.id();
            hasher.update(id.as_bytes());
            hasher.update([0]);
            let is_disabled = is_provider_disabled(id, &disabled);
            hasher.update([u8::from(is_disabled)]);
            if is_disabled {
                hasher.update([0xff]);
                continue;
            }
            let Some(bin_path) =
                self.resolve_binary(provider, Some(&home_dir), env_path.as_deref())
            else {
                hasher.update([0, 0xff]);
                continue;
            };
            let agy_env = self.resolve_agy_env_for(provider, data_dir, &home_dir, accounts);
            let active_agy_home = agy_env.map(|(home, _)| home);
            match compute_fingerprint(
                &bin_path,
                active_agy_home,
                provider,
                &self.child_discovery_env(&home_dir, env_path.as_deref()),
            ) {
                Some(fp) => {
                    hasher.update([1]);
                    hasher.update(fp.binary_path.as_bytes());
                    hasher.update([0]);
                    hasher.update(fp.file_size_bytes.to_le_bytes());
                    hasher.update(fp.mtime_unix_secs.to_le_bytes());
                    hasher.update(fp.env_scope_hash.as_deref().unwrap_or_default().as_bytes());
                    if let Some(home) = fp.active_agy_home.as_deref() {
                        hasher.update([1]);
                        hasher.update(home.as_bytes());
                    } else {
                        hasher.update([0]);
                    }
                }
                None => hasher.update([2]),
            }
            hasher.update([0xff]);
        }
        format!("{:x}", hasher.finalize())
    }

    /// Warms up installed and enabled background live discovery providers without blocking snapshot reads.
    pub async fn warmup(&self, data_dir: &Path, accounts: &[Value]) {
        self.refresh_stale_providers(data_dir, accounts).await;
    }

    pub async fn refresh_all_providers(&self, data_dir: &Path, accounts: &[Value]) {
        let disabled = read_disabled_providers(data_dir);
        let futures = SupportedProvider::ALL
            .into_iter()
            .filter(|p| !is_provider_disabled(p.id(), &disabled))
            .map(|provider| self.refresh_provider(data_dir, provider.id(), accounts));
        let _ = join_all(futures).await;
    }

    /// Revalidates installed and enabled periodic-refresh providers whose cache entry is missing, mismatched, or stale.
    pub async fn refresh_stale_providers(&self, data_dir: &Path, accounts: &[Value]) {
        let futures = SupportedProvider::ALL
            .into_iter()
            .filter(|p| p.descriptor().models.refresh == ModelRefreshPolicy::BackgroundStale)
            .map(|provider| self.refresh_stale_single(data_dir, provider, accounts));
        let _ = join_all(futures).await;
    }

    async fn refresh_stale_single(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        accounts: &[Value],
    ) {
        let provider_id = provider.id();
        let disabled = read_disabled_providers(data_dir);
        if is_provider_disabled(provider_id, &disabled) {
            return;
        }
        let _guard = self.provider_lock(provider).lock().await;
        let (home_dir, env_path) = self.effective_env(data_dir);
        let Some(bin_path) = self.resolve_binary(provider, Some(&home_dir), env_path.as_deref())
        else {
            return;
        };
        let agy_env = self.resolve_agy_env_for(provider, data_dir, &home_dir, accounts);
        let active_agy_home = agy_env.as_ref().map(|(home, _)| home.clone());
        let child_env = self.child_discovery_env(&home_dir, env_path.as_deref());
        let Some(fingerprint) =
            compute_fingerprint(&bin_path, active_agy_home, provider, &child_env)
        else {
            return;
        };
        let existing = self.get_cached(provider_id);
        if let Some(ref cached) = existing
            && cached.fingerprint == fingerprint
            && !is_entry_stale(
                cached,
                chrono::Utc::now(),
                MODEL_CACHE_TTL,
                FAILED_RETRY_COOLDOWN,
            )
        {
            return;
        }
        let extra_env = agy_env.map(|(_, env)| env);
        let entry = run_discovery_and_build_entry(
            provider,
            &bin_path,
            fingerprint,
            &child_env,
            extra_env.as_ref(),
        )
        .await;
        if entry.status != "live" {
            if entry.failure_kind != Some(DiscoveryFailureKind::AuthRequired)
                && let Some(prev) = existing
                && prev.status == "live"
                && prev.fingerprint == entry.fingerprint
                && !prev.models.is_empty()
            {
                self.catalog.record_failed_revalidation(provider_id);
                return;
            }
        } else {
            self.catalog.clear_failed_revalidation(provider_id);
        }
        self.catalog
            .commit_entries(
                data_dir,
                provider,
                Some((entry, "discovery")),
                Vec::new(),
                false,
            )
            .await;
    }

    /// Spawns deduplicated non-blocking background refreshes for any installed periodic-refresh provider whose cache is missing or stale.
    pub fn trigger_background_refresh_if_needed(
        self: &Arc<Self>,
        data_dir: &Path,
        accounts: &[Value],
    ) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let disabled = read_disabled_providers(data_dir);
        let (home_dir, env_path) = self.effective_env(data_dir);
        let now_utc = chrono::Utc::now();
        let now_instant = Instant::now();

        for provider in SupportedProvider::ALL
            .into_iter()
            .filter(|p| p.descriptor().models.refresh == ModelRefreshPolicy::BackgroundStale)
        {
            let provider_id = provider.id();
            if is_provider_disabled(provider_id, &disabled) {
                continue;
            }
            if self.is_in_revalidation_cooldown(provider_id, now_instant) {
                continue;
            }
            let Some(bin_path) =
                self.resolve_binary(provider, Some(&home_dir), env_path.as_deref())
            else {
                continue;
            };
            let agy_env = self.resolve_agy_env_for(provider, data_dir, &home_dir, accounts);
            let active_agy_home = agy_env.map(|(home, _)| home);
            let Some(fingerprint) = compute_fingerprint(
                &bin_path,
                active_agy_home,
                provider,
                &self.child_discovery_env(&home_dir, env_path.as_deref()),
            ) else {
                continue;
            };
            let needs_refresh = match self.get_cached(provider_id) {
                Some(cached) => {
                    cached.fingerprint != fingerprint
                        || is_entry_stale(&cached, now_utc, MODEL_CACHE_TTL, FAILED_RETRY_COOLDOWN)
                }
                None => true,
            };
            if !needs_refresh {
                continue;
            }
            let acquired = self
                .in_flight
                .lock()
                .map(|mut set| set.insert(provider_id.to_string()))
                .unwrap_or(false);
            if !acquired {
                continue;
            }
            let cache = Arc::clone(self);
            let guard = InFlightGuard {
                in_flight: Arc::clone(&self.in_flight),
                provider: provider_id.to_string(),
            };
            let dir = data_dir.to_path_buf();
            let accs = accounts.to_vec();
            handle.spawn(async move {
                let _guard = guard;
                cache.refresh_stale_single(&dir, provider, &accs).await;
            });
        }
    }

    /// Runs live zero-turn discovery for `provider_id`, updates the cache, and returns the refresh result.
    pub async fn refresh_provider(
        &self,
        data_dir: &Path,
        provider_id: &str,
        accounts: &[Value],
    ) -> RefreshProviderModelsResult {
        let Ok(provider) = SupportedProvider::from_id(provider_id) else {
            return RefreshProviderModelsResult {
                id: provider_id.trim().to_ascii_lowercase(),
                models: Vec::new(),
                status: "failed".to_string(),
                error: Some(DiscoveryFailure::Unavailable.message().to_owned()),
                fetched_at: Some(now_iso()),
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: Some(DiscoveryFailureKind::Unavailable),
            };
        };
        let norm = provider.id();
        let _guard = self.provider_lock(provider).lock().await;
        let (home_dir, env_path) = self.effective_env(data_dir);
        let Some(bin_path) = self.resolve_binary(provider, Some(&home_dir), env_path.as_deref())
        else {
            let fetched_at = now_iso();
            return RefreshProviderModelsResult {
                id: norm.to_string(),
                models: Vec::new(),
                status: "failed".to_string(),
                error: Some(DiscoveryFailure::CliMissing.message().to_owned()),
                fetched_at: Some(fetched_at),
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: Some(DiscoveryFailureKind::Unavailable),
            };
        };
        let agy_env = self.resolve_agy_env_for(provider, data_dir, &home_dir, accounts);
        let active_agy_home = agy_env.as_ref().map(|(home, _)| home.clone());
        let child_env = self.child_discovery_env(&home_dir, env_path.as_deref());
        let Some(fingerprint) =
            compute_fingerprint(&bin_path, active_agy_home, provider, &child_env)
        else {
            let fetched_at = now_iso();
            return RefreshProviderModelsResult {
                id: norm.to_string(),
                models: Vec::new(),
                status: "failed".to_string(),
                error: Some(DiscoveryFailure::CliMissing.message().to_owned()),
                fetched_at: Some(fetched_at),
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: Some(DiscoveryFailureKind::Unavailable),
            };
        };
        let extra_env = agy_env.map(|(_, env)| env);
        let entry = run_discovery_and_build_entry(
            provider,
            &bin_path,
            fingerprint,
            &child_env,
            extra_env.as_ref(),
        )
        .await;
        let manual = provider.descriptor().models.refresh == ModelRefreshPolicy::ManualOnly;
        let profiles = if manual {
            self.refresh_manual_profiles(data_dir, provider, accounts, &entry)
                .await
        } else {
            Vec::new()
        };
        self.catalog.clear_failed_revalidation(norm);
        let result = RefreshProviderModelsResult {
            id: norm.to_string(),
            models: with_model_traits(provider, entry.models.clone()),
            status: entry.status.clone(),
            error: entry.error.clone(),
            fetched_at: entry.fetched_at.clone(),
            omitted_model_count: entry.omitted_model_count,
            omitted_model_reasons: entry.omitted_model_reasons.clone(),
            failure_kind: entry.failure_kind,
        };
        self.catalog
            .commit_entries(
                data_dir,
                provider,
                Some((entry, "refresh")),
                profiles,
                manual,
            )
            .await;
        result
    }

    pub async fn subscription_models(
        &self,
        data_dir: &Path,
        accounts: &[Value],
        requested_id: Option<&str>,
    ) -> Vec<SubscriptionModel> {
        self.subscription_models_with_revalidation(
            data_dir,
            accounts,
            requested_id,
            requested_id.is_some(),
            false,
        )
        .await
    }

    pub async fn subscription_models_force_refresh(
        &self,
        data_dir: &Path,
        accounts: &[Value],
        requested_id: Option<&str>,
    ) -> Vec<SubscriptionModel> {
        self.subscription_models_with_revalidation(data_dir, accounts, requested_id, true, true)
            .await
    }

    pub async fn subscription_models_cached(
        &self,
        data_dir: &Path,
        accounts: &[Value],
        requested_id: Option<&str>,
    ) -> Vec<SubscriptionModel> {
        self.subscription_models_with_revalidation(data_dir, accounts, requested_id, false, false)
            .await
    }

    async fn subscription_models_with_revalidation(
        &self,
        data_dir: &Path,
        accounts: &[Value],
        requested_id: Option<&str>,
        revalidate: bool,
        force_manual: bool,
    ) -> Vec<SubscriptionModel> {
        let disabled = read_disabled_providers(data_dir);
        let mut profiles = Vec::new();
        for provider in SupportedProvider::ALL {
            let provider_id = provider.id();
            if is_provider_disabled(provider_id, &disabled) {
                continue;
            }
            profiles.extend(
                subscription_profiles(provider, accounts)
                    .into_iter()
                    .map(|(id, account)| (provider, id, account)),
            );
        }
        let requests = profiles
            .into_iter()
            .filter(|(_, id, _)| requested_id.is_none_or(|requested| id == requested))
            .map(|(provider, id, account)| async move {
                let revalidate = revalidate
                    && (force_manual
                        || provider.descriptor().models.refresh != ModelRefreshPolicy::ManualOnly);
                self.account_model_options(data_dir, account, &id, provider, revalidate)
                    .await
            });
        join_all(requests).await.into_iter().flatten().collect()
    }

    pub fn has_verified_host_provider(&self, provider: SupportedProvider) -> bool {
        let key = format!("host:{}", provider.id());
        self.catalog.state.lock().is_ok_and(|state| {
            state
                .providers
                .get(provider.id())
                .into_iter()
                .chain(state.accounts.get(&key))
                .max_by_key(|entry| {
                    entry
                        .fetched_at
                        .as_deref()
                        .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
                })
                .is_some_and(|e| is_live_provider_entry(e, provider))
        })
    }

    pub fn has_verified_host_quota_provider(&self, provider: SupportedProvider) -> bool {
        if provider.descriptor().quota_refresh != QuotaRefreshPolicy::AutomaticProbe {
            return false;
        }
        self.has_verified_host_provider(provider)
    }

    pub fn trigger_host_quota_probe_if_needed(
        self: &Arc<Self>,
        db: &Arc<af_desk_db::DeskDb>,
        data_dir: &Path,
        limits: &af_desk_db::RateLimitsResponse,
        accounts: &[af_desk_db::read::UsageAccount],
        host_providers: &[SupportedProvider],
    ) {
        if self.is_live_discovery_disabled() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let disabled = read_disabled_providers(data_dir);
        let now_utc = chrono::Utc::now();
        let now_instant = Instant::now();
        for provider in SupportedProvider::ALL
            .into_iter()
            .filter(|p| p.descriptor().quota_refresh == QuotaRefreshPolicy::AutomaticProbe)
        {
            let provider_id = provider.id();
            if is_provider_disabled(provider_id, &disabled) || !host_providers.contains(&provider) {
                continue;
            }
            let account_id = format!("default:{provider_id}");
            if accounts.iter().any(|a| {
                a.id == account_id
                    || (a.active
                        && matches!(a.auth_mode.as_str(), "subscription_cli" | "local_none")
                        && SupportedProvider::from_id(&a.provider).ok() == Some(provider))
            }) {
                continue;
            }
            if has_fresh_host_quota_window(limits, provider_id, &account_id, now_utc) {
                continue;
            }
            let in_cooldown = self
                .quota_probe_backoff
                .lock()
                .ok()
                .and_then(|map| map.get(provider_id).copied())
                .is_some_and(|(last, failures)| {
                    let mult = 1u32 << failures.min(HOST_QUOTA_MAX_BACKOFF_SHIFT);
                    let window = HOST_QUOTA_PROBE_COOLDOWN.saturating_mul(mult);
                    now_instant.saturating_duration_since(last) < window
                });
            if in_cooldown {
                continue;
            }
            let acquired = self
                .quota_probe_in_flight
                .lock()
                .map(|mut set| set.insert(provider_id.to_owned()))
                .unwrap_or(false);
            if !acquired {
                continue;
            }
            if let Ok(mut map) = self.quota_probe_backoff.lock() {
                let prev_failures = map.get(provider_id).map_or(0, |(_, f)| *f);
                map.insert(provider_id.to_owned(), (now_instant, prev_failures));
            }
            let cache = Arc::clone(self);
            let db = Arc::clone(db);
            let dir = data_dir.to_path_buf();
            let scope = af_desk_db::RateLimitWriteScope {
                provider: provider_id.to_owned(),
                account_id: account_id.clone(),
                auth_generation: 0,
            };
            handle.spawn(async move {
                let _guard = QuotaProbeInFlightGuard {
                    cache: Arc::clone(&cache),
                    provider: provider_id.to_owned(),
                };
                let started = now_iso();
                let key = account_id.clone();
                let Ok(generation) = crate::http_primitives::run_db(&db, move |d| {
                    d.begin_quota_probe(provider_id, &key)
                })
                .await
                else {
                    return;
                };
                let observed = cache.probe_account_quota(provider, &dir, None).await;
                let windows: Vec<_> = observed
                    .unwrap_or_default()
                    .into_iter()
                    .map(|w| af_desk_db::RecordRateLimitWindowInput {
                        account_id: account_id.clone(),
                        provider: provider_id.to_owned(),
                        window_id: w.window_id,
                        status: w.status,
                        used_percent: w.used_percent,
                        resets_at: w.resets_at,
                        window_minutes: w.window_minutes,
                        observed_at: Some(started.clone()),
                        session_id: None,
                    })
                    .collect();
                if windows.is_empty() {
                    if let Ok(mut map) = cache.quota_probe_backoff.lock() {
                        let prev = map.get(provider_id).map_or(0, |(_, f)| *f);
                        map.insert(
                            provider_id.to_owned(),
                            (Instant::now(), prev.saturating_add(1)),
                        );
                    }
                    return;
                }
                if let Ok(mut map) = cache.quota_probe_backoff.lock() {
                    map.insert(provider_id.to_owned(), (Instant::now(), 0));
                }
                let _ = crate::http_primitives::run_db(&db, move |d| {
                    d.apply_quota_probe_scoped(provider.id(), &scope, generation, &started, windows)
                })
                .await;
            });
        }
    }

    pub async fn probe_account_quota(
        &self,
        provider: SupportedProvider,
        data_dir: &Path,
        account: Option<&Value>,
    ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
        if provider.descriptor().quota_refresh != QuotaRefreshPolicy::AutomaticProbe {
            return None;
        }
        let (home, path) = self.effective_env(data_dir);
        #[cfg(any(test, feature = "test-support"))]
        if let Some(bin_dir) = self.isolated_bin_dir.as_deref() {
            return provider
                .probe_quota_isolated(data_dir, &home, bin_dir, account)
                .await;
        }
        provider
            .probe_quota(data_dir, &home, path.as_deref(), account)
            .await
    }

    fn account_discovery(
        &self,
        data_dir: &Path,
        account: Option<&Value>,
        provider: SupportedProvider,
    ) -> Option<AccountDiscovery> {
        let (home, path) = self.effective_env(data_dir);
        let binary = self.resolve_binary(provider, Some(&home), path.as_deref())?;
        let child_env = self.subscription_child_env_for(
            data_dir,
            &home,
            path.as_deref(),
            provider.id(),
            account,
        )?;
        let agy_env = (provider.descriptor().account_env.profile_dir == ProfileDirEnv::AgyHome)
            .then(|| {
                let env_agy_home = self.env_agy_home();
                let resolved =
                    resolve_agy_account_env(data_dir, &home, env_agy_home.as_deref(), account);
                (resolved.agy_home, resolved.env)
            });
        let active_home = agy_env
            .as_ref()
            .map(|(resolved_home, _)| resolved_home.clone())
            .or_else(|| {
                child_env
                    .extra
                    .get(provider.descriptor().account_env.profile_dir.env_var_name())
                    .cloned()
            });
        let fingerprint = compute_fingerprint(&binary, active_home, provider, &child_env)?;
        let extra_env = agy_env.map(|(_, env)| env);
        Some(AccountDiscovery {
            generation: account.and_then(|a| a["authGeneration"].as_i64()),
            binary,
            fingerprint,
            child_env,
            extra_env,
        })
    }

    async fn refresh_manual_profiles(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        accounts: &[Value],
        primary: &CachedProviderModels,
    ) -> Vec<AccountUpdate> {
        let mut refreshed = Vec::new();
        for (id, account) in subscription_profiles(provider, accounts) {
            let Some(scope) = self.account_discovery(data_dir, account, provider) else {
                continue;
            };
            let generation = scope.generation;
            let entry = if scope.fingerprint == primary.fingerprint {
                primary.clone()
            } else {
                scope.discover(provider).await
            };
            refreshed.push(AccountUpdate {
                id,
                generation,
                entry,
            });
        }
        refreshed
    }

    fn cached_account(
        &self,
        id: &str,
        provider: SupportedProvider,
        fingerprint: &BinaryFingerprint,
    ) -> Option<CachedProviderModels> {
        let state = self.catalog.state.lock().ok()?;
        state
            .accounts
            .get(id)
            .or_else(|| {
                if provider.descriptor().models.refresh == ModelRefreshPolicy::ManualOnly {
                    state
                        .providers
                        .get(provider.id())
                        .filter(|entry| is_live_provider_entry(entry, provider))
                } else {
                    None
                }
            })
            .filter(|entry| entry.provider == provider.id() && &entry.fingerprint == fingerprint)
            .cloned()
    }

    async fn account_model_options(
        &self,
        data_dir: &Path,
        account: Option<&Value>,
        account_id: &str,
        provider: SupportedProvider,
        revalidate: bool,
    ) -> Vec<SubscriptionModel> {
        let provider_id = provider.id();
        let Some(scope) = self.account_discovery(data_dir, account, provider) else {
            return Vec::new();
        };
        let now_utc = chrono::Utc::now();
        let matching_entry = self.cached_account(account_id, provider, &scope.fingerprint);
        let entry = if self.is_live_discovery_disabled()
            || (!revalidate
                && provider.descriptor().models.refresh == ModelRefreshPolicy::ManualOnly)
        {
            let Some(cached) = matching_entry else {
                return Vec::new();
            };
            cached
        } else if !revalidate && let Some(cached) = matching_entry {
            let is_fresh =
                !is_entry_stale(&cached, now_utc, MODEL_CACHE_TTL, FAILED_RETRY_COOLDOWN);
            if !is_fresh {
                self.spawn_account_model_refresh(data_dir, provider, account_id.to_owned(), scope);
            }
            cached
        } else {
            let _guard = self.provider_lock(provider).lock().await;
            if !revalidate
                && let Some(cached) = self.cached_account(account_id, provider, &scope.fingerprint)
            {
                cached
            } else {
                let fingerprint = scope.fingerprint.clone();
                let generation = scope.generation;
                let entry = scope.discover(provider).await;
                self.catalog
                    .commit_entries(
                        data_dir,
                        provider,
                        None,
                        vec![AccountUpdate {
                            id: account_id.to_owned(),
                            generation,
                            entry,
                        }],
                        false,
                    )
                    .await;
                let Some(committed) = self.cached_account(account_id, provider, &fingerprint)
                else {
                    return Vec::new();
                };
                committed
            }
        };
        let account_label = account
            .and_then(|a| a["label"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(provider.descriptor().display_name);
        let mut seen = HashSet::new();
        entry
            .models
            .iter()
            .filter_map(|m| {
                let model = m["resolvedId"].as_str().or_else(|| m["id"].as_str())?;
                if !seen.insert(model) {
                    return None;
                }
                let name = m["label"].as_str().unwrap_or(model);
                let efforts = m
                    .get("efforts")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| non_empty_str(Some(v)).map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let default_effort = non_empty_str(m.get("defaultEffort")).map(ToString::to_string);
                let service_tiers = parse_service_tiers_from_value(m.get("serviceTiers"));
                let alias = m["id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != model)
                    .map(ToOwned::to_owned);
                let is_default = m["isDefault"].as_bool() == Some(true);
                let read_only = crate::providers::read_only_supported(Some(data_dir), provider);
                let supports_boxing = read_only
                    && crate::providers::feature_flags::supports_boxing_visual_decision(
                        provider, model,
                    );
                let supports_horizontal = read_only
                    && crate::providers::feature_flags::supports_horizontal_visual_decision(
                        provider, model,
                    );
                Some(SubscriptionModel {
                    host_default: account.is_none(),
                    model_alias: alias,
                    is_default,
                    account_id: account_id.to_owned(),
                    provider: provider_id.to_owned(),
                    provider_label: provider.descriptor().display_name.to_owned(),
                    model: model.to_owned(),
                    label: format!("{account_label} · {name}"),
                    efforts,
                    default_effort,
                    service_tiers,
                    supports_boxing,
                    supports_horizontal,
                })
            })
            .collect()
    }

    fn spawn_account_model_refresh(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        account_id: String,
        scope: AccountDiscovery,
    ) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let key = format!("account:{account_id}");
        if self.is_in_revalidation_cooldown(&key, Instant::now()) {
            return;
        }
        let acquired = self
            .in_flight
            .lock()
            .map(|mut set| set.insert(key.clone()))
            .unwrap_or(false);
        if !acquired {
            return;
        }
        let guard = InFlightGuard {
            in_flight: Arc::clone(&self.in_flight),
            provider: key.clone(),
        };
        let data_dir = data_dir.to_owned();
        let catalog = Arc::clone(&self.catalog);
        let provider_locks = Arc::clone(&self.provider_locks);
        handle.spawn(async move {
            let _guard = guard;
            let _lock = provider_locks[provider.ordinal()].lock().await;
            let generation = scope.generation;
            let entry = scope.discover(provider).await;
            catalog
                .commit_entries(
                    &data_dir,
                    provider,
                    None,
                    vec![AccountUpdate {
                        id: account_id,
                        generation,
                        entry,
                    }],
                    false,
                )
                .await;
        });
    }

    pub fn cached_resolved_model_id(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        model_id: &str,
    ) -> Option<String> {
        let entry = self.get_cached(provider.id())?;
        if entry.status != "live" {
            return None;
        }
        let (home_dir, env_path) = self.effective_env(data_dir);
        let bin_path = self.resolve_binary(provider, Some(&home_dir), env_path.as_deref())?;
        let agy_env = self.resolve_agy_env_for(provider, data_dir, &home_dir, &[]);
        let active_agy_home = agy_env.map(|(home, _)| home);
        let current_fp = compute_fingerprint(
            &bin_path,
            active_agy_home,
            provider,
            &self.child_discovery_env(&home_dir, env_path.as_deref()),
        )?;
        if entry.fingerprint != current_fp {
            return None;
        }
        entry
            .models
            .iter()
            .find(|m| {
                m["resolvedId"].as_str() == Some(model_id) || m["id"].as_str() == Some(model_id)
            })
            .map(|m| {
                non_empty_str(m.get("resolvedId"))
                    .unwrap_or(model_id)
                    .to_string()
            })
    }

    pub fn cached_model_efforts(
        &self,
        provider: SupportedProvider,
        model_id: Option<&str>,
    ) -> Option<Vec<String>> {
        let entry = self.get_cached(provider.id())?;
        if entry.status != "live" || entry.models.is_empty() {
            return None;
        }
        let target = model_id
            .map(str::trim)
            .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"));
        let matched = match target {
            Some(wanted) => entry.models.iter().find(|m| {
                m["resolvedId"].as_str() == Some(wanted) || m["id"].as_str() == Some(wanted)
            }),
            None => entry
                .models
                .iter()
                .find(|m| m["isDefault"].as_bool() == Some(true))
                .or_else(|| entry.models.first()),
        }?;
        let efforts = matched
            .get("efforts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| non_empty_str(Some(v)).map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Some(efforts)
    }

    pub fn cached_model_service_tiers(
        &self,
        provider: SupportedProvider,
        model_id: Option<&str>,
    ) -> Option<Vec<DiscoveredServiceTier>> {
        let entry = self.get_cached(provider.id())?;
        if entry.status != "live" || entry.models.is_empty() {
            return None;
        }
        let target = model_id
            .map(str::trim)
            .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"));
        let matched = match target {
            Some(wanted) => entry.models.iter().find(|m| {
                m["resolvedId"].as_str() == Some(wanted) || m["id"].as_str() == Some(wanted)
            }),
            None => entry
                .models
                .iter()
                .find(|m| m["isDefault"].as_bool() == Some(true))
                .or_else(|| entry.models.first()),
        }?;
        Some(parse_service_tiers_from_value(matched.get("serviceTiers")))
    }

    /// Builds non-blocking `runner.providers` entries for `GET /api/snapshot` from installed binaries and cached live state.
    ///
    /// Each model carries the context window, family and visual decision support the server knows,
    /// so clients never derive them from a model name.
    pub fn snapshot_providers(&self, data_dir: &Path, accounts: &[Value]) -> Vec<Value> {
        let disabled = read_disabled_providers(data_dir);
        let (home_dir, env_path) = self.effective_env(data_dir);
        let mut out = Vec::new();
        for provider in SupportedProvider::ALL {
            let desc = provider.descriptor();
            let id = desc.id;
            if is_provider_disabled(id, &disabled) {
                continue;
            }
            let Some(bin_path) =
                self.resolve_binary(provider, Some(&home_dir), env_path.as_deref())
            else {
                continue;
            };
            let agy_env = self.resolve_agy_env_for(provider, data_dir, &home_dir, accounts);
            let active_agy_home = agy_env.map(|(home, _)| home);
            let current_fp = compute_fingerprint(
                &bin_path,
                active_agy_home,
                provider,
                &self.child_discovery_env(&home_dir, env_path.as_deref()),
            );
            let cached = self.get_cached(id);
            let entry = cached.filter(|entry| current_fp.as_ref() == Some(&entry.fingerprint));
            let read_only = crate::providers::read_only_supported(Some(data_dir), provider);
            let mut capabilities = runner_provider_capabilities_json(
                desc,
                read_only,
                entry.as_ref().map_or("pending", |e| &e.status),
                entry.as_ref().and_then(|e| e.error.clone()),
                entry.as_ref().and_then(|e| e.fetched_at.clone()),
            );
            let models = if let Some(entry) = entry {
                attach_discovery_omissions(
                    &mut capabilities,
                    entry.omitted_model_count,
                    &entry.omitted_model_reasons,
                    entry.failure_kind,
                );
                with_model_traits(provider, entry.models)
            } else {
                Vec::new()
            };
            out.push(json!({
                "id": id,
                "displayName": desc.display_name,
                "capabilities": capabilities,
                "models": models,
            }));
        }
        out
    }
}

pub(crate) fn attach_discovery_omissions(
    capabilities: &mut Value,
    omitted_count: Option<usize>,
    omitted_reasons: &[OmittedModelReasonSummary],
    failure_kind: Option<DiscoveryFailureKind>,
) {
    let Some(obj) = capabilities.as_object_mut() else {
        return;
    };
    if let Some(count) = omitted_count {
        obj.insert("omittedModelCount".to_string(), json!(count));
    }
    if !omitted_reasons.is_empty()
        && let Ok(encoded) = serde_json::to_value(omitted_reasons)
    {
        obj.insert("omittedModelReasons".to_string(), encoded);
    }
    if let Some(kind) = failure_kind
        && let Ok(encoded) = serde_json::to_value(kind)
    {
        obj.insert("discoveryFailureKind".to_string(), encoded);
    }
}

pub(crate) fn runner_provider_capabilities_json(
    desc: &crate::providers::ProviderDescriptor,
    read_only: bool,
    status: &str,
    error: Option<String>,
    fetched_at: Option<String>,
) -> Value {
    let mut caps = desc.capabilities;
    caps.interactive_question &= crate::providers::question_mcp::available(desc.id);
    runner_provider_capabilities_from_caps(
        &caps,
        desc.models.reasoning_effort,
        read_only,
        status,
        error,
        fetched_at,
    )
}

pub(crate) fn runner_provider_capabilities_from_caps(
    caps: &crate::providers::Capabilities,
    reasoning_effort: bool,
    read_only: bool,
    status: &str,
    error: Option<String>,
    fetched_at: Option<String>,
) -> Value {
    json!({
        "resume": true,
        "steer": false,
        "deliverNow": caps.deliver_now,
        "interrupt": true,
        "approvals": caps.live_tool_approval,
        "userQuestions": caps.interactive_question,
        "subagents": caps.subagents,
        "rollback": false,
        "fork": caps.fork_handoff,
        "images": caps.images,
        "planMode": caps.plan_mode && read_only,
        "compact": true,
        "readOnly": read_only,
        "reasoningEffort": reasoning_effort,
        "oneShot": caps.supports_display_text(read_only),
        "followups": caps.text_only_one_shot,
        "mcp": true,
        "skills": true,
        "vendorHistory": caps.history_hide_enabled(),
        "liveTodoStream": caps.live_todo_stream.is_supported(),
        "liveSubagentStream": caps.live_subagent_stream.is_supported()
            && !crate::mcp_schema_compat::is_class_b_off(),
        "discoveryStatus": status,
        "discoveryError": error,
        "fetchedAt": fetched_at,
    })
}

pub fn resolve_model_orchestration_for_entry(
    provider: SupportedProvider,
    entry: &serde_json::Map<String, Value>,
    fingerprint_matched: bool,
    probe_ok: bool,
) -> OrchestrationCapability {
    let model_id = non_empty_str(entry.get("id"));
    let resolved_model_id = non_empty_str(entry.get("resolvedId"));
    let cli_version = non_empty_str(entry.get("cliVersion"));
    provider.resolve_model_orchestration(&ModelOrchestrationQuery {
        model_id,
        resolved_model_id,
        cli_version,
        fingerprint_matched,
        transport: provider.orchestration_transport(),
        probe_ok,
        observed_signal: ObservedNativeOrchestrationSignal::None,
    })
}

pub fn with_model_traits(provider: SupportedProvider, models: Vec<Value>) -> Vec<Value> {
    let mut models = ensure_model_labels(models);
    for model in &mut models {
        let Some(entry) = model.as_object_mut() else {
            continue;
        };
        let id_name = non_empty_str(entry.get("id")).map(ToString::to_string);
        let resolved_name = non_empty_str(entry.get("resolvedId")).map(ToString::to_string);
        let id_traits = id_name.as_deref().map(af_protocol::providers::model_traits);
        let resolved_traits = resolved_name
            .as_deref()
            .map(af_protocol::providers::model_traits);
        let context_window = id_traits
            .and_then(|t| t.context_window)
            .or_else(|| resolved_traits.and_then(|t| t.context_window));
        let family = resolved_traits
            .and_then(|t| t.family)
            .or_else(|| id_traits.and_then(|t| t.family));
        let visual_decision = resolved_name
            .as_deref()
            .is_some_and(|name| provider.supports_visual_decision(name))
            || id_name
                .as_deref()
                .is_some_and(|name| provider.supports_visual_decision(name));
        entry.remove("contextWindow");
        if let Some(tokens) = context_window {
            entry.insert("contextWindow".to_string(), json!(tokens));
        }
        entry.remove("family");
        if let Some(family) = family {
            entry.insert("family".to_string(), json!(family));
        }
        entry.insert("visualDecision".to_string(), json!(visual_decision));
        if !entry.contains_key("serviceTiers") {
            entry.insert("serviceTiers".to_string(), Value::Array(Vec::new()));
        }
        let orchestration = resolve_model_orchestration_for_entry(provider, entry, true, true);
        if let Ok(orchestration_json) = serde_json::to_value(orchestration) {
            entry.insert("orchestration".to_string(), orchestration_json);
        }
    }
    models
}

fn load_persisted_cache(data_dir: &Path, home_override: Option<&Path>) -> PersistedModelCacheFile {
    let Some(mut parsed) = fs::read(data_dir.join(CACHE_FILE_NAME))
        .ok()
        .and_then(|raw| serde_json::from_slice::<PersistedModelCacheFile>(&raw).ok())
        .filter(|cache| cache.version == CACHE_SCHEMA_VERSION)
    else {
        return PersistedModelCacheFile::default();
    };
    let home = home_override
        .map(Path::to_owned)
        .unwrap_or_else(|| resolve_user_home_dir(data_dir));
    let host_env = build_child_discovery_env(&home, None);
    parsed.providers = parsed
        .providers
        .into_iter()
        .map(|(id, mut entry)| {
            if entry.fingerprint.env_scope_hash.is_none()
                && let Ok(provider) = SupportedProvider::from_id(&id)
            {
                entry.fingerprint.env_scope_hash = Some(env_scope_hash(provider, &host_env));
            }
            (id, normalize_persisted_entry(entry))
        })
        .collect();
    parsed.accounts = parsed
        .accounts
        .into_iter()
        .map(|(id, entry)| (id, normalize_persisted_entry(entry)))
        .collect();
    parsed
}

/// Isolated environment and binary discovery settings passed to `ModelDiscoverer`.
pub struct ChildDiscoveryEnv {
    pub(crate) path: String,
    pub(crate) home: PathBuf,
    pub(crate) user: Option<String>,
    pub(crate) extra: BTreeMap<String, String>,
    pub(crate) remove: Vec<String>,
    pub(crate) subscription_only: bool,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) clear_env: bool,
}

fn build_child_discovery_env(home_dir: &Path, env_path: Option<&str>) -> ChildDiscoveryEnv {
    let enriched_path = build_enriched_path(Some(home_dir), env_path);
    let user = std::env::var("USER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            home_dir
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        });
    ChildDiscoveryEnv {
        path: enriched_path,
        home: home_dir.to_path_buf(),
        user,
        extra: BTreeMap::new(),
        remove: Vec::new(),
        subscription_only: false,
        #[cfg(any(test, feature = "test-support"))]
        clear_env: false,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn isolated_child_discovery_env(home_dir: &Path, bin_dir: &Path) -> ChildDiscoveryEnv {
    let user = home_dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    ChildDiscoveryEnv {
        path: bin_dir.display().to_string(),
        home: home_dir.to_path_buf(),
        user,
        extra: BTreeMap::new(),
        remove: Vec::new(),
        subscription_only: false,
        clear_env: true,
    }
}

struct AccountDiscovery {
    generation: Option<i64>,
    binary: PathBuf,
    fingerprint: BinaryFingerprint,
    child_env: ChildDiscoveryEnv,
    extra_env: Option<BTreeMap<String, String>>,
}

impl AccountDiscovery {
    async fn discover(self, provider: SupportedProvider) -> CachedProviderModels {
        run_discovery_and_build_entry(
            provider,
            &self.binary,
            self.fingerprint,
            &self.child_env,
            self.extra_env.as_ref(),
        )
        .await
    }
}

fn subscription_profiles(
    provider: SupportedProvider,
    accounts: &[Value],
) -> Vec<(String, Option<&Value>)> {
    let provider_id = provider.id();
    let mut profiles = Vec::new();
    let configured: Vec<_> = accounts
        .iter()
        .filter(|account| {
            account["providerKind"]
                .as_str()
                .and_then(|p| SupportedProvider::from_id(p).ok())
                == Some(provider)
        })
        .collect();
    let has_host_subscription = configured.iter().any(|account| {
        account["authMode"] == "subscription_cli" && account["profileIsolation"] == "host_default"
    });
    if !has_host_subscription {
        let id = format!("host:{provider_id}");
        if accounts.iter().all(|a| a["id"] != id) {
            profiles.push((id, None));
        }
    }
    for account in configured {
        if account["authMode"] == "subscription_cli"
            && account["enabled"] == true
            && account["archivedAt"].is_null()
            && let Some(id) = account["id"].as_str()
        {
            profiles.push((id.to_owned(), Some(account)));
        }
    }
    profiles
}

fn with_subscription_env(
    mut env: ChildDiscoveryEnv,
    data: &Path,
    provider: &str,
    account: Option<&Value>,
) -> Option<ChildDiscoveryEnv> {
    let official = SupportedProvider::from_id(provider).ok()?;
    let isolated = account.is_some_and(|a| a["profileIsolation"] == "isolated_dir");
    let profile = account
        .and_then(|a| a["profileDir"].as_str())
        .filter(|_| isolated);
    if isolated && profile.is_none_or(|p| p.trim().is_empty()) {
        return None;
    }
    env.extra = resolve_account_env_for_spec(official.descriptor().account_env, data, profile);
    env.subscription_only = true;
    env.remove = subscription_env_removals(official.id(), isolated);
    Some(env)
}

pub(crate) fn subscription_child_env(
    data: &Path,
    home: &Path,
    path: Option<&str>,
    provider: &str,
    account: Option<&Value>,
) -> Option<ChildDiscoveryEnv> {
    with_subscription_env(
        build_child_discovery_env(home, path),
        data,
        provider,
        account,
    )
}

#[cfg(any(test, feature = "test-support"))]
pub fn isolated_subscription_child_env(
    data: &Path,
    home: &Path,
    bin_dir: &Path,
    provider: &str,
    account: Option<&Value>,
) -> Option<ChildDiscoveryEnv> {
    with_subscription_env(
        isolated_child_discovery_env(home, bin_dir),
        data,
        provider,
        account,
    )
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn resolve_binary_in_dir(
    provider: SupportedProvider,
    bin_dir: &Path,
) -> Option<PathBuf> {
    if bin_dir.as_os_str().is_empty() {
        return None;
    }
    crate::setup_status::probe_executable(
        provider.descriptor().binary_name,
        [bin_dir.to_path_buf()],
        crate::setup_status::ProbeRules::HOST,
    )
    .executable
}

pub(crate) fn subscription_env_removals(provider: &str, isolated: bool) -> Vec<String> {
    SupportedProvider::from_id(provider)
        .map(|official| {
            official
                .descriptor()
                .account_env
                .subscription_removals(isolated)
        })
        .unwrap_or_default()
}

pub(crate) fn apply_child_discovery_env(cmd: &mut Command, env: &ChildDiscoveryEnv) {
    #[cfg(any(test, feature = "test-support"))]
    if env.clear_env {
        cmd.env_clear();
    }
    crate::publish_credential::strip_publish_credential_env(cmd);
    crate::providers::drivers::strip_parent_session_env(cmd);
    cmd.envs(&env.extra);
    crate::git_env::strip_git_env_tokio(cmd);
    for key in &env.remove {
        cmd.env_remove(key);
    }
    cmd.env("PATH", &env.path).env("HOME", &env.home);
    if let Some(ref user) = env.user {
        cmd.env("USER", user);
    }
}

pub(crate) fn resolve_discovery_binary(
    provider: SupportedProvider,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    let env_key = format!(
        "AFDESK_TEST_DISCOVERY_BIN_{}",
        provider.id().to_ascii_uppercase()
    );
    if let Ok(raw) = std::env::var(&env_key) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            return p.is_file().then_some(p);
        }
    }
    probe_installed_provider_binary(provider, home_dir, env_path)
}

fn env_scope_hash(provider: SupportedProvider, child: &ChildDiscoveryEnv) -> String {
    let spec = provider.descriptor().account_env;
    let mut vars = BTreeMap::new();
    #[cfg(any(test, feature = "test-support"))]
    let inherit = !child.clear_env;
    #[cfg(not(any(test, feature = "test-support")))]
    let inherit = true;
    if inherit {
        for (key, value) in std::env::vars_os() {
            if let Ok(key) = key.into_string()
                && spec.is_catalog_env(&key)
            {
                vars.insert(key, value);
            }
        }
    }
    for (key, value) in &child.extra {
        if spec.is_catalog_env(key) {
            vars.insert(key.clone(), value.into());
        }
    }
    for key in &child.remove {
        vars.remove(key);
    }
    let guarded = child.subscription_only
        && spec.subscription_guard != crate::providers::SubscriptionGuard::Off;
    hash_scope(&child.home, guarded, vars)
}

fn hash_scope(home: &Path, guarded: bool, vars: BTreeMap<String, std::ffi::OsString>) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(home.as_os_str().as_encoded_bytes());
    hash.update([0, u8::from(guarded)]);
    for (name, value) in vars {
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(value.as_encoded_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn compute_fingerprint(
    bin_path: &Path,
    active_agy_home: Option<String>,
    provider: SupportedProvider,
    child_env: &ChildDiscoveryEnv,
) -> Option<BinaryFingerprint> {
    let meta = fs::metadata(bin_path).ok()?;
    let mtime_unix_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(BinaryFingerprint {
        binary_path: bin_path.display().to_string(),
        file_size_bytes: meta.len(),
        mtime_unix_secs,
        active_agy_home,
        env_scope_hash: Some(env_scope_hash(provider, child_env)),
    })
}

async fn run_discovery_and_build_entry(
    provider: SupportedProvider,
    bin_path: &Path,
    fingerprint: BinaryFingerprint,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&std::collections::BTreeMap<String, String>>,
) -> CachedProviderModels {
    let fetched_at = now_iso();
    let res = provider
        .discover_models(&DiscoveryContext {
            bin_path,
            child_env,
            extra_env,
        })
        .await;
    let provider_id = provider.id().to_string();
    match res {
        Ok(batch) => finalize_discovery_batch(provider_id, fingerprint, fetched_at, batch),
        Err(failure) => CachedProviderModels {
            provider: provider_id,
            fingerprint,
            status: "failed".to_string(),
            error: Some(failure.message().to_owned()),
            fetched_at: Some(fetched_at),
            models: Vec::new(),
            omitted_model_count: None,
            omitted_model_reasons: Vec::new(),
            failure_kind: Some(failure.kind()),
        },
    }
}

pub(crate) async fn read_stderr_string(stderr: Option<tokio::process::ChildStderr>) -> String {
    let Some(mut pipe) = stderr else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = pipe.read_to_end(&mut buf).await;
    String::from_utf8_lossy(&buf).trim().to_string()
}

pub async fn terminate_child(child: &mut tokio::process::Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}

pub async fn read_json_line_matching<F>(
    lines: &mut tokio::io::Lines<BufReader<ChildStdout>>,
    mut predicate: F,
) -> Result<Value, String>
where
    F: FnMut(&Value) -> bool,
{
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed)
                    && predicate(&val)
                {
                    return Ok(val);
                }
            }
            Ok(None) => return Err("Unexpected EOF before discovery response".to_string()),
            Err(err) => return Err(format!("Failed reading discovery output: {err}")),
        }
    }
}

pub fn non_empty_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn parse_service_tiers_from_value(val: Option<&Value>) -> Vec<DiscoveredServiceTier> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    serde_json::from_value::<DiscoveredServiceTier>(entry.clone()).ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use serde_json::{Value, json};

    use super::{
        BinaryFingerprint, CACHE_FILE_NAME, CACHE_SCHEMA_VERSION, CachedProviderModels,
        FAILED_RETRY_COOLDOWN, MODEL_CACHE_TTL, ModelDiscoveryCache, is_entry_stale,
        parse_agy_models_output, parse_claude_control_models, parse_codex_model_list_page,
    };

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("af-model-discovery-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_exec(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, body).expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    #[test]
    fn parsers_map_claude_codex_and_agy_protocols_accurately() {
        let claude_payload = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": "req_1",
                "response": {
                    "models": [
                        {
                            "value": "default",
                            "resolvedModel": "claude-opus-4-1",
                            "displayName": "Default (recommended)",
                            "description": "Balanced model",
                            "supportedEffortLevels": ["low", "medium", "high", "max"]
                        },
                        {
                            "value": "sonnet",
                            "displayName": "Sonnet 4",
                            "supportedEffortLevels": ["low", "medium", "high"]
                        }
                    ]
                }
            }
        });
        let claude_models = parse_claude_control_models(&claude_payload).expect("claude models");
        assert_eq!(claude_models.len(), 2);
        assert_eq!(claude_models[0]["id"], "default");
        assert_eq!(claude_models[0]["resolvedId"], "claude-opus-4-1");
        assert_eq!(claude_models[0]["label"], "Default (recommended)");
        assert_eq!(claude_models[0]["defaultEffort"], "medium");
        assert_eq!(claude_models[0]["isDefault"], true);
        assert_eq!(claude_models[1]["id"], "sonnet");
        assert!(claude_models[1].get("resolvedId").is_none());
        assert_eq!(claude_models[1]["isDefault"], false);

        let codex_page = json!({
            "data": [
                {
                    "model": "hidden-model",
                    "hidden": true,
                    "displayName": "Hidden"
                },
                {
                    "model": "gpt-5.4",
                    "displayName": "GPT-5.4",
                    "description": "Latest flagship",
                    "supportedReasoningEfforts": [
                        { "reasoningEffort": "low" },
                        { "reasoningEffort": "medium" },
                        { "reasoningEffort": "high" },
                        { "reasoningEffort": "xhigh" }
                    ],
                    "defaultReasoningEffort": "high",
                    "isDefault": true
                }
            ],
            "nextCursor": "page-2"
        });
        let (codex_models, next_cursor) =
            parse_codex_model_list_page(&codex_page).expect("codex models");
        assert_eq!(codex_models.len(), 1);
        assert_eq!(codex_models[0]["id"], "gpt-5.4");
        assert_eq!(codex_models[0]["label"], "GPT-5.4");
        assert_eq!(codex_models[0]["defaultEffort"], "high");
        assert_eq!(codex_models[0]["isDefault"], true);
        assert_eq!(
            codex_models[0]["efforts"],
            json!(["low", "medium", "high", "xhigh"])
        );
        assert_eq!(next_cursor.as_deref(), Some("page-2"));

        let agy_out = "Fetching available models...\n\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)\n";
        let agy_models = parse_agy_models_output(agy_out).expect("agy models");
        assert_eq!(agy_models.len(), 2);
        assert_eq!(agy_models[0]["id"], "gemini-4-neon-high");
        assert_eq!(agy_models[0]["label"], "Gemini 4 Neon (High)");
        assert_eq!(agy_models[0]["isDefault"], true);
        assert_eq!(agy_models[0]["efforts"], json!([]));
        assert_eq!(agy_models[0]["defaultEffort"], Value::Null);
        assert_eq!(agy_models[1]["isDefault"], false);
        assert_eq!(agy_models[1]["efforts"], json!([]));
        assert_eq!(agy_models[1]["defaultEffort"], Value::Null);
    }

    #[test]
    fn is_entry_stale_handles_live_failed_and_invalid_timestamps() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z")
            .expect("now")
            .with_timezone(&chrono::Utc);
        let fp = BinaryFingerprint {
            binary_path: "/usr/local/bin/agy".to_string(),
            file_size_bytes: 128,
            mtime_unix_secs: 1000,
            active_agy_home: None,
            env_scope_hash: None,
        };
        let make = |status: &str, fetched_at: Option<&str>| CachedProviderModels {
            provider: "agy".to_string(),
            fingerprint: fp.clone(),
            status: status.to_string(),
            error: None,
            fetched_at: fetched_at.map(ToString::to_string),
            models: vec![json!({ "id": "gemini-4-neon-high" })],
            omitted_model_count: None,
            omitted_model_reasons: Vec::new(),
            failure_kind: None,
        };

        assert!(!is_entry_stale(
            &make("live", Some("2026-11-29T11:46:00Z")),
            now,
            MODEL_CACHE_TTL,
            FAILED_RETRY_COOLDOWN,
        ));
        assert!(is_entry_stale(
            &make("live", Some("2026-11-29T11:45:00Z")),
            now,
            MODEL_CACHE_TTL,
            FAILED_RETRY_COOLDOWN,
        ));
        assert!(!is_entry_stale(
            &make("failed", Some("2026-11-29T11:59:30Z")),
            now,
            MODEL_CACHE_TTL,
            FAILED_RETRY_COOLDOWN,
        ));
        assert!(is_entry_stale(
            &make("failed", Some("2026-11-29T11:59:00Z")),
            now,
            MODEL_CACHE_TTL,
            FAILED_RETRY_COOLDOWN,
        ));
        assert!(is_entry_stale(
            &make("live", None),
            now,
            MODEL_CACHE_TTL,
            FAILED_RETRY_COOLDOWN,
        ));
        assert!(is_entry_stale(
            &make("live", Some("not-a-timestamp")),
            now,
            MODEL_CACHE_TTL,
            FAILED_RETRY_COOLDOWN,
        ));
    }

    #[tokio::test]
    async fn v1_cache_is_invalidated_and_swr_refreshes_all_providers_preserving_last_known_good() {
        let root = temp_dir("swr-v2");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");

        let claude_state = root.join("claude_state.txt");
        let codex_state = root.join("codex_state.txt");
        let agy_state = root.join("agy_state.txt");
        let agy_count = root.join("agy_count.txt");
        fs::write(&claude_state, "v1").expect("claude state");
        fs::write(&codex_state, "v1").expect("codex state");
        fs::write(&agy_state, "v1").expect("agy state");

        write_exec(
            &bin_dir.join("claude"),
            &format!(
                "#!/bin/sh\nread -r line\nread -r state < '{}'\nif [ \"$state\" = \"fail\" ]; then echo 'transient error' >&2; exit 1; fi\nif [ \"$state\" = \"v2\" ]; then echo '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{{\"models\":[{{\"value\":\"claude-opus-5\",\"displayName\":\"Claude Opus 5\",\"supportedEffortLevels\":[\"low\",\"extreme\"]}}]}}}}}}'; exit 0; fi\necho '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{{\"models\":[{{\"value\":\"claude-opus-4\",\"displayName\":\"Claude Opus 4\",\"supportedEffortLevels\":[\"low\",\"high\"]}}]}}}}}}'\n",
                claude_state.display()
            ),
        );
        write_exec(
            &bin_dir.join("codex"),
            &format!(
                "#!/bin/sh\nread -r state < '{}'\nif [ \"$state\" = \"fail\" ]; then echo 'codex transient' >&2; exit 1; fi\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *\"\\\"initialize\\\"\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"userAgent\":\"codex-mock\"}}}}' ;;\n    *\"\\\"id\\\":2\"*) if [ \"$state\" = \"v2\" ]; then echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"data\":[{{\"model\":\"gpt-6.0\",\"displayName\":\"GPT-6.0\",\"supportedReasoningEfforts\":[{{\"reasoningEffort\":\"extreme\"}}],\"defaultReasoningEffort\":\"extreme\",\"isDefault\":true}}],\"nextCursor\":null}}}}'; else echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"data\":[{{\"model\":\"gpt-5.4\",\"displayName\":\"GPT-5.4\",\"supportedReasoningEfforts\":[{{\"reasoningEffort\":\"high\"}}],\"defaultReasoningEffort\":\"high\",\"isDefault\":true}}],\"nextCursor\":null}}}}'; fi; break ;;\n  esac\ndone\n",
                codex_state.display()
            ),
        );
        write_exec(
            &bin_dir.join("agy"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nread -r state < '{}'\nif [ \"$state\" = \"fail\" ]; then echo 'agy transient' >&2; exit 1; fi\nif [ \"$1\" = \"acp\" ]; then exit 1; fi\nif [ \"$state\" = \"v2\" ]; then printf 'gemini-5-pro-xhigh\\tGemini 5 Pro (XHigh)\\n'; exit 0; fi\nprintf 'gemini-4-neon-high\\tGemini 4 Neon (High)\\n'\n",
                agy_count.display(),
                agy_state.display()
            ),
        );

        let v1_cache = json!({
            "version": 1,
            "providers": {
                "agy": {
                    "provider": "agy",
                    "fingerprint": {
                        "binaryPath": bin_dir.join("agy").display().to_string(),
                        "fileSizeBytes": fs::metadata(bin_dir.join("agy")).expect("meta").len(),
                        "mtimeUnixSecs": 0
                    },
                    "status": "live",
                    "fetchedAt": "2026-11-29T12:00:00Z",
                    "models": [{ "id": "stale-v1", "efforts": ["medium"], "defaultEffort": "medium" }]
                }
            }
        });
        fs::write(
            data_dir.join(CACHE_FILE_NAME),
            serde_json::to_string(&v1_cache).expect("serialize v1"),
        )
        .expect("write v1 cache");

        let cache = Arc::new(ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir.clone()),
            Some(bin_dir.display().to_string()),
        ));
        let before_warmup = cache.snapshot_providers(&data_dir, &[]);
        let agy_before = before_warmup
            .iter()
            .find(|p| p["id"] == "agy")
            .expect("agy before");
        assert_eq!(agy_before["capabilities"]["discoveryStatus"], "pending");
        assert_eq!(agy_before["capabilities"]["reasoningEffort"], true);
        assert_eq!(agy_before["capabilities"]["readOnly"], false);
        let claude_before = before_warmup
            .iter()
            .find(|p| p["id"] == "claude")
            .expect("claude before");
        assert_eq!(claude_before["capabilities"]["readOnly"], true);
        let codex_before = before_warmup
            .iter()
            .find(|p| p["id"] == "codex")
            .expect("codex before");
        assert_eq!(codex_before["capabilities"]["readOnly"], true);

        cache.warmup(&data_dir, &[]).await;
        assert!(!agy_count.exists());
        let manual_agy = cache.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(manual_agy.status, "live");
        let persisted_raw =
            fs::read_to_string(data_dir.join(CACHE_FILE_NAME)).expect("read v2 cache");
        let mut persisted_val: Value = serde_json::from_str(&persisted_raw).expect("parse v2");
        assert_eq!(persisted_val["version"], CACHE_SCHEMA_VERSION);

        let old_ts = (chrono::Utc::now() - chrono::Duration::minutes(20)).to_rfc3339();
        for pid in ["claude", "codex", "agy"] {
            persisted_val["providers"][pid]["fetchedAt"] = Value::String(old_ts.clone());
        }
        fs::write(
            data_dir.join(CACHE_FILE_NAME),
            serde_json::to_string(&persisted_val).expect("serialize aged"),
        )
        .expect("write aged");

        fs::write(&claude_state, "v2").expect("claude v2");
        fs::write(&codex_state, "v2").expect("codex v2");
        fs::write(&agy_state, "v2").expect("agy v2");
        let _ = fs::remove_file(&agy_count);

        let aged_cache = Arc::new(ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir.clone()),
            Some(bin_dir.display().to_string()),
        ));
        let stale_snap = aged_cache.snapshot_providers(&data_dir, &[]);
        assert_eq!(
            stale_snap
                .iter()
                .find(|p| p["id"] == "agy")
                .expect("stale agy")["models"][0]["id"],
            "gemini-4-neon-high"
        );

        for _ in 0..4 {
            aged_cache.trigger_background_refresh_if_needed(&data_dir, &[]);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let snap = aged_cache.snapshot_providers(&data_dir, &[]);
            let claude_updated = snap
                .iter()
                .find(|p| p["id"] == "claude")
                .and_then(|p| p["models"][0]["id"].as_str())
                == Some("claude-opus-5");
            let codex_updated = snap
                .iter()
                .find(|p| p["id"] == "codex")
                .and_then(|p| p["models"][0]["id"].as_str())
                == Some("gpt-6.0");
            if claude_updated && codex_updated {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for SWR background refresh across claude and codex"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!agy_count.exists());
        let manual_agy_v2 = aged_cache.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(manual_agy_v2.status, "live");
        assert_eq!(manual_agy_v2.models[0]["id"], "gemini-5-pro-xhigh");
        let agy_calls: Vec<String> = fs::read_to_string(&agy_count)
            .expect("agy count")
            .lines()
            .map(ToString::to_string)
            .collect();
        if crate::providers::agy_model_discovery::is_class_b_off() {
            assert_eq!(agy_calls, vec!["models"]);
        } else {
            assert_eq!(
                agy_calls,
                vec!["acp --stdio --process-per-session", "models"]
            );
        }

        let refreshed_raw =
            fs::read_to_string(data_dir.join(CACHE_FILE_NAME)).expect("read refreshed");
        let mut refreshed_val: Value = serde_json::from_str(&refreshed_raw).expect("parse");
        for pid in ["claude", "codex", "agy"] {
            refreshed_val["providers"][pid]["fetchedAt"] = Value::String(old_ts.clone());
        }
        fs::write(
            data_dir.join(CACHE_FILE_NAME),
            serde_json::to_string(&refreshed_val).expect("serialize aged 2"),
        )
        .expect("write aged 2");
        fs::write(&claude_state, "fail").expect("claude fail");
        fs::write(&codex_state, "fail").expect("codex fail");
        fs::write(&agy_state, "fail").expect("agy fail");

        let failing_reval_cache = ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir),
            Some(bin_dir.display().to_string()),
        );
        failing_reval_cache
            .refresh_stale_providers(&data_dir, &[])
            .await;
        let preserved_snap = failing_reval_cache.snapshot_providers(&data_dir, &[]);
        for (pid, expected_id) in [
            ("claude", "claude-opus-5"),
            ("codex", "gpt-6.0"),
            ("agy", "gemini-5-pro-xhigh"),
        ] {
            let prov = preserved_snap
                .iter()
                .find(|p| p["id"] == pid)
                .expect("preserved provider");
            assert_eq!(prov["capabilities"]["discoveryStatus"], "live");
            assert_eq!(prov["models"][0]["id"], expected_id);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn live_discovery_persists_fingerprint_cache_and_failures_emit_empty_models() {
        let root = temp_dir("cache-e2e");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");

        write_exec(
            &bin_dir.join("claude"),
            "#!/bin/sh\nread -r line\necho '{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{\"models\":[{\"value\":\"default\",\"resolvedModel\":\"claude-live-1\",\"displayName\":\"Default (recommended)\",\"supportedEffortLevels\":[\"low\",\"medium\",\"high\"]}]}}}'\n",
        );
        write_exec(
            &bin_dir.join("codex"),
            "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *\"\\\"initialize\\\"\"*) echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"userAgent\":\"codex-mock\"}}' ;;\n    *\"\\\"id\\\":2\"*) echo '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"data\":[{\"model\":\"gpt-live-1\",\"displayName\":\"GPT Live 1\",\"supportedReasoningEfforts\":[{\"reasoningEffort\":\"medium\"},{\"reasoningEffort\":\"high\"}],\"defaultReasoningEffort\":\"medium\",\"isDefault\":true}],\"nextCursor\":\"c2\"}}' ;;\n    *\"\\\"id\\\":3\"*) echo '{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"data\":[{\"model\":\"gpt-live-2\",\"displayName\":\"GPT Live 2\",\"supportedReasoningEfforts\":[{\"reasoningEffort\":\"high\"}],\"defaultReasoningEffort\":\"high\",\"isDefault\":false}],\"nextCursor\":null}}' ; break ;;\n  esac\ndone\n",
        );
        write_exec(
            &bin_dir.join("agy"),
            "#!/bin/sh\necho 'Fetching available models...'\nprintf 'agy-live-1\\tAGY Live One\\n'\n",
        );
        write_exec(&bin_dir.join("gemini"), "#!/bin/sh\nexit 0\n");

        let child_env = super::build_child_discovery_env(&home_dir, Some("/usr/bin:/bin"));
        assert!(child_env.path.contains(".local/bin"));
        assert!(child_env.path.contains("/opt/homebrew/bin"));
        assert_eq!(child_env.home, home_dir);
        assert!(child_env.user.is_some());

        let cache = ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir.clone()),
            Some(bin_dir.display().to_string()),
        );
        let pending = cache.snapshot_providers(&data_dir, &[]);
        assert!(!pending.iter().any(|p| p["id"] == "gemini"));
        let claude_pending = pending
            .iter()
            .find(|p| p["id"] == "claude")
            .expect("claude");
        assert_eq!(claude_pending["capabilities"]["discoveryStatus"], "pending");
        assert_eq!(claude_pending["models"], json!([]));

        cache.warmup(&data_dir, &[]).await;
        assert!(data_dir.join(CACHE_FILE_NAME).is_file());

        let reloaded = ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir.clone()),
            Some(bin_dir.display().to_string()),
        );
        let snap = reloaded.snapshot_providers(&data_dir, &[]);
        let claude_live = snap
            .iter()
            .find(|p| p["id"] == "claude")
            .expect("claude live");
        assert_eq!(claude_live["capabilities"]["discoveryStatus"], "live");
        assert_eq!(claude_live["models"][0]["resolvedId"], "claude-live-1");

        let codex_live = snap
            .iter()
            .find(|p| p["id"] == "codex")
            .expect("codex live");
        assert_eq!(codex_live["capabilities"]["discoveryStatus"], "live");
        assert_eq!(codex_live["models"].as_array().expect("models").len(), 2);
        assert_eq!(codex_live["models"][1]["id"], "gpt-live-2");
        assert_eq!(codex_live["models"][1]["family"], "gpt");
        assert_eq!(codex_live["models"][1]["visualDecision"], true);
        assert!(codex_live["models"][1].get("contextWindow").is_none());

        let agy_pending = snap.iter().find(|p| p["id"] == "agy").expect("agy pending");
        assert_eq!(agy_pending["capabilities"]["discoveryStatus"], "pending");

        let manual_agy = reloaded.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(manual_agy.status, "live");
        assert_eq!(manual_agy.models[0]["id"], "agy-live-1");

        write_exec(
            &bin_dir.join("grok"),
            "#!/bin/sh\n[ \"$1\" = models ] && printf 'Available models:\\n* grok-live-2 (default)\\n- grok-live-1\\n'\n",
        );
        let manual_grok = reloaded.refresh_provider(&data_dir, "grok", &[]).await;
        let grok_labels: Vec<&Value> = manual_grok.models.iter().map(|m| &m["label"]).collect();
        assert_eq!(grok_labels, ["grok-live-2", "grok-live-1"]);

        let snap_after_manual = reloaded.snapshot_providers(&data_dir, &[]);
        let agy_live = snap_after_manual
            .iter()
            .find(|p| p["id"] == "agy")
            .expect("agy live");
        assert_eq!(agy_live["capabilities"]["discoveryStatus"], "live");
        assert_eq!(agy_live["models"][0]["id"], "agy-live-1");

        write_exec(
            &bin_dir.join("agy"),
            "#!/bin/sh\necho 'auth error' >&2\nexit 1\n",
        );
        let refreshed = reloaded.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(refreshed.status, "failed");
        assert!(refreshed.models.is_empty());
        assert_eq!(refreshed.error.as_deref(), Some("Authentication required"));

        let snap_after_fail = reloaded.snapshot_providers(&data_dir, &[]);
        let agy_failed = snap_after_fail
            .iter()
            .find(|p| p["id"] == "agy")
            .expect("agy failed");
        assert_eq!(agy_failed["capabilities"]["discoveryStatus"], "failed");
        assert_eq!(agy_failed["models"], json!([]));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn background_stale_refresh_excludes_agy_while_on_demand_refresh_keeps_agy() {
        assert_eq!(
            crate::providers::SupportedProvider::Claude
                .descriptor()
                .models
                .refresh,
            crate::providers::ModelRefreshPolicy::BackgroundStale
        );
        assert_eq!(
            crate::providers::SupportedProvider::Codex
                .descriptor()
                .models
                .refresh,
            crate::providers::ModelRefreshPolicy::BackgroundStale
        );
        assert_eq!(
            crate::providers::SupportedProvider::Agy
                .descriptor()
                .models
                .refresh,
            crate::providers::ModelRefreshPolicy::ManualOnly
        );

        let root = temp_dir("stale-excludes-agy");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");

        let claude_log = root.join("claude.count");
        let codex_log = root.join("codex.count");
        let agy_log = root.join("agy.count");
        let grok_log = root.join("grok.count");
        write_exec(
            &bin_dir.join("grok"),
            &format!("#!/bin/sh\necho 1 >> '{}'\nexit 1\n", grok_log.display()),
        );

        write_exec(
            &bin_dir.join("claude"),
            &format!(
                "#!/bin/sh\necho 1 >> '{}'\nread -r line\necho '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{{\"models\":[{{\"value\":\"default\",\"resolvedModel\":\"claude-live-1\",\"displayName\":\"Claude Live 1\",\"supportedEffortLevels\":[\"medium\"]}}]}}}}}}'\n",
                claude_log.display()
            ),
        );
        write_exec(
            &bin_dir.join("codex"),
            &format!(
                "#!/bin/sh\necho 1 >> '{}'\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *\"\\\"initialize\\\"\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"userAgent\":\"codex-mock\"}}}}' ;;\n    *\"\\\"id\\\":2\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"data\":[{{\"model\":\"gpt-live-1\",\"displayName\":\"GPT Live 1\",\"supportedReasoningEfforts\":[{{\"reasoningEffort\":\"medium\"}}],\"defaultReasoningEffort\":\"medium\",\"isDefault\":true}}],\"nextCursor\":null}}}}' ; break ;;\n  esac\ndone\n",
                codex_log.display()
            ),
        );
        write_exec(
            &bin_dir.join("agy"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nif [ \"$1\" = \"acp\" ]; then exit 1; fi\nprintf 'agy-live-1\\tAGY Live One\\n'\n",
                agy_log.display()
            ),
        );

        let cache = Arc::new(ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir.clone()),
            Some(bin_dir.display().to_string()),
        ));
        cache.warmup(&data_dir, &[]).await;
        let _ = cache
            .subscription_models(&data_dir, &[], Some("host:grok"))
            .await;
        assert_eq!(
            fs::read_to_string(&claude_log)
                .expect("claude log")
                .lines()
                .count(),
            1
        );
        assert_eq!(
            fs::read_to_string(&codex_log)
                .expect("codex log")
                .lines()
                .count(),
            1
        );
        assert!(!agy_log.exists());
        assert!(!grok_log.exists());

        cache.refresh_stale_providers(&data_dir, &[]).await;
        assert!(!agy_log.exists());
        assert!(!grok_log.exists());

        let old_ts = (chrono::Utc::now() - chrono::Duration::minutes(20)).to_rfc3339();
        let mut persisted_val: Value = serde_json::from_str(
            &fs::read_to_string(data_dir.join(CACHE_FILE_NAME)).expect("read cache"),
        )
        .expect("parse cache");
        for pid in ["claude", "codex"] {
            persisted_val["providers"][pid]["fetchedAt"] = Value::String(old_ts.clone());
        }
        fs::write(
            data_dir.join(CACHE_FILE_NAME),
            serde_json::to_string(&persisted_val).expect("serialize stale cache"),
        )
        .expect("write stale cache");

        let stale_cache = Arc::new(ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir),
            Some(bin_dir.display().to_string()),
        ));
        stale_cache.trigger_background_refresh_if_needed(&data_dir, &[]);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let claude_runs = fs::read_to_string(&claude_log)
                .map(|s| s.lines().count())
                .unwrap_or(0);
            let codex_runs = fs::read_to_string(&codex_log)
                .map(|s| s.lines().count())
                .unwrap_or(0);
            if claude_runs >= 2 && codex_runs >= 2 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for trigger_background_refresh_if_needed"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!agy_log.exists());
        assert!(!grok_log.exists());

        let snap_after_bg = stale_cache.snapshot_providers(&data_dir, &[]);
        let agy_pending = snap_after_bg
            .iter()
            .find(|p| p["id"] == "agy")
            .expect("agy entry");
        assert_eq!(agy_pending["capabilities"]["discoveryStatus"], "pending");

        let on_demand = stale_cache.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(on_demand.status, "live");
        assert_eq!(on_demand.models.len(), 1);
        assert_eq!(on_demand.models[0]["id"], "agy-live-1");
        let agy_calls: Vec<String> = fs::read_to_string(&agy_log)
            .expect("agy log")
            .lines()
            .map(ToString::to_string)
            .collect();
        if crate::providers::agy_model_discovery::is_class_b_off() {
            assert_eq!(agy_calls, vec!["models"]);
        } else {
            assert_eq!(
                agy_calls,
                vec!["acp --stdio --process-per-session", "models"]
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn subscription_models_include_claude_codex_and_agy_with_efforts() {
        let root = temp_dir("sub-models-all-providers");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");

        write_exec(
            &bin_dir.join("claude"),
            "#!/bin/sh\nif [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then echo '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"subscriptionType\":\"max\"}'; exit 0; fi\nread -r line\necho '{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{\"models\":[{\"value\":\"default\",\"resolvedModel\":\"claude-opus-4-1\",\"displayName\":\"Claude Opus 4.1\",\"supportedEffortLevels\":[\"low\",\"medium\",\"high\",\"max\"]}]}}}'\n",
        );
        write_exec(
            &bin_dir.join("codex"),
            "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *\"\\\"initialize\\\"\"*) echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"userAgent\":\"codex-mock\"}}' ;;\n    *account/read*) echo '{\"jsonrpc\":\"2.0\",\"id\":42,\"result\":{\"account\":{\"type\":\"chatgpt\",\"planType\":\"plus\"}}}' ;;\n    *\"\\\"id\\\":2\"*) echo '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"data\":[{\"model\":\"gpt-5.4\",\"displayName\":\"GPT-5.4\",\"supportedReasoningEfforts\":[{\"reasoningEffort\":\"low\"},{\"reasoningEffort\":\"medium\"},{\"reasoningEffort\":\"high\"},{\"reasoningEffort\":\"xhigh\"}],\"defaultReasoningEffort\":\"high\",\"isDefault\":true}],\"nextCursor\":null}}' ; break ;;\n  esac\ndone\n",
        );
        write_exec(
            &bin_dir.join("agy"),
            "#!/bin/sh\nprintf 'gemini-4-neon-high\\tGemini 4 Neon (High)\\ngemini-4-neon\\tGemini 4 Neon\\n'\n",
        );

        let cache =
            ModelDiscoveryCache::new_with_isolated_live_enabled(&data_dir, home_dir, &bin_dir);
        let models = cache
            .subscription_models_force_refresh(&data_dir, &[], None)
            .await;
        let claude = models
            .iter()
            .find(|m| m.provider == "claude" && m.model == "claude-opus-4-1")
            .expect("claude model");
        assert_eq!(claude.account_id, "host:claude");
        assert_eq!(claude.provider_label, "Claude");
        assert_eq!(claude.efforts, vec!["low", "medium", "high", "max"]);
        assert_eq!(claude.default_effort.as_deref(), Some("medium"));
        assert!(!claude.supports_boxing);
        assert!(claude.supports_horizontal);

        let codex = models
            .iter()
            .find(|m| m.provider == "codex" && m.model == "gpt-5.4")
            .expect("codex model");
        assert_eq!(codex.account_id, "host:codex");
        assert_eq!(codex.provider_label, "Codex");
        assert_eq!(codex.efforts, vec!["low", "medium", "high", "xhigh"]);
        assert_eq!(codex.default_effort.as_deref(), Some("high"));
        assert!(!codex.supports_boxing);
        assert!(codex.supports_horizontal);

        let agy = models
            .iter()
            .find(|m| m.provider == "agy" && m.model == "gemini-4-neon-high")
            .expect("agy model");
        assert_eq!(agy.account_id, "host:agy");
        assert_eq!(agy.provider_label, "Antigravity");
        assert!(agy.efforts.is_empty());
        assert!(agy.default_effort.is_none());
        let agy_read_only = crate::providers::read_only_supported(
            Some(&data_dir),
            crate::providers::SupportedProvider::Agy,
        );
        let expected_acp_horizontal = agy_read_only
            && !crate::providers::feature_flags::is_acp_visual_text_validation_disabled();
        assert!(!agy.supports_boxing);
        assert_eq!(agy.supports_horizontal, expected_acp_horizontal);

        let agy_neon = models
            .iter()
            .find(|m| m.provider == "agy" && m.model == "gemini-4-neon")
            .expect("agy neon model");
        assert_eq!(agy_neon.supports_boxing, agy_read_only);
        assert_eq!(agy_neon.supports_horizontal, expected_acp_horizontal);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cached_resolved_model_id_requires_matching_cli_fingerprint() {
        let root = temp_dir("cached-resolved-model-fp");
        let home = root.join("home");
        let bin_dir = root.join("bin");
        let data_dir = root.join("data");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        let claude_bin = bin_dir.join("claude");
        write_exec(&claude_bin, "#!/bin/sh\necho ok\n");
        let fp = super::compute_fingerprint(
            &claude_bin,
            None,
            super::SupportedProvider::Claude,
            &super::build_child_discovery_env(&home, None),
        )
        .expect("fingerprint");

        let cache_file = super::PersistedModelCacheFile {
            accounts: Default::default(),
            version: 2,
            providers: std::collections::HashMap::from([(
                "claude".to_string(),
                CachedProviderModels {
                    provider: "claude".to_string(),
                    fingerprint: fp,
                    status: "live".to_string(),
                    error: None,
                    fetched_at: Some(chrono::Utc::now().to_rfc3339()),
                    models: vec![
                        json!({ "id": "opus", "resolvedId": "claude-opus-4-6" }),
                        json!({ "id": "claude-sonnet-4-6" }),
                    ],
                    omitted_model_count: None,
                    omitted_model_reasons: Vec::new(),
                    failure_kind: None,
                },
            )]),
        };
        fs::write(
            data_dir.join("provider-models-cache.json"),
            serde_json::to_vec(&cache_file).unwrap(),
        )
        .unwrap();

        let cache = ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home),
            Some(bin_dir.display().to_string()),
        );

        assert_eq!(
            cache.cached_resolved_model_id(
                &data_dir,
                crate::providers::SupportedProvider::Claude,
                "opus"
            ),
            Some("claude-opus-4-6".to_string())
        );

        for (requested, expected) in [
            ("claude-opus-4-6", Some("claude-opus-4-6")),
            ("claude-sonnet-4-6", Some("claude-sonnet-4-6")),
            ("claude-unknown-9", None),
        ] {
            assert_eq!(
                cache
                    .cached_resolved_model_id(
                        &data_dir,
                        crate::providers::SupportedProvider::Claude,
                        requested
                    )
                    .as_deref(),
                expected,
                "{requested}"
            );
        }

        fs::write(&claude_bin, "#!/bin/sh\necho changed-binary-length\n").unwrap();
        assert_eq!(
            cache.cached_resolved_model_id(
                &data_dir,
                crate::providers::SupportedProvider::Claude,
                "opus"
            ),
            None
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn model_traits_are_sent_when_known_and_omitted_when_unknown_for_every_provider() {
        use crate::providers::SupportedProvider;

        for provider in SupportedProvider::ALL {
            let models = super::with_model_traits(
                provider,
                vec![
                    json!({ "id": "alias", "resolvedId": "claude-opus-4-6" }),
                    json!({ "id": "gemini-4-neon", "contextWindow": 7 }),
                    json!({ "id": "never-seen", "contextWindow": null }),
                    json!({ "id": "named", "displayName": "Named" }),
                    json!({ "id": "labelled", "label": "Labelled", "displayName": "Other" }),
                ],
            );
            let labels: Vec<&str> = models
                .iter()
                .map(|model| model["label"].as_str().expect("label"))
                .collect();
            assert_eq!(
                labels,
                ["alias", "gemini-4-neon", "never-seen", "Named", "Labelled"],
                "{}",
                provider.id()
            );
            assert_eq!(models[0]["contextWindow"], 200_000, "{}", provider.id());
            assert_eq!(models[0]["family"], "claude");
            assert_eq!(models[1]["contextWindow"], 1_000_000, "{}", provider.id());
            assert_eq!(models[1]["family"], "gemini");
            assert!(models[2].get("contextWindow").is_none());
            assert!(models[2].get("family").is_none());
            let visual: Vec<bool> = models
                .iter()
                .map(|model| model["visualDecision"].as_bool().expect("visualDecision"))
                .collect();
            let expected: Vec<bool> = ["alias", "gemini-4-neon", "never-seen", "Named", "Labelled"]
                .into_iter()
                .map(|id| provider.supports_visual_decision(id))
                .collect();
            assert_eq!(visual, expected, "{}", provider.id());
        }
    }

    #[test]
    fn has_verified_host_quota_provider_uses_disk_cached_live_entries_and_respects_policy() {
        use crate::providers::SupportedProvider;

        let root = temp_dir("verified-host-quota-disk-cache");
        let data_dir = root.join("data");
        let home = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();

        let fp = BinaryFingerprint {
            binary_path: bin_dir.join("codex").display().to_string(),
            file_size_bytes: 16,
            mtime_unix_secs: 1,
            active_agy_home: None,
            env_scope_hash: None,
        };
        let live_entry = |provider: &str, model: &str| CachedProviderModels {
            provider: provider.to_string(),
            fingerprint: fp.clone(),
            status: "live".to_string(),
            error: None,
            fetched_at: Some(chrono::Utc::now().to_rfc3339()),
            models: vec![json!({ "id": model, "resolvedId": model })],
            omitted_model_count: None,
            omitted_model_reasons: Vec::new(),
            failure_kind: None,
        };
        let cache_file = super::PersistedModelCacheFile {
            accounts: Default::default(),
            version: 2,
            providers: std::collections::HashMap::from([
                ("codex".to_string(), live_entry("codex", "gpt-5.4")),
                (
                    "claude".to_string(),
                    live_entry("claude", "claude-opus-4-6"),
                ),
                ("agy".to_string(), live_entry("agy", "agy-pro")),
            ]),
        };
        fs::write(
            data_dir.join(CACHE_FILE_NAME),
            serde_json::to_vec(&cache_file).unwrap(),
        )
        .unwrap();

        let cache = ModelDiscoveryCache::new_with_isolation(
            Some(&data_dir),
            Some(home.clone()),
            Some(bin_dir.display().to_string()),
            true,
        );
        assert!(cache.has_verified_host_provider(SupportedProvider::Claude));
        assert!(cache.has_verified_host_provider(SupportedProvider::Codex));
        assert!(cache.has_verified_host_provider(SupportedProvider::Agy));
        assert!(cache.has_verified_host_quota_provider(SupportedProvider::Codex));
        assert!(!cache.has_verified_host_quota_provider(SupportedProvider::Agy));
        assert!(!cache.has_verified_host_quota_provider(SupportedProvider::Claude));

        let failed_file = super::PersistedModelCacheFile {
            accounts: Default::default(),
            version: 2,
            providers: std::collections::HashMap::from([(
                "codex".to_string(),
                CachedProviderModels {
                    provider: "codex".to_string(),
                    fingerprint: fp,
                    status: "failed".to_string(),
                    error: Some("auth required".to_string()),
                    fetched_at: Some(chrono::Utc::now().to_rfc3339()),
                    models: Vec::new(),
                    omitted_model_count: None,
                    omitted_model_reasons: Vec::new(),
                    failure_kind: None,
                },
            )]),
        };
        fs::write(
            data_dir.join(CACHE_FILE_NAME),
            serde_json::to_vec(&failed_file).unwrap(),
        )
        .unwrap();
        let failed_cache = ModelDiscoveryCache::new_with_isolation(
            Some(&data_dir),
            Some(home),
            Some(bin_dir.display().to_string()),
            true,
        );
        assert!(!failed_cache.has_verified_host_provider(SupportedProvider::Codex));
        assert!(!failed_cache.has_verified_host_quota_provider(SupportedProvider::Codex));

        let mut auth_failure = failed_cache.get_cached("codex").unwrap();
        assert_eq!(
            auth_failure.failure_kind,
            Some(super::DiscoveryFailureKind::AuthRequired)
        );
        for (when, verified) in [
            ("2027-01-01T10:00:00+09:00", true),
            ("2027-01-01T03:00:00Z", false),
        ] {
            auth_failure.fetched_at = Some(when.to_owned());
            {
                let mut state = cache.catalog.state.lock().unwrap();
                state.providers.get_mut("codex").unwrap().fetched_at =
                    Some("2027-01-01T02:00:00Z".to_owned());
                state
                    .accounts
                    .insert("host:codex".to_owned(), auth_failure.clone());
            }
            assert_eq!(
                cache.has_verified_host_quota_provider(SupportedProvider::Codex),
                verified
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn trigger_host_quota_probe_is_single_flight_and_respects_guards() {
        use crate::providers::SupportedProvider;
        use std::collections::BTreeMap;
        use std::path::PathBuf;

        let root = temp_dir("host-quota-auto-probe");
        let data_dir = root.join("data");
        let home = root.join("home");
        let bin_dir = root.join("bin");
        let calls = root.join("codex-calls.log");
        let started_marker = root.join("codex-started.marker");
        let gate_file = root.join("codex-release.gate");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();

        let codex_bin = bin_dir.join("codex");
        write_exec(
            &codex_bin,
            &format!(
                "#!/bin/sh\nset -eu\n[ \"$1\" = app-server ]\necho hit >> '{}'\nprintf '1\\n' > '{}'\ni=0\nwhile [ ! -f '{}' ] && [ \"$i\" -lt 200 ]; do\n  /bin/sleep 0.02\n  i=$((i + 1))\ndone\nwhile IFS= read -r msg; do\n  case \"$msg\" in\n    *'\"method\":\"initialize\"'*) echo '{{\"id\":1,\"result\":{{}}}}' ;;\n    *'\"method\":\"initialized\"'*) ;;\n    *'\"method\":\"account/read\"'*) echo '{{\"id\":42,\"result\":{{\"account\":{{\"type\":\"chatgpt\",\"planType\":\"plus\"}}}}}}' ;;\n    *'\"method\":\"account/rateLimits/read\"'*) echo '{{\"id\":43,\"result\":{{\"ordinaryUsageAllowed\":true,\"rateLimits\":{{\"limitId\":\"codex\",\"primary\":{{\"usedPercent\":24,\"windowDurationMins\":300,\"resetsAt\":4102444800}}}}}}}}'; break ;;\n  esac\ndone\n",
                calls.display(),
                started_marker.display(),
                gate_file.display()
            ),
        );

        let fp = super::compute_fingerprint(
            &codex_bin,
            None,
            SupportedProvider::Codex,
            &super::build_child_discovery_env(&home, None),
        )
        .expect("fp");
        let cache_file = super::PersistedModelCacheFile {
            accounts: Default::default(),
            version: 2,
            providers: std::collections::HashMap::from([(
                "codex".to_string(),
                CachedProviderModels {
                    provider: "codex".to_string(),
                    fingerprint: fp,
                    status: "live".to_string(),
                    error: None,
                    fetched_at: Some(chrono::Utc::now().to_rfc3339()),
                    models: vec![json!({ "id": "gpt-5.4", "resolvedId": "gpt-5.4" })],
                    omitted_model_count: None,
                    omitted_model_reasons: Vec::new(),
                    failure_kind: None,
                },
            )]),
        };
        fs::write(
            data_dir.join(CACHE_FILE_NAME),
            serde_json::to_vec(&cache_file).unwrap(),
        )
        .unwrap();

        let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("af-desk-db")
            .join("migrations");
        let db = Arc::new(
            af_desk_db::DeskDb::open(&data_dir.join("desk.sqlite"), Some(&migrations_dir))
                .expect("open db"),
        );
        let empty_limits = af_desk_db::RateLimitsResponse {
            windows: Vec::new(),
            warn_percent: 85,
            billing: BTreeMap::new(),
        };

        let disabled_cache = Arc::new(ModelDiscoveryCache::new_with_isolation(
            Some(&data_dir),
            Some(home.clone()),
            Some(bin_dir.display().to_string()),
            true,
        ));
        disabled_cache.trigger_host_quota_probe_if_needed(
            &db,
            &data_dir,
            &empty_limits,
            &[],
            &[SupportedProvider::Codex],
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!calls.exists());

        fs::write(
            data_dir.join("settings.json"),
            r#"{"providers":{"disabled":["codex"]}}"#,
        )
        .unwrap();
        let active_cache = Arc::new(ModelDiscoveryCache::new_with_isolated_live_enabled(
            &data_dir, home, &bin_dir,
        ));
        active_cache.trigger_host_quota_probe_if_needed(
            &db,
            &data_dir,
            &empty_limits,
            &[],
            &[SupportedProvider::Codex],
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!calls.exists());

        let _ = fs::remove_file(data_dir.join("settings.json"));
        let existing_db_account = vec![af_desk_db::read::UsageAccount {
            id: "acc-codex-1".to_string(),
            provider: "codex".to_string(),
            label: "Team".to_string(),
            auth_mode: "subscription_cli".to_string(),
            profile_isolation: "isolated_dir".to_string(),
            active: true,
        }];
        active_cache.trigger_host_quota_probe_if_needed(
            &db,
            &data_dir,
            &empty_limits,
            &existing_db_account,
            &[SupportedProvider::Codex],
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!calls.exists());

        active_cache.trigger_host_quota_probe_if_needed(&db, &data_dir, &empty_limits, &[], &[]);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!calls.exists());

        let api_key_db_account = vec![af_desk_db::read::UsageAccount {
            id: "acc-codex-api".to_string(),
            provider: "codex".to_string(),
            label: "Codex API".to_string(),
            auth_mode: "api_key".to_string(),
            profile_isolation: "host_default".to_string(),
            active: true,
        }];
        active_cache.trigger_host_quota_probe_if_needed(
            &db,
            &data_dir,
            &empty_limits,
            &api_key_db_account,
            &[SupportedProvider::Codex],
        );
        let start_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !started_marker.exists() {
            assert!(
                tokio::time::Instant::now() < start_deadline,
                "timed out waiting for first host codex quota probe to start"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        active_cache.quota_probe_backoff.lock().unwrap().clear();
        active_cache.trigger_host_quota_probe_if_needed(
            &db,
            &data_dir,
            &empty_limits,
            &[],
            &[SupportedProvider::Codex],
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            fs::read_to_string(&calls).expect("calls").lines().count(),
            1
        );
        fs::write(&gate_file, "go").expect("release gate");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (limits, _) = db.usage_limits_with_accounts().expect("limits");
            if limits
                .windows
                .iter()
                .any(|w| w.account_id == "default:codex" && w.window_id == "5h")
            {
                let win = limits
                    .windows
                    .iter()
                    .find(|w| w.account_id == "default:codex" && w.window_id == "5h")
                    .expect("5h window");
                assert_eq!(win.used_percent, Some(24.0));
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for background host codex quota probe"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        while active_cache
            .quota_probe_in_flight
            .lock()
            .unwrap()
            .contains("codex")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        active_cache.trigger_host_quota_probe_if_needed(
            &db,
            &data_dir,
            &empty_limits,
            &[],
            &[SupportedProvider::Codex],
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            fs::read_to_string(&calls).expect("calls").lines().count(),
            1
        );

        drop(db);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn with_model_traits_populates_authoritative_orchestration_and_overwrites_spoofed_cache() {
        use crate::providers::SupportedProvider;
        use af_protocol::pm_delegation::{
            ModelOrchestrationMode, OrchestrationCapability, OrchestrationEvidenceKind,
        };

        for provider in SupportedProvider::ALL {
            let models = super::with_model_traits(
                provider,
                vec![
                    json!({
                        "id": "default",
                        "label": "gemini-pro-orchestrator-neon",
                        "orchestration": {
                            "mode": "native_swarm",
                            "evidence": "live_model",
                            "hostChannelAvailable": true,
                            "maxChildren": 2,
                            "maxDepth": 1
                        }
                    }),
                    json!({
                        "id": "unknown-model-x",
                        "orchestration": {
                            "mode": "single_agent_harness_eligible",
                            "evidence": "verified_descriptor",
                            "hostChannelAvailable": true,
                            "maxChildren": 2,
                            "maxDepth": 1
                        }
                    }),
                ],
            );
            for model in models {
                let parsed: OrchestrationCapability =
                    serde_json::from_value(model["orchestration"].clone())
                        .expect("orchestration json");
                assert_eq!(parsed, OrchestrationCapability::UNKNOWN_FAIL_CLOSED);
                assert!(!parsed.allows_native_exclusive());
                assert!(!parsed.allows_host_exclusive());
            }
        }

        let agy_models = super::with_model_traits(
            SupportedProvider::Agy,
            vec![
                json!({ "id": "gemini-pro-orchestrator-neon" }),
                json!({ "id": "gemini-pro-orchestrator-carbon" }),
                json!({ "id": "gemini-4-neon", "label": "gemini-pro-orchestrator" }),
            ],
        );
        let neon_cap: OrchestrationCapability =
            serde_json::from_value(agy_models[0]["orchestration"].clone()).expect("neon cap");
        assert_eq!(neon_cap.mode, ModelOrchestrationMode::Unknown);
        assert_eq!(neon_cap.evidence, OrchestrationEvidenceKind::Candidate);
        let carbon_cap: OrchestrationCapability =
            serde_json::from_value(agy_models[1]["orchestration"].clone()).expect("carbon cap");
        assert_eq!(carbon_cap, OrchestrationCapability::UNKNOWN_FAIL_CLOSED);
        let spoof_label_cap: OrchestrationCapability =
            serde_json::from_value(agy_models[2]["orchestration"].clone()).expect("label cap");
        assert_eq!(
            spoof_label_cap,
            OrchestrationCapability::UNKNOWN_FAIL_CLOSED
        );

        let entry_obj = json!({ "id": "gemini-pro-orchestrator-neon" })
            .as_object()
            .cloned()
            .expect("object");
        assert_eq!(
            super::resolve_model_orchestration_for_entry(
                SupportedProvider::Agy,
                &entry_obj,
                false,
                true,
            ),
            OrchestrationCapability::UNKNOWN_FAIL_CLOSED
        );
        assert_eq!(
            super::resolve_model_orchestration_for_entry(
                SupportedProvider::Agy,
                &entry_obj,
                true,
                false,
            ),
            OrchestrationCapability::UNKNOWN_FAIL_CLOSED
        );
    }

    #[test]
    fn runner_provider_capabilities_follow_descriptor_without_name_branching() {
        use super::runner_provider_capabilities_json;
        use crate::providers::SupportedProvider;
        let claude = runner_provider_capabilities_json(
            SupportedProvider::Claude.descriptor(),
            true,
            "live",
            None,
            None,
        );
        assert_eq!(claude["approvals"], true);
        assert_eq!(claude["vendorHistory"], false);
        assert_eq!(claude["userQuestions"], true);
        assert_eq!(claude["subagents"], true);
        assert_eq!(claude["fork"], true);
        assert_eq!(claude["images"], true);
        assert_eq!(claude["planMode"], true);

        let codex = runner_provider_capabilities_json(
            SupportedProvider::Codex.descriptor(),
            true,
            "live",
            None,
            None,
        );
        assert_eq!(codex["approvals"], false);
        assert_eq!(codex["vendorHistory"], true);
        assert_eq!(codex["userQuestions"], false);
        assert_eq!(codex["subagents"], true);
        assert_eq!(codex["fork"], true);
        assert_eq!(codex["images"], true);
        assert_eq!(codex["planMode"], true);

        let grok = runner_provider_capabilities_json(
            SupportedProvider::Grok.descriptor(),
            true,
            "live",
            None,
            None,
        );
        assert_eq!(grok["approvals"], true);
        assert_eq!(grok["vendorHistory"], false);
        assert_eq!(grok["userQuestions"], true);
        assert_eq!(grok["subagents"], true);
        assert_eq!(grok["fork"], true);
        assert_eq!(grok["images"], true);
        assert_eq!(grok["planMode"], true);

        let agy_locked = runner_provider_capabilities_json(
            SupportedProvider::Agy.descriptor(),
            false,
            "live",
            None,
            None,
        );
        assert_eq!(agy_locked["approvals"], true);
        assert_eq!(
            agy_locked["vendorHistory"],
            !crate::mcp_schema_compat::is_class_b_disabled()
        );
        assert_eq!(agy_locked["userQuestions"], true);
        assert_eq!(agy_locked["subagents"], false);
        assert_eq!(agy_locked["fork"], true);
        assert_eq!(agy_locked["images"], true);
        assert_eq!(agy_locked["planMode"], false);
        assert_eq!(agy_locked["oneShot"], false);

        let agy_unlocked = runner_provider_capabilities_json(
            SupportedProvider::Agy.descriptor(),
            true,
            "live",
            None,
            None,
        );
        assert_eq!(agy_unlocked["approvals"], true);
        assert_eq!(
            agy_unlocked["vendorHistory"],
            !crate::mcp_schema_compat::is_class_b_disabled()
        );
        assert_eq!(agy_unlocked["planMode"], true);
        assert_eq!(agy_unlocked["oneShot"], true);
        assert_eq!(agy_unlocked["followups"], false);
        for (caps, supported) in [
            (&agy_unlocked, true),
            (&claude, true),
            (&codex, false),
            (&grok, false),
        ] {
            assert_eq!(caps["deliverNow"], supported);
            assert_eq!(caps["steer"], false);
        }

        let mut custom_caps = SupportedProvider::Agy.descriptor().capabilities;
        custom_caps.live_tool_approval = false;
        custom_caps.history_hide = true;
        custom_caps.interactive_question = true;
        custom_caps.subagents = true;
        custom_caps.fork_handoff = false;
        custom_caps.images = true;
        custom_caps.plan_mode = true;
        let custom = super::runner_provider_capabilities_from_caps(
            &custom_caps,
            false,
            true,
            "live",
            None,
            None,
        );
        assert_eq!(custom["approvals"], false);
        assert_eq!(custom["vendorHistory"], true);
        assert_eq!(custom["userQuestions"], true);
        assert_eq!(custom["subagents"], true);
        assert_eq!(custom["fork"], false);
        assert_eq!(custom["images"], true);
        assert_eq!(custom["planMode"], true);

        custom_caps.live_tool_approval = true;
        custom_caps.history_hide = false;
        custom_caps.interactive_question = false;
        custom_caps.subagents = false;
        custom_caps.fork_handoff = true;
        custom_caps.images = false;
        custom_caps.plan_mode = false;
        let custom_flipped = super::runner_provider_capabilities_from_caps(
            &custom_caps,
            true,
            true,
            "live",
            None,
            None,
        );
        assert_eq!(custom_flipped["approvals"], true);
        assert_eq!(custom_flipped["vendorHistory"], false);
        assert_eq!(custom_flipped["userQuestions"], false);
        assert_eq!(custom_flipped["subagents"], false);
        assert_eq!(custom_flipped["fork"], true);
        assert_eq!(custom_flipped["images"], false);
        assert_eq!(custom_flipped["planMode"], false);
    }

    #[tokio::test]
    async fn service_tiers_backward_compat_and_stale_cache_non_blocking_dedup_refresh() {
        let legacy: super::DiscoveredModel = serde_json::from_value(json!({
            "id": "gpt-5.4",
            "label": "GPT-5.4",
            "efforts": ["high"],
            "defaultEffort": "high",
            "isDefault": true
        }))
        .expect("legacy model json");
        assert!(legacy.service_tiers.is_empty());

        let root = temp_dir("non-blocking-dedup");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");
        let count_file = root.join("codex.calls");
        write_exec(
            &bin_dir.join("codex"),
            &format!(
                "#!/bin/sh\necho x >> \"{}\"\n/bin/sleep 0.4\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *\"\\\"initialize\\\"\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"userAgent\":\"mock\"}}}}' ;;\n    *account/read*) echo '{{\"jsonrpc\":\"2.0\",\"id\":42,\"result\":{{\"account\":{{\"type\":\"chatgpt\",\"planType\":\"plus\"}}}}}}' ;;\n    *\"\\\"id\\\":2\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"data\":[{{\"model\":\"gpt-5.4\",\"displayName\":\"GPT-5.4\",\"serviceTiers\":[{{\"id\":\"priority\",\"name\":\"Fast\"}}],\"isDefault\":true}}],\"nextCursor\":null}}}}' ; break ;;\n  esac\ndone\n",
                count_file.display()
            ),
        );
        let cache =
            ModelDiscoveryCache::new_with_isolated_live_enabled(&data_dir, home_dir, &bin_dir);
        let fp = cache
            .account_discovery(&data_dir, None, super::SupportedProvider::Codex)
            .expect("scope")
            .fingerprint;
        let stale_entry = CachedProviderModels {
            provider: "codex".to_string(),
            fingerprint: fp,
            status: "live".to_string(),
            error: None,
            fetched_at: Some("2020-01-01T00:00:00Z".to_string()),
            models: vec![json!({
                "id": "gpt-5.4",
                "label": "GPT-5.4",
                "efforts": ["high"],
                "defaultEffort": "high",
                "serviceTiers": [{ "id": "fast", "label": "Fast" }],
                "isDefault": true
            })],
            omitted_model_count: None,
            omitted_model_reasons: Vec::new(),
            failure_kind: None,
        };
        cache
            .catalog
            .state
            .lock()
            .expect("lock")
            .accounts
            .insert("host:codex".to_string(), stale_entry);

        let started = std::time::Instant::now();
        let first = cache
            .subscription_models_cached(&data_dir, &[], Some("host:codex"))
            .await;
        let second = cache
            .subscription_models_cached(&data_dir, &[], Some("host:codex"))
            .await;
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(200),
            "expected instant stale return, got {elapsed:?}"
        );
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].service_tiers[0].id, "fast");
        assert_eq!(second.len(), 1);

        tokio::time::sleep(Duration::from_millis(650)).await;
        let calls = fs::read_to_string(&count_file)
            .unwrap_or_default()
            .lines()
            .count();
        assert_eq!(calls, 1, "concurrent stale reads must dedup to 1 probe");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn isolated_account_never_inherits_host_cache_or_mismatched_fingerprint() {
        let root = temp_dir("isolated-account-no-host-fallback");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        let profile_dir = data_dir.join("profiles/iso-1");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");
        fs::create_dir_all(&profile_dir).expect("profile");
        write_exec(&bin_dir.join("codex"), "#!/bin/sh\nexit 0\n");

        let cache = ModelDiscoveryCache::new_with_isolation(
            Some(&data_dir),
            Some(home_dir),
            Some(bin_dir.display().to_string()),
            true,
        );
        let bin_path = bin_dir.join("codex");
        let host_fp = cache
            .account_discovery(&data_dir, None, super::SupportedProvider::Codex)
            .expect("scope")
            .fingerprint;
        cache.catalog.state.lock().expect("lock").providers.insert(
            "codex".to_string(),
            CachedProviderModels {
                provider: "codex".to_string(),
                fingerprint: host_fp,
                status: "live".to_string(),
                error: None,
                fetched_at: Some(super::now_iso()),
                models: vec![json!({
                    "id": "gpt-host-only",
                    "label": "Host Only",
                    "serviceTiers": [{ "id": "fast", "label": "Fast" }],
                    "isDefault": true
                })],
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: None,
            },
        );
        let iso_account = json!({
            "id": "acc-iso-1",
            "label": "Isolated",
            "providerKind": "codex",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": profile_dir.display().to_string(),
            "enabled": true,
            "archivedAt": null
        });

        let cold_iso = cache
            .subscription_models_cached(
                &data_dir,
                std::slice::from_ref(&iso_account),
                Some("acc-iso-1"),
            )
            .await;
        assert!(
            cold_iso.is_empty(),
            "isolated account must never inherit host cached models"
        );

        let wrong_fp = BinaryFingerprint {
            binary_path: bin_path.display().to_string(),
            file_size_bytes: 1,
            mtime_unix_secs: 1,
            active_agy_home: Some("/wrong/profile".to_string()),
            env_scope_hash: None,
        };
        cache.catalog.state.lock().expect("lock").accounts.insert(
            "acc-iso-1".to_string(),
            CachedProviderModels {
                provider: "codex".to_string(),
                fingerprint: wrong_fp,
                status: "live".to_string(),
                error: None,
                fetched_at: Some(super::now_iso()),
                models: vec![json!({
                    "id": "gpt-stale-profile",
                    "label": "Wrong Profile",
                    "isDefault": true
                })],
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: None,
            },
        );
        let mismatched = cache
            .subscription_models_cached(
                &data_dir,
                std::slice::from_ref(&iso_account),
                Some("acc-iso-1"),
            )
            .await;
        assert!(
            mismatched.is_empty(),
            "mismatched account fingerprint must never be returned"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn account_refresh_failure_sets_per_account_cooldown() {
        let root = temp_dir("account-refresh-cooldown");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");
        let count_file = root.join("codex.calls");
        write_exec(
            &bin_dir.join("codex"),
            &format!(
                "#!/bin/sh\necho x >> \"{}\"\nexit 1\n",
                count_file.display()
            ),
        );
        let cache =
            ModelDiscoveryCache::new_with_isolated_live_enabled(&data_dir, home_dir, &bin_dir);
        let fp = cache
            .account_discovery(&data_dir, None, super::SupportedProvider::Codex)
            .expect("scope")
            .fingerprint;
        cache.catalog.state.lock().expect("lock").accounts.insert(
            "host:codex".to_string(),
            CachedProviderModels {
                provider: "codex".to_string(),
                fingerprint: fp,
                status: "live".to_string(),
                error: None,
                fetched_at: Some("2020-01-01T00:00:00Z".to_string()),
                models: vec![json!({
                    "id": "gpt-5.4",
                    "label": "GPT-5.4",
                    "isDefault": true
                })],
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: None,
            },
        );
        let first = cache
            .subscription_models_cached(&data_dir, &[], Some("host:codex"))
            .await;
        assert_eq!(first.len(), 1);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !cache.is_in_revalidation_cooldown("account:host:codex", std::time::Instant::now()) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the failed account refresh to start its cooldown"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            fs::read_to_string(&count_file)
                .unwrap_or_default()
                .lines()
                .count(),
            1
        );
        let _second = cache
            .subscription_models_cached(&data_dir, &[], Some("host:codex"))
            .await;
        assert!(cache.in_flight.lock().expect("lock").is_empty());
        assert_eq!(
            fs::read_to_string(&count_file)
                .unwrap_or_default()
                .lines()
                .count(),
            1
        );

        let revalidated = cache
            .subscription_models(&data_dir, &[], Some("host:codex"))
            .await;
        assert_eq!(revalidated.len(), 1);
        assert_eq!(revalidated[0].model, first[0].model);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn live_discovery_disabled_never_executes_subprocess_even_with_requested_id() {
        let root = temp_dir("disabled-live-discovery-requested-id");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");
        let count_file = root.join("codex.calls");
        write_exec(
            &bin_dir.join("codex"),
            &format!(
                "#!/bin/sh\necho x >> \"{}\"\nexit 1\n",
                count_file.display()
            ),
        );
        let cache = ModelDiscoveryCache::new_with_isolation(
            Some(&data_dir),
            Some(home_dir),
            Some(bin_dir.display().to_string()),
            true,
        );
        let bin_path = bin_dir.join("codex");
        let fp = cache
            .account_discovery(&data_dir, None, super::SupportedProvider::Codex)
            .expect("scope")
            .fingerprint;

        let miss = cache
            .subscription_models(&data_dir, &[], Some("host:codex"))
            .await;
        assert!(miss.is_empty());
        assert_eq!(
            fs::read_to_string(&count_file)
                .unwrap_or_default()
                .lines()
                .count(),
            0
        );

        cache.catalog.state.lock().expect("lock").accounts.insert(
            "host:codex".to_string(),
            CachedProviderModels {
                provider: "codex".to_string(),
                fingerprint: fp,
                status: "live".to_string(),
                error: None,
                fetched_at: Some("2020-01-01T00:00:00Z".to_string()),
                models: vec![json!({
                    "id": "gpt-5.4",
                    "label": "GPT-5.4",
                    "isDefault": true
                })],
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: None,
            },
        );
        let hit = cache
            .subscription_models(&data_dir, &[], Some("host:codex"))
            .await;
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].model, "gpt-5.4");
        assert_eq!(
            fs::read_to_string(&count_file)
                .unwrap_or_default()
                .lines()
                .count(),
            0
        );

        cache.catalog.state.lock().expect("lock").accounts.insert(
            "host:codex".to_string(),
            CachedProviderModels {
                provider: "codex".to_string(),
                fingerprint: BinaryFingerprint {
                    binary_path: bin_path.display().to_string(),
                    file_size_bytes: 1,
                    mtime_unix_secs: 1,
                    active_agy_home: None,
                    env_scope_hash: None,
                },
                status: "live".to_string(),
                error: None,
                fetched_at: Some(super::now_iso()),
                models: vec![json!({
                    "id": "gpt-stale",
                    "label": "Stale",
                    "isDefault": true
                })],
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: None,
            },
        );
        let mismatched = cache
            .subscription_models(&data_dir, &[], Some("host:codex"))
            .await;
        assert!(mismatched.is_empty());
        assert_eq!(
            fs::read_to_string(&count_file)
                .unwrap_or_default()
                .lines()
                .count(),
            0
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cli_fingerprint_digest_caches_for_ttl_and_invalidates_on_revision_settings_accounts_or_disabled()
     {
        let root = temp_dir("cli-fp-ttl-cache");
        let home = root.join("home");
        let bin_dir = root.join("bin");
        let data_dir = root.join("data");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        let claude_bin = bin_dir.join("claude");
        write_exec(&claude_bin, "#!/bin/sh\necho v1\n");

        let cache =
            ModelDiscoveryCache::new_with_isolated_live_enabled(&data_dir, home.clone(), &bin_dir);
        let (d1, hit1) = cache.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(!hit1);
        let (d2, hit2) = cache.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(hit2);
        assert_eq!(d1, d2);

        write_exec(&claude_bin, "#!/bin/sh\necho v2-longer-binary\n");
        let (d_cached, hit_cached) = cache.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(hit_cached);
        assert_eq!(d_cached, d1);

        let accounts = vec![json!({ "id": "acct-1", "providerKind": "claude" })];
        let (d_acct, hit_acct) = cache.cli_fingerprint_digest_with_hit(&data_dir, &accounts);
        assert!(!hit_acct);
        assert_ne!(d_acct, d1);

        fs::write(
            data_dir.join("settings.json"),
            r#"{"providers":{"disabled":["claude"]}}"#,
        )
        .unwrap();
        let (d_settings, hit_settings) = cache.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(!hit_settings);
        assert_ne!(d_settings, d_acct);

        fs::write(data_dir.join("settings.json"), r#"{"providers":{}}"#).unwrap();
        let (d_restored, hit_restored) = cache.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(!hit_restored);
        assert_eq!(d_restored, d_acct);

        let (d_warm, hit_warm) = cache.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(hit_warm);
        assert_eq!(d_warm, d_restored);

        write_exec(&claude_bin, "#!/bin/sh\necho v3-much-longer-binary\n");
        cache.catalog.persist(
            &data_dir,
            super::SupportedProvider::Claude,
            Some(CachedProviderModels {
                provider: "claude".to_string(),
                fingerprint: BinaryFingerprint {
                    binary_path: claude_bin.display().to_string(),
                    file_size_bytes: 1,
                    mtime_unix_secs: 1,
                    active_agy_home: None,
                    env_scope_hash: None,
                },
                status: "live".to_string(),
                error: None,
                fetched_at: Some(super::now_iso()),
                models: vec![],
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: None,
            }),
            super::AccountBatch::default(),
        );
        let (d_after_rev, hit_after_rev) = cache.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(!hit_after_rev);
        assert_ne!(d_after_rev, d_warm);

        let mut isolated = ModelDiscoveryCache::new_with_isolation(
            Some(&data_dir),
            Some(home),
            Some(bin_dir.display().to_string()),
            true,
        );
        isolated.isolated_bin_dir = Some(bin_dir);
        let (i1, ih1) = isolated.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(!ih1);
        write_exec(
            &claude_bin,
            "#!/bin/sh\necho v4-even-longer-binary-updated\n",
        );
        let (i2, ih2) = isolated.cli_fingerprint_digest_with_hit(&data_dir, &[]);
        assert!(!ih2);
        assert_ne!(i1, i2);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn isolated_live_enabled_fails_closed_across_all_paths_when_bin_dir_empty() {
        use crate::providers::SupportedProvider;

        let root = temp_dir("isolated-live-fail-closed");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let empty_bin = root.join("empty-bin");
        let decoy_bin = home_dir.join(".local/bin");
        let decoy_hit = root.join("decoy.hit");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");
        fs::create_dir_all(&empty_bin).expect("empty bin");
        fs::create_dir_all(&decoy_bin).expect("decoy bin");
        assert!(
            std::env::var_os("CARGO_MANIFEST_DIR").is_some(),
            "parent test process must have non-secret CARGO_MANIFEST_DIR for env_clear check"
        );
        for bin in ["claude", "codex", "agy", "grok"] {
            write_exec(
                &decoy_bin.join(bin),
                &format!(
                    "#!/bin/sh\necho {bin} >> '{}'\nexit 1\n",
                    decoy_hit.display()
                ),
            );
        }

        let cache = Arc::new(ModelDiscoveryCache::new_with_isolated_live_enabled(
            &data_dir, home_dir, &empty_bin,
        ));
        for provider in SupportedProvider::ALL {
            assert_eq!(super::resolve_binary_in_dir(provider, &empty_bin), None);
        }
        cache.catalog.state.lock().expect("lock").providers.insert(
            "codex".to_string(),
            CachedProviderModels {
                provider: "codex".to_string(),
                fingerprint: BinaryFingerprint {
                    binary_path: decoy_bin.join("codex").display().to_string(),
                    file_size_bytes: 16,
                    mtime_unix_secs: 1,
                    active_agy_home: None,
                    env_scope_hash: None,
                },
                status: "live".to_string(),
                error: None,
                fetched_at: Some(super::now_iso()),
                models: vec![json!({ "id": "gpt-5.4", "resolvedId": "gpt-5.4" })],
                omitted_model_count: None,
                omitted_model_reasons: Vec::new(),
                failure_kind: None,
            },
        );

        assert!(
            cache
                .probe_account_quota(SupportedProvider::Codex, &data_dir, None)
                .await
                .is_none()
        );
        assert!(
            cache
                .probe_account_quota(SupportedProvider::Agy, &data_dir, None)
                .await
                .is_none()
        );
        let refreshed = cache.refresh_provider(&data_dir, "codex", &[]).await;
        assert_eq!(refreshed.status, "failed");
        assert_eq!(refreshed.error.as_deref(), Some("Provider CLI unavailable"));
        cache.refresh_stale_providers(&data_dir, &[]).await;
        cache.trigger_background_refresh_if_needed(&data_dir, &[]);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            cache
                .subscription_models_force_refresh(&data_dir, &[], None)
                .await
                .is_empty()
        );
        assert_eq!(
            cache.cached_resolved_model_id(&data_dir, SupportedProvider::Codex, "gpt-5.4"),
            None
        );
        assert!(cache.snapshot_providers(&data_dir, &[]).is_empty());
        assert!(!decoy_hit.exists());

        let populated_bin = root.join("populated-bin");
        let env_leak_marker = root.join("env-leak.marker");
        let child_home = root.join("child-home");
        fs::create_dir_all(&populated_bin).expect("populated bin");
        fs::create_dir_all(&child_home).expect("child home");
        write_exec(
            &populated_bin.join("codex"),
            &format!(
                "#!/bin/sh\nif [ -n \"${{CARGO_MANIFEST_DIR:-}}\" ] || [ -n \"${{AFDESK_TEST_DISCOVERY_BIN_CODEX:-}}\" ] || [ -n \"${{AGY_HOME:-}}\" ]; then echo leaked > '{}'; exit 99; fi\nif [ \"$PATH\" != '{}' ]; then echo \"badpath=$PATH\" > '{}'; exit 98; fi\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *\"\\\"initialize\\\"\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"userAgent\":\"mock\"}}}}' ;;\n    *\"\\\"method\\\":\\\"account/read\\\"\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":42,\"result\":{{\"account\":{{\"type\":\"chatgpt\",\"planType\":\"plus\"}}}}}}' ;;\n    *\"\\\"method\\\":\\\"account/rateLimits/read\\\"\"*) echo '{{\"id\":43,\"result\":{{\"ordinaryUsageAllowed\":true,\"rateLimits\":{{\"limitId\":\"codex\",\"primary\":{{\"usedPercent\":12,\"windowDurationMins\":300,\"resetsAt\":4102444800}}}}}}}}'; break ;;\n    *\"\\\"id\\\":2\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"data\":[{{\"model\":\"gpt-5.4\",\"displayName\":\"GPT-5.4\",\"isDefault\":true}}],\"nextCursor\":null}}}}' ; break ;;\n  esac\ndone\n",
                env_leak_marker.display(),
                populated_bin.display(),
                env_leak_marker.display()
            ),
        );
        let isolated = ModelDiscoveryCache::new_with_isolated_live_enabled(
            &data_dir,
            child_home,
            &populated_bin,
        );
        let models = isolated
            .subscription_models_force_refresh(&data_dir, &[], Some("host:codex"))
            .await;
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model, "gpt-5.4");
        let windows = isolated
            .probe_account_quota(SupportedProvider::Codex, &data_dir, None)
            .await
            .expect("isolated codex quota");
        assert!(
            windows
                .iter()
                .any(|w| w.window_id == "5h" && w.used_percent == Some(12.0))
        );
        assert!(!env_leak_marker.exists());
        assert!(!decoy_hit.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn disk_cache_omits_derived_traits_and_snapshot_recomputes_context_window() {
        let root = temp_dir("raw-cache-derived-traits");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");
        fs::create_dir_all(&bin_dir).expect("bin");
        write_exec(
            &bin_dir.join("agy"),
            "#!/bin/sh\nprintf 'gemini-4-neon\\tGemini 4 Neon\\n'\n",
        );
        write_exec(
            &bin_dir.join("grok"),
            "#!/bin/sh\n[ \"$1\" = models ] && printf 'Available models:\\n* grok-4.7 (default)\\n- grok-4.6\\n'\n",
        );

        let cache = ModelDiscoveryCache::new_with_isolated_live_enabled(
            &data_dir,
            home_dir.clone(),
            &bin_dir,
        );
        let refreshed_agy = cache.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(refreshed_agy.status, "live");
        assert_eq!(refreshed_agy.models[0]["label"], "Gemini 4 Neon");
        assert_eq!(refreshed_agy.models[0]["contextWindow"], 1_000_000);
        assert_eq!(refreshed_agy.models[0]["family"], "gemini");

        let refreshed_grok = cache.refresh_provider(&data_dir, "grok", &[]).await;
        assert_eq!(refreshed_grok.status, "live");
        assert_eq!(refreshed_grok.models[0]["label"], "grok-4.7");

        let cache_path = data_dir.join(CACHE_FILE_NAME);
        let mut persisted: Value =
            serde_json::from_str(&fs::read_to_string(&cache_path).expect("read cache"))
                .expect("parse cache");
        for prov in ["agy", "grok"] {
            let model = &persisted["providers"][prov]["models"][0];
            assert!(model.get("label").and_then(Value::as_str).is_some());
            for derived in ["contextWindow", "family", "visualDecision", "orchestration"] {
                assert!(
                    model.get(derived).is_none(),
                    "disk cache for {prov} must not persist derived field {derived}: {model}"
                );
            }
        }

        persisted["providers"]["agy"]["models"][0]["contextWindow"] = json!(7);
        persisted["providers"]["agy"]["models"][0]["family"] = json!("stale-family");
        fs::write(&cache_path, persisted.to_string()).expect("write legacy stale cache");

        let reloaded =
            ModelDiscoveryCache::new_with_isolated_live_enabled(&data_dir, home_dir, &bin_dir);
        let snap = reloaded.snapshot_providers(&data_dir, &[]);
        let agy_entry = snap.iter().find(|p| p["id"] == "agy").expect("agy entry");
        assert_eq!(agy_entry["capabilities"]["discoveryStatus"], "live");
        assert_eq!(agy_entry["models"][0]["contextWindow"], 1_000_000);
        assert_eq!(agy_entry["models"][0]["family"], "gemini");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn model_discovery_parsers_share_single_model_id_validator() {
        let too_long = "m".repeat(af_protocol::policy::MAX_MODEL_ID_LEN + 1);
        let bad_ids = [
            "bad model",
            "bad\\model",
            "bad\x07model",
            "--dangerously-skip-permissions",
            "-c",
            too_long.as_str(),
        ];

        let claude_payload = json!({
            "response": {
                "subtype": "success",
                "response": {
                    "models": [
                        { "value": "claude-ok-1", "displayName": "OK", "resolvedModel": "claude-resolved-ok" },
                        { "value": "claude-bad-resolved-1", "displayName": "Bad1", "resolvedModel": "--bad-resolved" },
                        { "value": "claude-bad-resolved-2", "displayName": "Bad2", "resolvedModel": "bad\\resolved" },
                        { "value": bad_ids[0] },
                        { "value": bad_ids[1] },
                        { "value": bad_ids[2] },
                        { "value": bad_ids[3] },
                        { "value": bad_ids[4] },
                        { "value": bad_ids[5] }
                    ]
                }
            }
        });
        let claude_models = parse_claude_control_models(&claude_payload).expect("claude parse");
        assert_eq!(claude_models.len(), 3);
        assert_eq!(claude_models[0]["id"], "claude-ok-1");
        assert_eq!(claude_models[0]["resolvedId"], "claude-resolved-ok");
        assert_eq!(claude_models[1]["id"], "claude-bad-resolved-1");
        assert!(claude_models[1].get("resolvedId").is_none());
        assert_eq!(claude_models[2]["id"], "claude-bad-resolved-2");
        assert!(claude_models[2].get("resolvedId").is_none());

        let codex_payload = json!({
            "data": [
                { "model": "codex-ok-1", "displayName": "OK" },
                { "model": bad_ids[0] },
                { "model": bad_ids[1] },
                { "model": bad_ids[2] },
                { "model": bad_ids[3] },
                { "model": bad_ids[4] },
                { "model": bad_ids[5] }
            ]
        });
        let (codex_models, _) = parse_codex_model_list_page(&codex_payload).expect("codex parse");
        assert_eq!(codex_models.len(), 1);
        assert_eq!(codex_models[0]["id"], "codex-ok-1");

        let agy_stdout = format!(
            "agy-ok-1\tOK\n{}\tBad\n{}\tBad\n{}\tBad\n{}\tBad\n{}\tBad\n{}\tBad\n",
            bad_ids[0], bad_ids[1], bad_ids[2], bad_ids[3], bad_ids[4], bad_ids[5]
        );
        let agy_models = parse_agy_models_output(&agy_stdout).expect("agy parse");
        assert_eq!(agy_models.len(), 1);
        assert_eq!(agy_models[0]["id"], "agy-ok-1");

        let grok_stdout = format!(
            "Available models:\n* grok-4.7 (default)\n- {}\n- {}\n- {}\n- {}\n- {}\n",
            bad_ids[1], bad_ids[2], bad_ids[3], bad_ids[4], bad_ids[5]
        );
        let grok_models = crate::providers::grok::parse_grok_models_output(&grok_stdout);
        assert_eq!(grok_models.len(), 1);
        assert_eq!(grok_models[0]["id"], "grok-4.7");
    }
}
