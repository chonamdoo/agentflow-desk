use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use af_desk_db::write::{now_iso, write_json_atomic};
use af_desk_db::{is_provider_disabled, read_disabled_providers};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdout, Command};

use crate::agy_account::{resolve_agy_account_env, resolve_user_home_dir};
use crate::routes_batch2::providers_secrets::select_active_account_for_provider;
use crate::session_runner::{
    build_enriched_path, isolated_subscription_env_removals, probe_installed_provider_binary,
    resolve_isolated_profile_env,
};

const CACHE_FILE_NAME: &str = "provider-models-cache.json";
const CACHE_SCHEMA_VERSION: u32 = 2;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(12);
const MODEL_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const FAILED_RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const LIVE_PROVIDERS: &[&str] = &["claude", "codex", "agy"];
pub const BACKGROUND_STALE_REFRESH_PROVIDERS: &[&str] = &["claude", "codex"];
const ALL_DISCOVERY_PROVIDERS: &[&str] = &["claude", "codex", "agy"];
const CODEX_MAX_PAGES: usize = 10;

/// Binary and environment fingerprint used to invalidate cached live model discovery results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryFingerprint {
    pub binary_path: String,
    pub file_size_bytes: u64,
    pub mtime_unix_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_agy_home: Option<String>,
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
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubscriptionModel {
    #[serde(skip)]
    pub host_default: bool,
    pub account_id: String,
    pub provider: String,
    pub model: String,
    pub label: String,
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
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedModelCacheFile {
    version: u32,
    providers: HashMap<String, CachedProviderModels>,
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
    cache: Arc<ModelDiscoveryCache>,
    provider: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.cache.in_flight.lock() {
            guard.remove(&self.provider);
        }
    }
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
pub type ProvidersUpdatedNotifier = Arc<
    dyn Fn(ProvidersUpdatedEvent) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync,
>;

/// Thread-safe cache of zero-turn live CLI model discovery results backed by `provider-models-cache.json`.
pub struct ModelDiscoveryCache {
    entries: Mutex<HashMap<String, CachedProviderModels>>,
    account_models: Mutex<HashMap<String, CachedProviderModels>>,
    in_flight: Mutex<HashSet<String>>,
    failed_revalidation_cooldowns: Mutex<HashMap<String, Instant>>,
    claude_lock: tokio::sync::Mutex<()>,
    codex_lock: tokio::sync::Mutex<()>,
    agy_lock: tokio::sync::Mutex<()>,
    home_override: Option<PathBuf>,
    path_override: Option<String>,
    on_updated: Mutex<Option<ProvidersUpdatedNotifier>>,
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
        let initial = data_dir
            .map(load_persisted_cache)
            .unwrap_or_default();
        Self {
            entries: Mutex::new(initial),
            account_models: Mutex::default(),
            in_flight: Mutex::new(HashSet::new()),
            failed_revalidation_cooldowns: Mutex::new(HashMap::new()),
            claude_lock: tokio::sync::Mutex::new(()),
            codex_lock: tokio::sync::Mutex::new(()),
            agy_lock: tokio::sync::Mutex::new(()),
            home_override,
            path_override,
            on_updated: Mutex::new(None),
        }
    }

    /// Registers an async callback invoked whenever live discovery updates a cached provider entry.
    pub fn set_on_updated(&self, notifier: Option<ProvidersUpdatedNotifier>) {
        if let Ok(mut guard) = self.on_updated.lock() {
            *guard = notifier;
        }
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

    fn provider_lock(&self, provider: &str) -> Option<&tokio::sync::Mutex<()>> {
        match provider {
            "claude" => Some(&self.claude_lock),
            "codex" => Some(&self.codex_lock),
            "agy" => Some(&self.agy_lock),
            _ => None,
        }
    }

    fn get_cached(&self, provider: &str) -> Option<CachedProviderModels> {
        self.entries
            .lock()
            .ok()
            .and_then(|guard| guard.get(provider).cloned())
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

    fn is_in_revalidation_cooldown(&self, provider: &str, now_instant: Instant) -> bool {
        self.failed_revalidation_cooldowns
            .lock()
            .ok()
            .and_then(|guard| guard.get(provider).copied())
            .is_some_and(|last| now_instant.saturating_duration_since(last) < FAILED_RETRY_COOLDOWN)
    }

    fn upsert_and_persist(&self, data_dir: &Path, entry: CachedProviderModels) {
        let snapshot = if let Ok(mut guard) = self.entries.lock() {
            guard.insert(entry.provider.clone(), entry);
            guard.clone()
        } else {
            return;
        };
        let payload = PersistedModelCacheFile {
            version: CACHE_SCHEMA_VERSION,
            providers: snapshot,
        };
        if let Ok(val) = serde_json::to_value(payload) {
            let _ = write_json_atomic(&data_dir.join(CACHE_FILE_NAME), &val);
        }
    }

    async fn upsert_persist_and_notify(
        &self,
        data_dir: &Path,
        entry: CachedProviderModels,
        reason: &'static str,
    ) {
        let event = ProvidersUpdatedEvent {
            provider: entry.provider.clone(),
            status: entry.status.clone(),
            model_count: entry.models.len(),
            fetched_at: entry.fetched_at.clone(),
            reason,
        };
        self.upsert_and_persist(data_dir, entry);
        let notifier = self.on_updated.lock().ok().and_then(|guard| guard.clone());
        if let Some(cb) = notifier {
            cb(event).await;
        }
    }

    /// Warms up installed and enabled background live discovery providers without blocking snapshot reads.
    pub async fn warmup(&self, data_dir: &Path, accounts: &[Value]) {
        self.refresh_stale_providers(data_dir, accounts).await;
    }

    /// Revalidates installed and enabled periodic-refresh providers whose cache entry is missing, mismatched, or stale.
    pub async fn refresh_stale_providers(&self, data_dir: &Path, accounts: &[Value]) {
        let futures = BACKGROUND_STALE_REFRESH_PROVIDERS
            .iter()
            .map(|provider| self.refresh_stale_single(data_dir, provider, accounts));
        let _ = join_all(futures).await;
    }

    async fn refresh_stale_single(&self, data_dir: &Path, provider: &str, accounts: &[Value]) {
        let disabled = read_disabled_providers(data_dir);
        if is_provider_disabled(provider, &disabled) {
            return;
        }
        let Some(lock) = self.provider_lock(provider) else {
            return;
        };
        let _guard = lock.lock().await;
        let (home_dir, env_path) = self.effective_env(data_dir);
        let Some(bin_path) =
            resolve_discovery_binary(provider, Some(&home_dir), env_path.as_deref())
        else {
            return;
        };
        let agy_env = resolve_agy_env_if_needed(provider, data_dir, &home_dir, accounts);
        let active_agy_home = agy_env.as_ref().map(|(home, _)| home.clone());
        let Some(fingerprint) = compute_fingerprint(&bin_path, active_agy_home) else {
            return;
        };
        let existing = self.get_cached(provider);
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
        let child_env = build_child_discovery_env(&home_dir, env_path.as_deref());
        let entry = run_discovery_and_build_entry(
            provider,
            &bin_path,
            fingerprint,
            &child_env,
            extra_env.as_ref(),
        )
        .await;
        if entry.status != "live" {
            if let Some(prev) = existing
                && prev.status == "live"
                && prev.fingerprint == entry.fingerprint
                && !prev.models.is_empty()
            {
                self.record_failed_revalidation(provider);
                return;
            }
        } else {
            self.clear_failed_revalidation(provider);
        }
        self.upsert_persist_and_notify(data_dir, entry, "discovery")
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

        for &provider in BACKGROUND_STALE_REFRESH_PROVIDERS {
            if is_provider_disabled(provider, &disabled) {
                continue;
            }
            if self.is_in_revalidation_cooldown(provider, now_instant) {
                continue;
            }
            let Some(bin_path) =
                resolve_discovery_binary(provider, Some(&home_dir), env_path.as_deref())
            else {
                continue;
            };
            let agy_env = resolve_agy_env_if_needed(provider, data_dir, &home_dir, accounts);
            let active_agy_home = agy_env.map(|(home, _)| home);
            let Some(fingerprint) = compute_fingerprint(&bin_path, active_agy_home) else {
                continue;
            };
            let needs_refresh = match self.get_cached(provider) {
                Some(cached) => {
                    cached.fingerprint != fingerprint
                        || is_entry_stale(
                            &cached,
                            now_utc,
                            MODEL_CACHE_TTL,
                            FAILED_RETRY_COOLDOWN,
                        )
                }
                None => true,
            };
            if !needs_refresh {
                continue;
            }
            let acquired = self
                .in_flight
                .lock()
                .map(|mut set| set.insert(provider.to_string()))
                .unwrap_or(false);
            if !acquired {
                continue;
            }
            let cache = Arc::clone(self);
            let dir = data_dir.to_path_buf();
            let accs = accounts.to_vec();
            handle.spawn(async move {
                let _guard = InFlightGuard {
                    cache: Arc::clone(&cache),
                    provider: provider.to_string(),
                };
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
        let norm = normalize_discovery_provider(provider_id);
        if !LIVE_PROVIDERS.contains(&norm.as_str()) {
            return RefreshProviderModelsResult {
                id: norm,
                models: Vec::new(),
                status: "failed".to_string(),
                error: Some("Unsupported provider".to_string()),
                fetched_at: Some(now_iso()),
            };
        }
        let Some(lock) = self.provider_lock(&norm) else {
            return RefreshProviderModelsResult {
                id: norm,
                models: Vec::new(),
                status: "failed".to_string(),
                error: Some("Unsupported provider".to_string()),
                fetched_at: Some(now_iso()),
            };
        };
        let _guard = lock.lock().await;
        let (home_dir, env_path) = self.effective_env(data_dir);
        let Some(bin_path) =
            resolve_discovery_binary(&norm, Some(&home_dir), env_path.as_deref())
        else {
            let fetched_at = now_iso();
            return RefreshProviderModelsResult {
                id: norm.clone(),
                models: Vec::new(),
                status: "failed".to_string(),
                error: Some(format!("Provider CLI '{norm}' is not installed")),
                fetched_at: Some(fetched_at),
            };
        };
        let agy_env = resolve_agy_env_if_needed(&norm, data_dir, &home_dir, accounts);
        let active_agy_home = agy_env.as_ref().map(|(home, _)| home.clone());
        let Some(fingerprint) = compute_fingerprint(&bin_path, active_agy_home) else {
            let fetched_at = now_iso();
            return RefreshProviderModelsResult {
                id: norm.clone(),
                models: Vec::new(),
                status: "failed".to_string(),
                error: Some(format!(
                    "Failed to stat provider binary {}",
                    bin_path.display()
                )),
                fetched_at: Some(fetched_at),
            };
        };
        let extra_env = agy_env.map(|(_, env)| env);
        let child_env = build_child_discovery_env(&home_dir, env_path.as_deref());
        let entry = run_discovery_and_build_entry(
            &norm,
            &bin_path,
            fingerprint,
            &child_env,
            extra_env.as_ref(),
        )
        .await;
        self.clear_failed_revalidation(&norm);
        let result = RefreshProviderModelsResult {
            id: norm,
            models: entry.models.clone(),
            status: entry.status.clone(),
            error: entry.error.clone(),
            fetched_at: entry.fetched_at.clone(),
        };
        self.upsert_persist_and_notify(data_dir, entry, "refresh")
            .await;
        result
    }

    pub(crate) async fn subscription_models(
        &self,
        data_dir: &Path,
        accounts: &[Value],
        requested_id: Option<&str>,
    ) -> Vec<SubscriptionModel> {
        let disabled = read_disabled_providers(data_dir);
        let mut profiles = Vec::new();
        for provider in ["claude", "codex"] {
            if is_provider_disabled(provider, &disabled) {
                continue;
            }
            let configured: Vec<_> = accounts
                .iter()
                .filter(|account| {
                    account["providerKind"]
                        .as_str()
                        .is_some_and(|p| normalize_discovery_provider(p) == provider)
                })
                .collect();
            let has_host_subscription = configured.iter().any(|account| {
                account["authMode"] == "subscription_cli" && account["profileIsolation"] == "host_default"
            });
            if !has_host_subscription {
                let id = format!("host:{provider}");
                if accounts.iter().all(|a| a["id"] != id) {
                    profiles.push((provider, id, None));
                }
            }
            for account in configured {
                if account["authMode"] == "subscription_cli"
                    && account["enabled"] == true
                    && account["archivedAt"].is_null()
                    && let Some(id) = account["id"].as_str()
                {
                    profiles.push((provider, id.to_owned(), Some(account)));
                }
            }
        }
        let requests = profiles
            .into_iter()
            .filter(|(_, id, _)| requested_id.is_none_or(|requested| id == requested))
            .map(|(provider, id, account)| async move {
                self.account_model_options(data_dir, account, &id, provider, requested_id.is_some())
                    .await
            });
        join_all(requests).await.into_iter().flatten().collect()
    }

    pub(crate) fn has_verified_host_codex(&self) -> bool {
        self.account_models.lock().is_ok_and(|entries| entries.get("host:codex").is_some_and(|e|
            e.provider == "codex" && e.status == "live" && !e.models.is_empty()))
    }

    pub(crate) async fn codex_account_quota(
        &self, data_dir: &Path, account: Option<&Value>,
    ) -> Option<Vec<crate::session_runner::CliRateLimitWindow>> {
        let (home, path) = self.effective_env(data_dir);
        let bin = resolve_discovery_binary("codex", Some(&home), path.as_deref())?;
        let env = subscription_child_env(data_dir, &home, path.as_deref(), "codex", account)?;
        tokio::time::timeout(DISCOVERY_TIMEOUT, async {
            let mut cmd = Command::new(bin);
            cmd.arg("app-server").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
            apply_child_discovery_env(&mut cmd, &env);
            let mut child = cmd.spawn().ok()?;
            let mut stdin = child.stdin.take()?;
            let mut lines = BufReader::new(child.stdout.take()?).lines();
            initialize_codex_metadata(&mut stdin, &mut lines, true).await.ok()?;
            stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":43,\"method\":\"account/rateLimits/read\",\"params\":{\"excludeResetCreditDetails\":true}}\n").await.ok()?;
            stdin.flush().await.ok()?;
            let reply = read_json_line_matching(&mut lines, |v| v["id"] == 43).await.ok()?;
            crate::session_runner::codex_account_quota_response(reply.get("result")?)
        }).await.ok().flatten()
    }

    async fn account_model_options(
        &self,
        data_dir: &Path,
        account: Option<&Value>,
        account_id: &str,
        provider: &str,
        revalidate: bool,
    ) -> Vec<SubscriptionModel> {
        let Some(lock) = self.provider_lock(provider) else {
            return Vec::new();
        };
        let _guard = lock.lock().await;
        let (home, path) = self.effective_env(data_dir);
        let Some(binary) = resolve_discovery_binary(provider, Some(&home), path.as_deref()) else {
            return Vec::new();
        };
        let Some(child_env) = subscription_child_env(data_dir, &home, path.as_deref(), provider, account) else {
            return Vec::new();
        };
        let Some(fingerprint) =
            compute_fingerprint(&binary, child_env.extra.values().next().cloned())
        else {
            return Vec::new();
        };
        let cached = self
            .account_models
            .lock()
            .ok()
            .and_then(|entries| entries.get(account_id).cloned())
            .filter(|entry| {
                !revalidate
                    && entry.provider == provider
                    && entry.fingerprint == fingerprint
                    && !is_entry_stale(
                        entry,
                        chrono::Utc::now(),
                        MODEL_CACHE_TTL,
                        FAILED_RETRY_COOLDOWN,
                    )
            });
        let entry = if let Some(entry) = cached {
            entry
        } else {
            let entry =
                run_discovery_and_build_entry(provider, &binary, fingerprint, &child_env, None)
                    .await;
            if let Ok(mut entries) = self.account_models.lock() {
                entries.insert(account_id.to_owned(), entry.clone());
            }
            entry
        };
        let account_label = account.and_then(|a| a["label"].as_str()).unwrap_or(provider);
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
                Some(SubscriptionModel {
                    host_default: account.is_none(),
                    account_id: account_id.to_owned(),
                    provider: provider.to_owned(),
                    model: model.to_owned(),
                    label: format!("{account_label} · {name}"),
                })
            })
            .collect()
    }

    /// Builds non-blocking `runner.providers` entries for `GET /api/snapshot` from installed binaries and cached live state.
    pub fn snapshot_providers(&self, data_dir: &Path, accounts: &[Value]) -> Vec<Value> {
        let disabled = read_disabled_providers(data_dir);
        let (home_dir, env_path) = self.effective_env(data_dir);
        let mut out = Vec::new();
        for &id in ALL_DISCOVERY_PROVIDERS {
            if is_provider_disabled(id, &disabled) {
                continue;
            }
            let Some(bin_path) =
                resolve_discovery_binary(id, Some(&home_dir), env_path.as_deref())
            else {
                continue;
            };
            let Some((display_name, reasoning_effort)) = provider_metadata(id) else {
                continue;
            };
            if !LIVE_PROVIDERS.contains(&id) {
                out.push(json!({
                    "id": id,
                    "displayName": display_name,
                    "capabilities": {
                        "reasoningEffort": reasoning_effort,
                        "discoveryStatus": "live",
                        "discoveryError": Value::Null,
                        "fetchedAt": Value::Null,
                    },
                    "models": [],
                }));
                continue;
            }
            let agy_env = resolve_agy_env_if_needed(id, data_dir, &home_dir, accounts);
            let active_agy_home = agy_env.map(|(home, _)| home);
            let current_fp = compute_fingerprint(&bin_path, active_agy_home);
            let cached = self.get_cached(id);
            let (models, status, error, fetched_at) = match (cached, current_fp) {
                (Some(entry), Some(fp)) if entry.fingerprint == fp => {
                    if entry.status == "live" {
                        (
                            entry.models,
                            "live",
                            None,
                            entry.fetched_at,
                        )
                    } else {
                        (
                            Vec::new(),
                            "failed",
                            entry.error,
                            entry.fetched_at,
                        )
                    }
                }
                _ => (Vec::new(), "pending", None, None),
            };
            out.push(json!({
                "id": id,
                "displayName": display_name,
                "capabilities": {
                    "reasoningEffort": reasoning_effort,
                    "discoveryStatus": status,
                    "discoveryError": error,
                    "fetchedAt": fetched_at,
                },
                "models": models,
            }));
        }
        out
    }
}

fn load_persisted_cache(data_dir: &Path) -> HashMap<String, CachedProviderModels> {
    let path = data_dir.join(CACHE_FILE_NAME);
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<PersistedModelCacheFile>(&raw) else {
        return HashMap::new();
    };
    if parsed.version != CACHE_SCHEMA_VERSION {
        return HashMap::new();
    }
    parsed.providers
}

fn normalize_discovery_provider(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "claude-code" => "claude".to_string(),
        "antigravity" => "agy".to_string(),
        _ => lower,
    }
}

fn provider_metadata(id: &str) -> Option<(&'static str, bool)> {
    match id {
        "claude" => Some(("Claude", true)),
        "codex" => Some(("Codex", true)),
        "agy" => Some(("Antigravity", false)),
        _ => None,
    }
}

struct ChildDiscoveryEnv {
    path: String,
    home: PathBuf,
    user: Option<String>,
    extra: BTreeMap<String, String>,
    remove: Vec<String>,
    subscription_only: bool,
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
    }
}

fn subscription_child_env(data: &Path, home: &Path, path: Option<&str>, provider: &str, account: Option<&Value>) -> Option<ChildDiscoveryEnv> {
    let isolated = account.is_some_and(|a| a["profileIsolation"] == "isolated_dir");
    let profile = account.and_then(|a| a["profileDir"].as_str()).filter(|_| isolated);
    if isolated && profile.is_none_or(|p| p.trim().is_empty()) {
        return None;
    }
    let mut env = build_child_discovery_env(home, path);
    env.extra = resolve_isolated_profile_env(data, provider, profile);
    env.subscription_only = true;
    env.remove = subscription_env_removals(provider, isolated);
    Some(env)
}

pub(crate) fn subscription_env_removals(provider: &str, isolated: bool) -> Vec<String> {
    isolated_subscription_env_removals(provider)
        .into_iter()
        .filter(|key| isolated || key != "CLAUDE_CODE_OAUTH_TOKEN")
        .collect()
}

fn apply_child_discovery_env(cmd: &mut Command, env: &ChildDiscoveryEnv) {
    cmd.envs(&env.extra);
    for key in &env.remove {
        cmd.env_remove(key);
    }
    cmd.env("PATH", &env.path).env("HOME", &env.home);
    if let Some(ref user) = env.user {
        cmd.env("USER", user);
    }
}

fn resolve_discovery_binary(
    provider: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    let env_key = format!("AFDESK_TEST_DISCOVERY_BIN_{}", provider.to_ascii_uppercase());
    if let Ok(raw) = std::env::var(&env_key) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            return p.is_file().then_some(p);
        }
    }
    probe_installed_provider_binary(provider, home_dir, env_path)
}

fn resolve_agy_env_if_needed(
    provider: &str,
    data_dir: &Path,
    home_dir: &Path,
    accounts: &[Value],
) -> Option<(String, std::collections::BTreeMap<String, String>)> {
    if provider != "agy" {
        return None;
    }
    let matched = select_active_account_for_provider(accounts, "agy", None);
    let env_agy_home = std::env::var("AGY_HOME").ok();
    let resolved =
        resolve_agy_account_env(data_dir, home_dir, env_agy_home.as_deref(), matched.as_ref());
    Some((resolved.agy_home, resolved.env))
}

fn compute_fingerprint(
    bin_path: &Path,
    active_agy_home: Option<String>,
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
    })
}

async fn run_discovery_and_build_entry(
    provider: &str,
    bin_path: &Path,
    fingerprint: BinaryFingerprint,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&std::collections::BTreeMap<String, String>>,
) -> CachedProviderModels {
    let fetched_at = now_iso();
    let res = match provider {
        "claude" => discover_claude_models(bin_path, child_env).await,
        "codex" => discover_codex_models(bin_path, child_env).await,
        "agy" => discover_agy_models(bin_path, child_env, extra_env).await,
        _ => Ok(Vec::new()),
    };
    match res {
        Ok(models) => CachedProviderModels {
            provider: provider.to_string(),
            fingerprint,
            status: "live".to_string(),
            error: None,
            fetched_at: Some(fetched_at),
            models,
        },
        Err(err) => CachedProviderModels {
            provider: provider.to_string(),
            fingerprint,
            status: "failed".to_string(),
            error: Some(err),
            fetched_at: Some(fetched_at),
            models: Vec::new(),
        },
    }
}

async fn read_stderr_string(stderr: Option<tokio::process::ChildStderr>) -> String {
    let Some(mut pipe) = stderr else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = pipe.read_to_end(&mut buf).await;
    String::from_utf8_lossy(&buf).trim().to_string()
}

async fn terminate_child(child: &mut tokio::process::Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}

async fn read_json_line_matching<F>(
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

fn non_empty_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Parses Claude `control_response` initialize payload into picker model JSON objects.
pub fn parse_claude_control_models(payload: &Value) -> Result<Vec<Value>, String> {
    let response_outer = payload
        .get("response")
        .ok_or_else(|| "Missing response object in claude control_response".to_string())?;
    if response_outer.get("subtype").and_then(Value::as_str) == Some("error") {
        let msg = non_empty_str(response_outer.get("error"))
            .unwrap_or("Claude initialize control request returned an error");
        return Err(msg.to_string());
    }
    let models_arr = response_outer
        .get("response")
        .and_then(|r| r.get("models"))
        .or_else(|| response_outer.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing models array in claude control_response".to_string())?;

    let mut out = Vec::new();
    for (idx, raw) in models_arr.iter().enumerate() {
        let Some(id) = non_empty_str(raw.get("value")) else {
            continue;
        };
        let label = non_empty_str(raw.get("displayName")).unwrap_or(id);
        let efforts: Vec<String> = raw
            .get("supportedEffortLevels")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| non_empty_str(Some(v)).map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let default_effort = if efforts.iter().any(|e| e == "medium") {
            Some("medium".to_string())
        } else {
            efforts.first().cloned()
        };
        let is_default = idx == 0 || id == "default";

        let mut obj = Map::new();
        obj.insert("id".to_string(), Value::String(id.to_string()));
        if let Some(resolved) = non_empty_str(raw.get("resolvedModel"))
            && resolved != id
        {
            obj.insert("resolvedId".to_string(), Value::String(resolved.to_string()));
        }
        obj.insert("label".to_string(), Value::String(label.to_string()));
        if let Some(desc) = non_empty_str(raw.get("description")) {
            obj.insert("description".to_string(), Value::String(desc.to_string()));
        }
        obj.insert(
            "efforts".to_string(),
            Value::Array(efforts.into_iter().map(Value::String).collect()),
        );
        obj.insert(
            "defaultEffort".to_string(),
            default_effort.map(Value::String).unwrap_or(Value::Null),
        );
        obj.insert("isDefault".to_string(), Value::Bool(is_default));
        out.push(Value::Object(obj));
    }

    if out.is_empty() {
        return Err("Claude initialize returned zero usable models".to_string());
    }
    Ok(out)
}

async fn discover_claude_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
) -> Result<Vec<Value>, String> {
    if child_env.subscription_only {
        let mut status = Command::new(bin_path);
        status
            .args(["auth", "status"])
            .stdin(Stdio::null())
            .kill_on_drop(true);
        apply_child_discovery_env(&mut status, child_env);
        let output = tokio::time::timeout(DISCOVERY_TIMEOUT, status.output())
            .await
            .map_err(|_| "Subscription status timed out".to_string())?
            .map_err(|error| error.to_string())?;
        let auth: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        if !output.status.success()
            || auth["loggedIn"] != true
            || auth["authMethod"] != "claude.ai"
            || !matches!(
                auth["subscriptionType"].as_str(),
                Some("pro" | "max" | "team" | "enterprise")
            )
        {
            return Err("No active Claude subscription login".to_string());
        }
    }
    let mut cmd = Command::new(bin_path);
    cmd.args([
        "--print",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--setting-sources",
        "",
        "--no-session-persistence",
        "--tools",
        "",
        "--strict-mcp-config",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    apply_child_discovery_env(&mut cmd, child_env);

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to spawn {}: {err}", bin_path.display()))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Failed to open stdin for claude discovery".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to open stdout for claude discovery".to_string())?;
    let stderr_task = tokio::spawn(read_stderr_string(child.stderr.take()));

    let outcome = tokio::time::timeout(DISCOVERY_TIMEOUT, async {
        let init_req = r#"{"type":"control_request","request_id":"req_1","request":{"subtype":"initialize"}}"#;
        stdin
            .write_all(format!("{init_req}\n").as_bytes())
            .await
            .map_err(|err| format!("Failed writing claude initialize request: {err}"))?;
        stdin
            .flush()
            .await
            .map_err(|err| format!("Failed flushing claude initialize request: {err}"))?;

        let mut lines = BufReader::new(stdout).lines();
        let response = read_json_line_matching(&mut lines, |val| {
            val.get("type").and_then(Value::as_str) == Some("control_response")
        })
        .await?;
        parse_claude_control_models(&response)
    })
    .await;

    drop(stdin);
    terminate_child(&mut child).await;
    let stderr = stderr_task.await.unwrap_or_default();

    match outcome {
        Ok(Ok(models)) => Ok(models),
        Ok(Err(err)) => Err(if stderr.is_empty() {
            err
        } else {
            format!("{err}: {stderr}")
        }),
        Err(_) => Err("Timed out discovering claude models".to_string()),
    }
}

/// Parses one Codex `model/list` JSON-RPC result page into picker model JSON objects and optional `nextCursor`.
pub fn parse_codex_model_list_page(result: &Value) -> Result<(Vec<Value>, Option<String>), String> {
    let items = result
        .get("data")
        .or_else(|| result.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing data array in codex model/list response".to_string())?;

    let mut out = Vec::new();
    for raw in items {
        if raw.get("hidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(model_id) = non_empty_str(raw.get("model")) else {
            continue;
        };
        let label = non_empty_str(raw.get("displayName")).unwrap_or(model_id);
        let efforts: Vec<String> = raw
            .get("supportedReasoningEfforts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        non_empty_str(entry.get("reasoningEffort"))
                            .or_else(|| non_empty_str(Some(entry)))
                            .map(ToString::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let default_effort = non_empty_str(raw.get("defaultReasoningEffort"))
            .map(ToString::to_string)
            .or_else(|| efforts.first().cloned());
        let is_default = raw
            .get("isDefault")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let mut obj = Map::new();
        obj.insert("id".to_string(), Value::String(model_id.to_string()));
        obj.insert("label".to_string(), Value::String(label.to_string()));
        if let Some(desc) = non_empty_str(raw.get("description")) {
            obj.insert("description".to_string(), Value::String(desc.to_string()));
        }
        obj.insert(
            "efforts".to_string(),
            Value::Array(efforts.into_iter().map(Value::String).collect()),
        );
        obj.insert(
            "defaultEffort".to_string(),
            default_effort.map(Value::String).unwrap_or(Value::Null),
        );
        obj.insert("isDefault".to_string(), Value::Bool(is_default));
        out.push(Value::Object(obj));
    }

    let next_cursor = non_empty_str(result.get("nextCursor")).map(ToString::to_string);
    Ok((out, next_cursor))
}

async fn initialize_codex_metadata(
    stdin: &mut tokio::process::ChildStdin,
    lines: &mut tokio::io::Lines<BufReader<ChildStdout>>,
    subscription_only: bool,
) -> Result<(), String> {
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"af-desk\",\"version\":\"0.1\"}}}\n")
        .await.map_err(|e| e.to_string())?;
    stdin.flush().await.map_err(|e| e.to_string())?;
    let init = read_json_line_matching(lines, |v| v["id"] == 1).await?;
    if let Some(error) = init.get("error") {
        return Err(non_empty_str(error.get("message")).unwrap_or("Codex initialize failed").to_owned());
    }
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n").await.map_err(|e| e.to_string())?;
    if subscription_only {
        stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":42,\"method\":\"account/read\",\"params\":{\"refreshToken\":false}}\n").await.map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        let response = read_json_line_matching(lines, |v| v["id"] == 42).await?;
        let a = &response["result"]["account"];
        if a["type"] != "chatgpt" || !non_empty_str(a.get("planType")).is_some_and(|p| !matches!(p, "free" | "unknown")) {
            return Err("No active ChatGPT subscription login".to_owned());
        }
    }
    Ok(())
}

async fn discover_codex_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
) -> Result<Vec<Value>, String> {
    let mut cmd = Command::new(bin_path);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_child_discovery_env(&mut cmd, child_env);

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to spawn {}: {err}", bin_path.display()))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Failed to open stdin for codex discovery".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to open stdout for codex discovery".to_string())?;
    let stderr_task = tokio::spawn(read_stderr_string(child.stderr.take()));

    let outcome = tokio::time::timeout(DISCOVERY_TIMEOUT, async {
        let mut lines = BufReader::new(stdout).lines();
        initialize_codex_metadata(&mut stdin, &mut lines, child_env.subscription_only).await?;
        let mut all_models = Vec::new();
        let mut cursor: Option<String> = None;
        for page in 0..CODEX_MAX_PAGES {
            let req_id = (page as i64) + 2;
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let list_req = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "model/list",
                "params": params,
            });
            stdin
                .write_all(format!("{list_req}\n").as_bytes())
                .await
                .map_err(|err| format!("Failed writing codex model/list request: {err}"))?;
            stdin
                .flush()
                .await
                .map_err(|err| format!("Failed flushing codex model/list request: {err}"))?;

            let resp = read_json_line_matching(&mut lines, |val| {
                val.get("id").and_then(Value::as_i64) == Some(req_id)
            })
            .await?;
            if let Some(err_obj) = resp.get("error") {
                let msg = non_empty_str(err_obj.get("message"))
                    .unwrap_or("Codex model/list failed");
                return Err(msg.to_string());
            }
            let result = resp
                .get("result")
                .ok_or_else(|| "Missing result in codex model/list response".to_string())?;
            let (page_models, next_cursor) = parse_codex_model_list_page(result)?;
            all_models.extend(page_models);
            match next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }

        if all_models.is_empty() {
            return Err("Codex model/list returned zero usable models".to_string());
        }
        Ok(all_models)
    })
    .await;

    drop(stdin);
    terminate_child(&mut child).await;
    let stderr = stderr_task.await.unwrap_or_default();

    match outcome {
        Ok(Ok(models)) => Ok(models),
        Ok(Err(err)) => Err(if stderr.is_empty() {
            err
        } else {
            format!("{err}: {stderr}")
        }),
        Err(_) => Err("Timed out discovering codex models".to_string()),
    }
}

/// Parses `agy models` stdout tab-separated lines into picker model JSON objects.
pub fn parse_agy_models_output(stdout: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((raw_id, raw_label)) = trimmed.split_once('\t') else {
            continue;
        };
        let id = raw_id.trim();
        if id.is_empty() {
            continue;
        }
        let label = {
            let candidate = raw_label.trim();
            if candidate.is_empty() { id } else { candidate }
        };
        let is_default = out.is_empty();
        out.push(json!({
            "id": id,
            "label": label,
            "efforts": [],
            "defaultEffort": Value::Null,
            "isDefault": is_default,
        }));
    }
    if out.is_empty() {
        return Err("agy models returned zero usable models".to_string());
    }
    Ok(out)
}

async fn discover_agy_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<Vec<Value>, String> {
    let mut cmd = Command::new(bin_path);
    cmd.arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_child_discovery_env(&mut cmd, child_env);
    if let Some(env_map) = extra_env {
        for (k, v) in env_map {
            cmd.env(k, v);
        }
    }

    let child = cmd
        .spawn()
        .map_err(|err| format!("Failed to spawn {}: {err}", bin_path.display()))?;
    let output = tokio::time::timeout(DISCOVERY_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| "Timed out discovering agy models".to_string())?
        .map_err(|err| format!("Failed waiting for agy models: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("agy models exited with status {:?}", output.status.code())
        } else {
            detail.to_string()
        });
    }
    parse_agy_models_output(&stdout)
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
        };
        let make = |status: &str, fetched_at: Option<&str>| CachedProviderModels {
            provider: "agy".to_string(),
            fingerprint: fp.clone(),
            status: status.to_string(),
            error: None,
            fetched_at: fetched_at.map(ToString::to_string),
            models: vec![json!({ "id": "gemini-4-neon-high" })],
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
                "#!/bin/sh\necho x >> '{}'\nread -r state < '{}'\nif [ \"$state\" = \"fail\" ]; then echo 'agy transient' >&2; exit 1; fi\nif [ \"$state\" = \"v2\" ]; then printf 'gemini-5-pro-xhigh\\tGemini 5 Pro (XHigh)\\n'; exit 0; fi\nprintf 'gemini-4-neon-high\\tGemini 4 Neon (High)\\n'\n",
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
        assert_eq!(agy_before["capabilities"]["reasoningEffort"], false);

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
        let agy_invocations = fs::read_to_string(&agy_count)
            .expect("agy count")
            .lines()
            .count();
        assert_eq!(agy_invocations, 1);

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
        let claude_pending = pending.iter().find(|p| p["id"] == "claude").expect("claude");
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
        let claude_live = snap.iter().find(|p| p["id"] == "claude").expect("claude live");
        assert_eq!(claude_live["capabilities"]["discoveryStatus"], "live");
        assert_eq!(claude_live["models"][0]["resolvedId"], "claude-live-1");

        let codex_live = snap.iter().find(|p| p["id"] == "codex").expect("codex live");
        assert_eq!(codex_live["capabilities"]["discoveryStatus"], "live");
        assert_eq!(codex_live["models"].as_array().expect("models").len(), 2);
        assert_eq!(codex_live["models"][1]["id"], "gpt-live-2");

        let agy_pending = snap.iter().find(|p| p["id"] == "agy").expect("agy pending");
        assert_eq!(agy_pending["capabilities"]["discoveryStatus"], "pending");

        let manual_agy = reloaded.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(manual_agy.status, "live");
        assert_eq!(manual_agy.models[0]["id"], "agy-live-1");

        let snap_after_manual = reloaded.snapshot_providers(&data_dir, &[]);
        let agy_live = snap_after_manual
            .iter()
            .find(|p| p["id"] == "agy")
            .expect("agy live");
        assert_eq!(agy_live["capabilities"]["discoveryStatus"], "live");
        assert_eq!(agy_live["models"][0]["id"], "agy-live-1");

        write_exec(&bin_dir.join("agy"), "#!/bin/sh\necho 'auth error' >&2\nexit 1\n");
        let refreshed = reloaded.refresh_provider(&data_dir, "agy", &[]).await;
        assert_eq!(refreshed.status, "failed");
        assert!(refreshed.models.is_empty());
        assert!(
            refreshed
                .error
                .as_deref()
                .unwrap_or("")
                .contains("auth error")
        );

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
        assert!(super::BACKGROUND_STALE_REFRESH_PROVIDERS.contains(&"claude"));
        assert!(super::BACKGROUND_STALE_REFRESH_PROVIDERS.contains(&"codex"));
        assert!(!super::BACKGROUND_STALE_REFRESH_PROVIDERS.contains(&"agy"));

        let root = temp_dir("stale-excludes-agy");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");

        let claude_log = root.join("claude.count");
        let codex_log = root.join("codex.count");
        let agy_log = root.join("agy.count");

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
                "#!/bin/sh\necho 1 >> '{}'\nprintf 'agy-live-1\\tAGY Live One\\n'\n",
                agy_log.display()
            ),
        );

        let cache = Arc::new(ModelDiscoveryCache::new_with_env(
            Some(&data_dir),
            Some(home_dir.clone()),
            Some(bin_dir.display().to_string()),
        ));
        cache.warmup(&data_dir, &[]).await;
        assert_eq!(
            fs::read_to_string(&claude_log).expect("claude log").lines().count(),
            1
        );
        assert_eq!(
            fs::read_to_string(&codex_log).expect("codex log").lines().count(),
            1
        );
        assert!(!agy_log.exists());

        cache.refresh_stale_providers(&data_dir, &[]).await;
        assert!(!agy_log.exists());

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
        assert_eq!(
            fs::read_to_string(&agy_log).expect("agy log").lines().count(),
            1
        );

        let _ = fs::remove_dir_all(&root);
    }
}
