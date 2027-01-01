use std::cmp::Ordering;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use af_protocol::provider_cli_update::ProviderCliUpdateCheckStatus;
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use http::header::HOST;
use http::{Method, Request};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::watch;
use url::Url;

use crate::provider_update::registry::InstalledCliTarget;
use crate::provider_update::version::{
    ParsedCliVersion, compare_cli_versions, is_version_compatible, parse_release_tag_version,
    parse_strict_cli_version,
};
use crate::providers::OfficialVersionSource;
use crate::publish_credential::strip_publish_credential_env;
use crate::setup_status::SetupProbeEnv;

pub const DEFAULT_LOOKUP_SUCCESS_TTL_MS: i64 = 15 * 60 * 1000;
pub const DEFAULT_LOOKUP_FAILURE_BACKOFF_BASE_MS: i64 = 60 * 1000;
pub const DEFAULT_LOOKUP_FAILURE_BACKOFF_MAX_MS: i64 = 15 * 60 * 1000;
const MAX_REGISTRY_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const HTTP_LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
const ALLOWED_PRODUCTION_HOSTS: &[&str] = &["registry.npmjs.org", "api.github.com"];

pub trait LookupClock: Send + Sync {
    fn now_mono_ms(&self) -> i64;
    fn now_rfc3339(&self) -> String;
}

static PROCESS_MONO_EPOCH: OnceLock<Instant> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
static TEST_ALLOW_CLI_CHECK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(any(test, feature = "test-support"))]
pub fn set_test_allow_cli_check(allow: bool) {
    TEST_ALLOW_CLI_CHECK.store(allow, AtomicOrdering::SeqCst);
}

#[cfg(any(test, feature = "test-support"))]
fn is_test_cli_check_allowed() -> bool {
    TEST_ALLOW_CLI_CHECK.load(AtomicOrdering::SeqCst)
}

#[cfg(not(any(test, feature = "test-support")))]
fn is_test_cli_check_allowed() -> bool {
    false
}

#[derive(Debug, Default)]
pub struct SystemLookupClock;

impl LookupClock for SystemLookupClock {
    fn now_mono_ms(&self) -> i64 {
        let epoch = PROCESS_MONO_EPOCH.get_or_init(Instant::now);
        Instant::now()
            .saturating_duration_since(*epoch)
            .as_millis()
            .min(i64::MAX as u128) as i64
    }

    fn now_rfc3339(&self) -> String {
        Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
    }
}

#[derive(Debug)]
pub struct ManualLookupClock {
    wall_ms: AtomicI64,
    mono_ms: AtomicI64,
}

impl ManualLookupClock {
    pub fn new(initial_ms: i64) -> Self {
        Self {
            wall_ms: AtomicI64::new(initial_ms),
            mono_ms: AtomicI64::new(0),
        }
    }

    pub fn advance_ms(&self, delta_ms: i64) {
        self.wall_ms.fetch_add(delta_ms, AtomicOrdering::SeqCst);
        self.mono_ms
            .fetch_add(delta_ms.max(0), AtomicOrdering::SeqCst);
    }
}

impl LookupClock for ManualLookupClock {
    fn now_mono_ms(&self) -> i64 {
        self.mono_ms.load(AtomicOrdering::SeqCst)
    }

    fn now_rfc3339(&self) -> String {
        let ms = self.wall_ms.load(AtomicOrdering::SeqCst);
        Utc.timestamp_millis_opt(ms)
            .single()
            .unwrap_or_else(Utc::now)
            .to_rfc3339_opts(SecondsFormat::Secs, true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LookupCacheConfig {
    pub success_ttl_ms: i64,
    pub failure_backoff_base_ms: i64,
    pub failure_backoff_max_ms: i64,
}

impl Default for LookupCacheConfig {
    fn default() -> Self {
        Self {
            success_ttl_ms: DEFAULT_LOOKUP_SUCCESS_TTL_MS,
            failure_backoff_base_ms: DEFAULT_LOOKUP_FAILURE_BACKOFF_BASE_MS,
            failure_backoff_max_ms: DEFAULT_LOOKUP_FAILURE_BACKOFF_MAX_MS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRegistryOverride {
    pub base_url: String,
    pub enable_unmapped_provider_endpoint: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestVersionSnapshot {
    pub provider_id: String,
    pub installed: bool,
    pub executable_path: Option<String>,
    pub install_method: Option<String>,
    pub install_method_supported: bool,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub is_stable: bool,
    pub compatible: bool,
    pub new_version_available: Option<bool>,
    pub latest_published_at: Option<String>,
    pub checked_at: Option<String>,
    pub check_status: ProviderCliUpdateCheckStatus,
    pub source_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LookupCacheKey {
    pub host_id: String,
    pub executable_path: String,
    pub channel: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteReleaseMetadata {
    pub latest_version: Option<String>,
    pub latest_published_at: Option<String>,
    pub is_stable: bool,
    pub compatible: bool,
    pub checked_at: String,
    pub error: Option<String>,
}

impl RemoteReleaseMetadata {
    fn unavailable(checked_at: String, error: impl Into<String>) -> Self {
        Self {
            latest_version: None,
            latest_published_at: None,
            is_stable: false,
            compatible: false,
            checked_at,
            error: Some(error.into()),
        }
    }

    fn is_success(&self) -> bool {
        self.error.is_none() && self.latest_version.is_some()
    }
}

#[derive(Debug, Clone)]
struct CachedRemoteLookup {
    result: RemoteReleaseMetadata,
    expires_at_ms: i64,
    consecutive_failures: u32,
}

#[derive(Default)]
struct LookupCacheState {
    entries: HashMap<LookupCacheKey, CachedRemoteLookup>,
    in_flight: HashMap<LookupCacheKey, watch::Receiver<Option<RemoteReleaseMetadata>>>,
}

pub struct OfficialLookupCache {
    state: Mutex<LookupCacheState>,
    config: Mutex<LookupCacheConfig>,
    clock: Mutex<Arc<dyn LookupClock>>,
}

impl Default for OfficialLookupCache {
    fn default() -> Self {
        Self::new()
    }
}

impl OfficialLookupCache {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(LookupCacheState::default()),
            config: Mutex::new(LookupCacheConfig::default()),
            clock: Mutex::new(Arc::new(SystemLookupClock)),
        }
    }

    pub fn set_config(&self, config: LookupCacheConfig) {
        *self
            .config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = config;
    }

    pub fn set_clock(&self, clock: Arc<dyn LookupClock>) {
        *self
            .clock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = clock;
    }

    pub fn clear(&self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.entries.clear();
    }

    pub fn invalidate_executable(&self, executable_path: &str) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .entries
            .retain(|key, _| key.executable_path != executable_path);
    }

    fn current_clock(&self) -> Arc<dyn LookupClock> {
        Arc::clone(
            &self
                .clock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub(crate) fn clock_mono_ms(&self) -> i64 {
        self.current_clock().now_mono_ms()
    }

    pub(crate) fn clock_rfc3339(&self) -> String {
        self.current_clock().now_rfc3339()
    }

    fn current_config(&self) -> LookupCacheConfig {
        *self
            .config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn get_cached_only(&self, key: &LookupCacheKey) -> Option<RemoteReleaseMetadata> {
        let now_ms = self.current_clock().now_mono_ms();
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .entries
            .get(key)
            .filter(|entry| now_ms < entry.expires_at_ms)
            .map(|entry| entry.result.clone())
    }

    pub async fn get_or_fetch<F, Fut>(
        self: &Arc<Self>,
        key: LookupCacheKey,
        fetcher: F,
    ) -> RemoteReleaseMetadata
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = RemoteReleaseMetadata>,
    {
        loop {
            let now_ms = self.current_clock().now_mono_ms();
            let action = {
                let mut guard = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(entry) = guard.entries.get(&key)
                    && now_ms < entry.expires_at_ms
                {
                    LookupAction::Hit(entry.result.clone())
                } else if let Some(rx) = guard.in_flight.get(&key) {
                    LookupAction::Wait(rx.clone())
                } else {
                    let (tx, rx) = watch::channel(None);
                    guard.in_flight.insert(key.clone(), rx);
                    LookupAction::Lead(tx)
                }
            };

            match action {
                LookupAction::Hit(cached) => return cached,
                LookupAction::Wait(mut rx) => {
                    if let Some(res) = rx.borrow().clone() {
                        return res;
                    }
                    if rx.changed().await.is_ok()
                        && let Some(res) = rx.borrow().clone()
                    {
                        return res;
                    }
                }
                LookupAction::Lead(tx) => {
                    let mut guard = InFlightCleanupGuard {
                        cache: Arc::clone(self),
                        key: key.clone(),
                        active: true,
                    };
                    let result = fetcher().await;
                    let finished_ms = self.current_clock().now_mono_ms();
                    let cfg = self.current_config();
                    {
                        let mut state = self
                            .state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.in_flight.remove(&key);
                        let prev_failures = state
                            .entries
                            .get(&key)
                            .map(|entry| entry.consecutive_failures)
                            .unwrap_or(0);
                        let (expires_at_ms, consecutive_failures) = if result.is_success() {
                            (finished_ms.saturating_add(cfg.success_ttl_ms), 0)
                        } else {
                            let failures = prev_failures.saturating_add(1);
                            let shift = failures.saturating_sub(1).min(10);
                            let backoff = cfg
                                .failure_backoff_base_ms
                                .saturating_mul(1_i64 << shift)
                                .min(cfg.failure_backoff_max_ms);
                            (finished_ms.saturating_add(backoff), failures)
                        };
                        state.entries.insert(
                            key.clone(),
                            CachedRemoteLookup {
                                result: result.clone(),
                                expires_at_ms,
                                consecutive_failures,
                            },
                        );
                    }
                    guard.active = false;
                    let _ = tx.send(Some(result.clone()));
                    return result;
                }
            }
        }
    }
}

enum LookupAction {
    Hit(RemoteReleaseMetadata),
    Wait(watch::Receiver<Option<RemoteReleaseMetadata>>),
    Lead(watch::Sender<Option<RemoteReleaseMetadata>>),
}

struct InFlightCleanupGuard {
    cache: Arc<OfficialLookupCache>,
    key: LookupCacheKey,
    active: bool,
}

impl Drop for InFlightCleanupGuard {
    fn drop(&mut self) {
        if self.active {
            let mut guard = self
                .cache
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.in_flight.remove(&self.key);
        }
    }
}

pub fn is_loopback_http_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let bare = host.trim_matches(['[', ']']);
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    bare.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

pub fn is_allowed_official_https_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    ALLOWED_PRODUCTION_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

fn should_allow_live_network(probe_env: &SetupProbeEnv) -> bool {
    if !probe_env.use_enriched_home_dirs {
        return false;
    }
    if std::env::var("AFDESK_TEST").is_ok() || std::env::var("AFDESK_ISOLATED_BIN_DIR").is_ok() {
        return false;
    }
    if std::env::var("AFDESK_UPDATE_CHECK")
        .ok()
        .is_some_and(|val| val.trim() == "0")
    {
        return false;
    }
    true
}

#[cfg(any(test, feature = "test-support"))]
fn env_test_registry_override() -> Option<TestRegistryOverride> {
    let raw = std::env::var("AFDESK_PROVIDER_UPDATE_TEST_REGISTRY_URL").ok()?;
    let trimmed = raw.trim();
    if !is_loopback_http_url(trimmed) {
        return None;
    }
    let enable_unmapped = std::env::var("AFDESK_PROVIDER_UPDATE_TEST_ENABLE_UNMAPPED")
        .ok()
        .is_some_and(|v| matches!(v.trim(), "1" | "true"));
    Some(TestRegistryOverride {
        base_url: trimmed.trim_end_matches('/').to_string(),
        enable_unmapped_provider_endpoint: enable_unmapped,
    })
}

#[cfg(not(any(test, feature = "test-support")))]
fn env_test_registry_override() -> Option<TestRegistryOverride> {
    None
}

pub fn resolve_snapshot_from_remote(
    provider_id: &str,
    target: &InstalledCliTarget,
    current_version: Option<String>,
    remote: Option<RemoteReleaseMetadata>,
) -> LatestVersionSnapshot {
    let Some(meta) = remote else {
        let status = if !target.install_method_supported {
            ProviderCliUpdateCheckStatus::UnsupportedInstallMethod
        } else {
            ProviderCliUpdateCheckStatus::Unavailable
        };
        return LatestVersionSnapshot {
            provider_id: provider_id.to_string(),
            installed: true,
            executable_path: Some(target.canonical_path_str.clone()),
            install_method: Some(target.install_method.as_str().to_string()),
            install_method_supported: target.install_method_supported,
            current_version,
            latest_version: None,
            is_stable: false,
            compatible: false,
            new_version_available: None,
            latest_published_at: None,
            checked_at: None,
            check_status: status,
            source_error: None,
        };
    };

    if meta.error.is_some() || !meta.is_stable || !meta.compatible {
        let status = if !target.install_method_supported {
            ProviderCliUpdateCheckStatus::UnsupportedInstallMethod
        } else {
            ProviderCliUpdateCheckStatus::Unavailable
        };
        let lookup_attempted = !matches!(
            meta.error.as_deref(),
            Some("live_network_disabled" | "no_official_version_source")
        );
        return LatestVersionSnapshot {
            provider_id: provider_id.to_string(),
            installed: true,
            executable_path: Some(target.canonical_path_str.clone()),
            install_method: Some(target.install_method.as_str().to_string()),
            install_method_supported: target.install_method_supported,
            current_version,
            latest_version: None,
            is_stable: meta.is_stable,
            compatible: meta.compatible,
            new_version_available: None,
            latest_published_at: None,
            checked_at: lookup_attempted.then_some(meta.checked_at),
            check_status: status,
            source_error: meta.error,
        };
    }

    let Some(latest_ver) = meta.latest_version else {
        let status = if !target.install_method_supported {
            ProviderCliUpdateCheckStatus::UnsupportedInstallMethod
        } else {
            ProviderCliUpdateCheckStatus::Unavailable
        };
        return LatestVersionSnapshot {
            provider_id: provider_id.to_string(),
            installed: true,
            executable_path: Some(target.canonical_path_str.clone()),
            install_method: Some(target.install_method.as_str().to_string()),
            install_method_supported: target.install_method_supported,
            current_version,
            latest_version: None,
            is_stable: false,
            compatible: false,
            new_version_available: None,
            latest_published_at: None,
            checked_at: Some(meta.checked_at),
            check_status: status,
            source_error: Some("missing_latest_version".to_string()),
        };
    };

    let new_version_available = current_version
        .as_deref()
        .and_then(|cur| compare_cli_versions(cur, &latest_ver))
        .map(|ord| ord == Ordering::Less);

    let check_status = if !target.install_method_supported {
        ProviderCliUpdateCheckStatus::UnsupportedInstallMethod
    } else {
        match new_version_available {
            Some(true) => ProviderCliUpdateCheckStatus::UpdateAvailable,
            Some(false) => ProviderCliUpdateCheckStatus::UpToDate,
            None => ProviderCliUpdateCheckStatus::Unavailable,
        }
    };

    LatestVersionSnapshot {
        provider_id: provider_id.to_string(),
        installed: true,
        executable_path: Some(target.canonical_path_str.clone()),
        install_method: Some(target.install_method.as_str().to_string()),
        install_method_supported: target.install_method_supported,
        current_version,
        latest_version: Some(latest_ver),
        is_stable: true,
        compatible: true,
        new_version_available,
        latest_published_at: meta.latest_published_at,
        checked_at: Some(meta.checked_at),
        check_status,
        source_error: None,
    }
}

pub async fn fetch_official_release_metadata(
    provider_id: &str,
    target: &InstalledCliTarget,
    probe_env: &SetupProbeEnv,
    test_override: Option<&TestRegistryOverride>,
    clock: &dyn LookupClock,
) -> RemoteReleaseMetadata {
    let checked_at = clock.now_rfc3339();
    let effective_override = test_override
        .cloned()
        .or_else(env_test_registry_override)
        .filter(|ov| is_loopback_http_url(&ov.base_url));

    let cli_check_allowed = matches!(
        target.version_source,
        OfficialVersionSource::CliCheckJson { .. }
    ) && is_test_cli_check_allowed();
    if effective_override.is_none() && !cli_check_allowed && !should_allow_live_network(probe_env) {
        return RemoteReleaseMetadata::unavailable(checked_at, "live_network_disabled");
    }

    match target.version_source {
        OfficialVersionSource::None => {
            if let Some(ov) = effective_override.as_ref()
                && ov.enable_unmapped_provider_endpoint
            {
                let url = format!("{}/provider/{provider_id}/latest", ov.base_url);
                return fetch_and_validate_generic_provider(&url, target, true, checked_at).await;
            }
            RemoteReleaseMetadata::unavailable(checked_at, "no_official_version_source")
        }
        OfficialVersionSource::NpmRegistry {
            package,
            github_release_repo,
        } => {
            let (npm_url, loopback) = match effective_override.as_ref() {
                Some(ov) => (format!("{}/npm/{package}/latest", ov.base_url), true),
                None => (
                    format!("https://registry.npmjs.org/{package}/latest"),
                    false,
                ),
            };
            let gh_url =
                github_release_repo.map(|(owner, repo, _)| match effective_override.as_ref() {
                    Some(ov) => format!("{}/github/{owner}/{repo}/releases/latest", ov.base_url),
                    None => format!("https://api.github.com/repos/{owner}/{repo}/releases/latest"),
                });
            let (npm_res, gh_res) = match gh_url.as_deref() {
                Some(url) => {
                    let (a, b) = tokio::join!(
                        fetch_json_url(&npm_url, loopback),
                        fetch_json_url(url, loopback)
                    );
                    (a, Some(b))
                }
                None => (fetch_json_url(&npm_url, loopback).await, None),
            };
            let body = match npm_res {
                Ok(val) => val,
                Err(err) => return RemoteReleaseMetadata::unavailable(checked_at, err),
            };
            let mut parsed =
                match validate_npm_payload(&body, package, target, loopback, &checked_at) {
                    Ok(meta) => meta,
                    Err(err_meta) => return err_meta,
                };
            if parsed.latest_published_at.is_none()
                && let Some((owner, repo, prefixes)) = github_release_repo
                && let Some(expected_ver) = parsed.latest_version.as_deref()
                && let Some(Ok(gh_body)) = gh_res
                && let Ok(gh_meta) = validate_github_payload(
                    &gh_body,
                    owner,
                    repo,
                    prefixes,
                    target,
                    loopback,
                    &checked_at,
                )
                && gh_meta.latest_version.as_deref() == Some(expected_ver)
            {
                parsed.latest_published_at = gh_meta.latest_published_at;
            }
            parsed
        }
        OfficialVersionSource::GithubReleases {
            owner,
            repo,
            tag_prefixes,
        } => {
            let (gh_url, loopback) = match effective_override.as_ref() {
                Some(ov) => (
                    format!("{}/github/{owner}/{repo}/releases/latest", ov.base_url),
                    true,
                ),
                None => (
                    format!("https://api.github.com/repos/{owner}/{repo}/releases/latest"),
                    false,
                ),
            };
            let body = match fetch_json_url(&gh_url, loopback).await {
                Ok(val) => val,
                Err(err) => return RemoteReleaseMetadata::unavailable(checked_at, err),
            };
            match validate_github_payload(
                &body,
                owner,
                repo,
                tag_prefixes,
                target,
                loopback,
                &checked_at,
            ) {
                Ok(meta) => meta,
                Err(err_meta) => err_meta,
            }
        }
        OfficialVersionSource::CliCheckJson { argv } => {
            if let Some(ov) = effective_override.as_ref()
                && ov.enable_unmapped_provider_endpoint
            {
                let url = format!("{}/provider/{provider_id}/latest", ov.base_url);
                return fetch_and_validate_generic_provider(&url, target, true, checked_at).await;
            }
            fetch_cli_check_json(
                target,
                argv,
                probe_env,
                probe_env.command_timeout.min(HTTP_LOOKUP_TIMEOUT),
                checked_at,
            )
            .await
        }
    }
}

async fn fetch_cli_check_json(
    target: &InstalledCliTarget,
    argv: &[&str],
    probe_env: &SetupProbeEnv,
    timeout: Duration,
    checked_at: String,
) -> RemoteReleaseMetadata {
    let mut cmd = crate::git_env::command_tokio_without_git_env(&target.resolved_path);
    if crate::providers::drivers::isolated_bin_dir_from_env().is_some() {
        crate::providers::drivers::apply_isolated_env_clear(&mut cmd);
    }
    strip_publish_credential_env(&mut cmd);
    crate::providers::drivers::strip_parent_session_env(&mut cmd);
    cmd.args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .env("PATH", probe_env.effective_search_path())
        .env("HOME", &probe_env.home)
        .envs(crate::setup_status::VERSION_MANAGER_OFFLINE_ENV);
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => return RemoteReleaseMetadata::unavailable(checked_at, "cli_check_spawn_failed"),
    };
    let child_pgid = child.id();
    let reap_grace = crate::cli_turn_types::pgid_reap_grace_duration();
    let mut pgid_guard = crate::process_group::ProcessGroupGuard::new(child_pgid, reap_grace);
    let mut stdout = match child.stdout.take() {
        Some(out) => out,
        None => {
            let _ = child.kill().await;
            crate::process_group::reap_child_process_group(child_pgid, reap_grace).await;
            pgid_guard.disarm();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return RemoteReleaseMetadata::unavailable(checked_at, "cli_check_failed");
        }
    };
    let read_result = tokio::time::timeout(timeout, async {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stdout.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len().saturating_add(n) > MAX_REGISTRY_RESPONSE_BYTES {
                        return Err("cli_check_output_too_large");
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                Err(_) => return Err("cli_check_read_failed"),
            }
        }
        let status = child.wait().await.map_err(|_| "cli_check_failed")?;
        if !status.success() {
            return Err("cli_check_failed");
        }
        Ok(buf)
    })
    .await;
    let body = match read_result {
        Ok(Ok(bytes)) => {
            pgid_guard.disarm();
            bytes
        }
        Ok(Err(code)) => {
            let _ = child.kill().await;
            crate::process_group::reap_child_process_group(child_pgid, reap_grace).await;
            pgid_guard.disarm();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return RemoteReleaseMetadata::unavailable(checked_at, code);
        }
        Err(_) => {
            let _ = child.kill().await;
            crate::process_group::reap_child_process_group(child_pgid, reap_grace).await;
            pgid_guard.disarm();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return RemoteReleaseMetadata::unavailable(checked_at, "cli_check_timeout");
        }
    };
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(val) => val,
        Err(_) => return RemoteReleaseMetadata::unavailable(checked_at, "invalid_registry_json"),
    };
    match validate_cli_check_payload(&payload, target, &checked_at) {
        Ok(meta) => meta,
        Err(err_meta) => err_meta,
    }
}

fn validate_cli_check_payload(
    payload: &Value,
    target: &InstalledCliTarget,
    checked_at: &str,
) -> Result<RemoteReleaseMetadata, RemoteReleaseMetadata> {
    let obj = payload.as_object().ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_registry_json")
    })?;
    let raw_ver = obj
        .get("latestVersion")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            RemoteReleaseMetadata::unavailable(checked_at.to_string(), "missing_latest_version")
        })?;
    let parsed = parse_strict_cli_version(raw_ver).ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_semver")
    })?;
    check_release_compatibility_and_stability(&parsed, payload, target, checked_at)?;
    let published_raw = obj
        .get("publishedAt")
        .or_else(|| obj.get("published_at"))
        .and_then(Value::as_str);
    let latest_published_at = match published_raw {
        Some(raw) => Some(parse_rfc3339_utc(raw).ok_or_else(|| {
            RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_published_at")
        })?),
        None => None,
    };
    Ok(RemoteReleaseMetadata {
        latest_version: Some(parsed.canonical()),
        latest_published_at,
        is_stable: true,
        compatible: true,
        checked_at: checked_at.to_string(),
        error: None,
    })
}

fn parse_rfc3339_utc(raw: &str) -> Option<String> {
    let parsed = DateTime::parse_from_rfc3339(raw.trim()).ok()?;
    Some(
        parsed
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Secs, true),
    )
}

fn check_release_compatibility_and_stability(
    parsed: &ParsedCliVersion,
    payload: &Value,
    target: &InstalledCliTarget,
    checked_at: &str,
) -> Result<(), RemoteReleaseMetadata> {
    if payload.get("signatureValid").and_then(Value::as_bool) == Some(false) {
        return Err(RemoteReleaseMetadata::unavailable(
            checked_at.to_string(),
            "metadata_integrity_failed",
        ));
    }
    if payload.get("draft").and_then(Value::as_bool) == Some(true) {
        return Err(RemoteReleaseMetadata::unavailable(
            checked_at.to_string(),
            "draft_release_rejected",
        ));
    }
    let is_pre =
        parsed.is_prerelease() || payload.get("prerelease").and_then(Value::as_bool) == Some(true);
    if target.channel == "stable" && is_pre {
        return Err(RemoteReleaseMetadata {
            latest_version: None,
            latest_published_at: None,
            is_stable: false,
            compatible: true,
            checked_at: checked_at.to_string(),
            error: Some("prerelease_not_eligible".to_string()),
        });
    }
    let explicit_incompat = payload.get("compatible").and_then(Value::as_bool) == Some(false);
    let range_compat = is_version_compatible(
        parsed,
        target.min_compatible_version,
        target.max_compatible_major,
    );
    if explicit_incompat || !range_compat {
        return Err(RemoteReleaseMetadata {
            latest_version: None,
            latest_published_at: None,
            is_stable: !is_pre,
            compatible: false,
            checked_at: checked_at.to_string(),
            error: Some("incompatible_release".to_string()),
        });
    }
    Ok(())
}

fn validate_npm_payload(
    payload: &Value,
    expected_package: &str,
    target: &InstalledCliTarget,
    loopback: bool,
    checked_at: &str,
) -> Result<RemoteReleaseMetadata, RemoteReleaseMetadata> {
    let obj = payload.as_object().ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_registry_json")
    })?;
    let pkg_name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if pkg_name != expected_package {
        return Err(RemoteReleaseMetadata::unavailable(
            checked_at.to_string(),
            "source_package_mismatch",
        ));
    }
    let raw_version = obj.get("version").and_then(Value::as_str).ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "missing_version")
    })?;
    let parsed = parse_strict_cli_version(raw_version).ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_semver")
    })?;

    let dist = obj.get("dist").and_then(Value::as_object).ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "missing_dist_metadata")
    })?;
    let integrity = dist
        .get("integrity")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let valid_integrity = (integrity.starts_with("sha512-")
        || integrity.starts_with("sha256-")
        || integrity.starts_with("sha1-"))
        && integrity.len() > 16;
    if !valid_integrity {
        return Err(RemoteReleaseMetadata::unavailable(
            checked_at.to_string(),
            "invalid_integrity_digest",
        ));
    }
    if let Some(tarball) = dist.get("tarball").and_then(Value::as_str) {
        let valid_origin = if loopback {
            is_loopback_http_url(tarball) || is_allowed_official_https_url(tarball)
        } else {
            Url::parse(tarball).ok().is_some_and(|u| {
                u.scheme() == "https"
                    && u.host_str()
                        .is_some_and(|h| h.eq_ignore_ascii_case("registry.npmjs.org"))
            })
        };
        if !valid_origin {
            return Err(RemoteReleaseMetadata::unavailable(
                checked_at.to_string(),
                "untrusted_tarball_origin",
            ));
        }
    }
    if let Some(sigs) = dist.get("signatures") {
        let Some(arr) = sigs.as_array() else {
            return Err(RemoteReleaseMetadata::unavailable(
                checked_at.to_string(),
                "metadata_integrity_failed",
            ));
        };
        if arr.is_empty()
            || !arr.iter().all(|entry| {
                entry
                    .get("keyid")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
                    && entry
                        .get("sig")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.trim().is_empty())
            })
        {
            return Err(RemoteReleaseMetadata::unavailable(
                checked_at.to_string(),
                "metadata_integrity_failed",
            ));
        }
    }

    check_release_compatibility_and_stability(&parsed, payload, target, checked_at)?;

    let published_raw = obj
        .get("publishedAt")
        .or_else(|| obj.get("published_at"))
        .and_then(Value::as_str)
        .or_else(|| {
            obj.get("time")
                .and_then(Value::as_object)
                .and_then(|t| t.get(raw_version))
                .and_then(Value::as_str)
        });
    let latest_published_at = match published_raw {
        Some(raw) => Some(parse_rfc3339_utc(raw).ok_or_else(|| {
            RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_published_at")
        })?),
        None => None,
    };

    Ok(RemoteReleaseMetadata {
        latest_version: Some(parsed.canonical()),
        latest_published_at,
        is_stable: true,
        compatible: true,
        checked_at: checked_at.to_string(),
        error: None,
    })
}

fn validate_github_payload(
    payload: &Value,
    owner: &str,
    repo: &str,
    tag_prefixes: &[&str],
    target: &InstalledCliTarget,
    loopback: bool,
    checked_at: &str,
) -> Result<RemoteReleaseMetadata, RemoteReleaseMetadata> {
    let obj = payload.as_object().ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_registry_json")
    })?;
    if let Some(html_url) = obj.get("html_url").and_then(Value::as_str) {
        let expected_prefix = format!("https://github.com/{owner}/{repo}/");
        let valid_origin =
            html_url.starts_with(&expected_prefix) || (loopback && is_loopback_http_url(html_url));
        if !valid_origin {
            return Err(RemoteReleaseMetadata::unavailable(
                checked_at.to_string(),
                "source_repository_mismatch",
            ));
        }
    }
    let raw_tag = obj
        .get("tag_name")
        .or_else(|| obj.get("version"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            RemoteReleaseMetadata::unavailable(checked_at.to_string(), "missing_tag_name")
        })?;
    let parsed = parse_release_tag_version(raw_tag, tag_prefixes).ok_or_else(|| {
        RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_release_tag")
    })?;

    check_release_compatibility_and_stability(&parsed, payload, target, checked_at)?;

    let published_raw = obj
        .get("published_at")
        .or_else(|| obj.get("publishedAt"))
        .and_then(Value::as_str);
    let latest_published_at = match published_raw {
        Some(raw) => Some(parse_rfc3339_utc(raw).ok_or_else(|| {
            RemoteReleaseMetadata::unavailable(checked_at.to_string(), "invalid_published_at")
        })?),
        None => None,
    };

    Ok(RemoteReleaseMetadata {
        latest_version: Some(parsed.canonical()),
        latest_published_at,
        is_stable: true,
        compatible: true,
        checked_at: checked_at.to_string(),
        error: None,
    })
}

async fn fetch_and_validate_generic_provider(
    url: &str,
    target: &InstalledCliTarget,
    loopback: bool,
    checked_at: String,
) -> RemoteReleaseMetadata {
    let payload = match fetch_json_url(url, loopback).await {
        Ok(val) => val,
        Err(err) => return RemoteReleaseMetadata::unavailable(checked_at, err),
    };
    let Some(obj) = payload.as_object() else {
        return RemoteReleaseMetadata::unavailable(checked_at, "invalid_registry_json");
    };
    let Some(raw_ver) = obj
        .get("version")
        .or_else(|| obj.get("tag_name"))
        .and_then(Value::as_str)
    else {
        return RemoteReleaseMetadata::unavailable(checked_at, "missing_version");
    };
    let Some(parsed) = parse_strict_cli_version(raw_ver) else {
        return RemoteReleaseMetadata::unavailable(checked_at, "invalid_semver");
    };
    if let Err(err_meta) =
        check_release_compatibility_and_stability(&parsed, &payload, target, &checked_at)
    {
        return err_meta;
    }
    let published_raw = obj
        .get("publishedAt")
        .or_else(|| obj.get("published_at"))
        .and_then(Value::as_str);
    let latest_published_at = match published_raw {
        Some(raw) => match parse_rfc3339_utc(raw) {
            Some(ts) => Some(ts),
            None => return RemoteReleaseMetadata::unavailable(checked_at, "invalid_published_at"),
        },
        None => None,
    };
    RemoteReleaseMetadata {
        latest_version: Some(parsed.canonical()),
        latest_published_at,
        is_stable: true,
        compatible: true,
        checked_at,
        error: None,
    }
}

async fn fetch_json_url(url: &str, loopback: bool) -> Result<Value, String> {
    if loopback {
        fetch_loopback_http_json(url).await
    } else {
        fetch_official_https_json(url).await
    }
}

async fn fetch_loopback_http_json(url: &str) -> Result<Value, String> {
    if !is_loopback_http_url(url) {
        return Err("disallowed_registry_host".to_string());
    }
    let parsed = Url::parse(url).map_err(|_| "invalid_registry_url".to_string())?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "missing_registry_host".to_string())?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| "missing_registry_port".to_string())?;
    let host_owned = host.trim_matches(['[', ']']).to_string();
    let host_header = if parsed.port().is_some() {
        format!("{host}:{port}")
    } else {
        host.to_string()
    };
    let target_uri = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };

    let bytes = tokio::time::timeout(HTTP_LOOKUP_TIMEOUT, async {
        let stream = TcpStream::connect((host_owned.as_str(), port))
            .await
            .map_err(|_| "registry_connect_failed".to_string())?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|_| "registry_handshake_failed".to_string())?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let req = Request::builder()
            .method(Method::GET)
            .uri(if target_uri.is_empty() {
                "/"
            } else {
                target_uri.as_str()
            })
            .header(HOST, &host_header)
            .header("accept", "application/json")
            .header("user-agent", "AgentFlow-Desk/1.0")
            .body(Full::new(Bytes::new()))
            .map_err(|_| "registry_request_build_failed".to_string())?;
        let resp = sender
            .send_request(req)
            .await
            .map_err(|_| "registry_request_failed".to_string())?;
        if !resp.status().is_success() {
            return Err(format!("registry_http_{}", resp.status().as_u16()));
        }
        let limited = Limited::new(resp.into_body(), MAX_REGISTRY_RESPONSE_BYTES);
        let body = limited
            .collect()
            .await
            .map_err(|_| "registry_body_read_failed".to_string())?
            .to_bytes();
        Ok::<Bytes, String>(body)
    })
    .await
    .map_err(|_| "registry_timeout".to_string())??;

    serde_json::from_slice(&bytes).map_err(|_| "invalid_registry_json".to_string())
}

async fn fetch_official_https_json(url: &str) -> Result<Value, String> {
    if !is_allowed_official_https_url(url) {
        return Err("disallowed_registry_host".to_string());
    }
    let mut cmd = Command::new("curl");
    cmd.env_clear();
    strip_publish_credential_env(&mut cmd);
    af_vault::scrub_vault_env_std(cmd.as_std_mut());
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "NO_PROXY",
        "no_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
    ] {
        if let Ok(val) = std::env::var(key)
            && !val.trim().is_empty()
        {
            cmd.env(key, val);
        }
    }
    cmd.env("PATH", "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin")
        .args([
            "--silent",
            "--show-error",
            "--fail",
            "--proto",
            "=https",
            "--max-redirs",
            "0",
            "--connect-timeout",
            "5",
            "--max-time",
            "10",
            "-H",
            "Accept: application/json",
            "-H",
            "User-Agent: AgentFlow-Desk/1.0",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|_| "registry_client_spawn_failed".to_string())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "registry_stdout_unavailable".to_string())?;

    let read_res = tokio::time::timeout(HTTP_LOOKUP_TIMEOUT, async {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = stdout
                .read(&mut chunk)
                .await
                .map_err(|_| "registry_read_failed".to_string())?;
            if n == 0 {
                break;
            }
            if buf.len().saturating_add(n) > MAX_REGISTRY_RESPONSE_BYTES {
                return Err("registry_body_too_large".to_string());
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let status = child
            .wait()
            .await
            .map_err(|_| "registry_wait_failed".to_string())?;
        if !status.success() {
            return Err("registry_fetch_failed".to_string());
        }
        Ok::<Vec<u8>, String>(buf)
    })
    .await
    .map_err(|_| "registry_timeout".to_string())??;

    serde_json::from_slice(&read_res).map_err(|_| "invalid_registry_json".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    fn sample_target(source: OfficialVersionSource) -> InstalledCliTarget {
        InstalledCliTarget {
            raw_path: PathBuf::from("/tmp/bin/codex"),
            normalized_raw_path: PathBuf::from("/tmp/bin/codex"),
            resolved_path: PathBuf::from("/tmp/bin/codex"),
            canonical_path_str: "/tmp/bin/codex".to_string(),
            install_method: crate::providers::CliInstallMethod::Npm,
            install_method_supported: true,
            channel: "stable",
            update_argv: &["update"],
            version_source: source,
            min_compatible_version: Some("0.1.0"),
            max_compatible_major: Some(1),
        }
    }

    #[test]
    fn host_allowlist_blocks_arbitrary_urls_and_non_https() {
        assert!(is_allowed_official_https_url(
            "https://registry.npmjs.org/@openai/codex/latest"
        ));
        assert!(is_allowed_official_https_url(
            "https://api.github.com/repos/anthropics/claude-code/releases/latest"
        ));
        assert!(!is_allowed_official_https_url(
            "http://registry.npmjs.org/@openai/codex/latest"
        ));
        assert!(!is_allowed_official_https_url(
            "https://evil.example.com/@openai/codex/latest"
        ));
        assert!(!is_allowed_official_https_url(
            "https://user:pass@registry.npmjs.org/@openai/codex/latest"
        ));
        assert!(is_loopback_http_url(
            "http://127.0.0.1:43210/npm/@openai/codex"
        ));
        assert!(!is_loopback_http_url("http://169.254.169.254/latest"));
    }

    #[tokio::test]
    async fn singleflight_deduplicates_concurrent_lookups_and_enforces_ttl_and_backoff() {
        let clock = Arc::new(ManualLookupClock::new(1_700_000_000_000));
        let cache = Arc::new(OfficialLookupCache::new());
        cache.set_clock(clock.clone());
        cache.set_config(LookupCacheConfig {
            success_ttl_ms: 10_000,
            failure_backoff_base_ms: 5_000,
            failure_backoff_max_ms: 20_000,
        });

        let key = LookupCacheKey {
            host_id: "local".to_string(),
            executable_path: "/tmp/bin/codex".to_string(),
            channel: "stable".to_string(),
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let cache_c = Arc::clone(&cache);
            let key_c = key.clone();
            let calls_c = Arc::clone(&calls);
            let clock_c = Arc::clone(&clock);
            handles.push(tokio::spawn(async move {
                cache_c
                    .get_or_fetch(key_c, || {
                        let calls_i = Arc::clone(&calls_c);
                        let clock_i = Arc::clone(&clock_c);
                        async move {
                            calls_i.fetch_add(1, AtomicOrdering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(40)).await;
                            RemoteReleaseMetadata {
                                latest_version: Some("0.180.0".to_string()),
                                latest_published_at: Some("2026-12-19T00:00:00Z".to_string()),
                                is_stable: true,
                                compatible: true,
                                checked_at: clock_i.now_rfc3339(),
                                error: None,
                            }
                        }
                    })
                    .await
            }));
        }
        for handle in handles {
            let res = handle.await.expect("join");
            assert_eq!(res.latest_version.as_deref(), Some("0.180.0"));
        }
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);

        clock.advance_ms(9_999);
        let cached = cache
            .get_or_fetch(key.clone(), || async {
                calls.fetch_add(1, AtomicOrdering::SeqCst);
                unreachable!("must hit cache before ttl expiry");
            })
            .await;
        assert_eq!(cached.latest_version.as_deref(), Some("0.180.0"));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);

        clock.advance_ms(1);
        let failed = cache
            .get_or_fetch(key.clone(), || {
                let calls_i = Arc::clone(&calls);
                let clock_i = Arc::clone(&clock);
                async move {
                    calls_i.fetch_add(1, AtomicOrdering::SeqCst);
                    RemoteReleaseMetadata::unavailable(clock_i.now_rfc3339(), "offline")
                }
            })
            .await;
        assert_eq!(failed.error.as_deref(), Some("offline"));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 2);

        clock.advance_ms(4_999);
        let still_backed_off = cache
            .get_or_fetch(key.clone(), || async {
                calls.fetch_add(1, AtomicOrdering::SeqCst);
                unreachable!("must honor failure backoff");
            })
            .await;
        assert_eq!(still_backed_off.error.as_deref(), Some("offline"));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 2);

        clock.advance_ms(1);
        let recovered = cache
            .get_or_fetch(key, || {
                let calls_i = Arc::clone(&calls);
                let clock_i = Arc::clone(&clock);
                async move {
                    calls_i.fetch_add(1, AtomicOrdering::SeqCst);
                    RemoteReleaseMetadata {
                        latest_version: Some("0.181.0".to_string()),
                        latest_published_at: Some("2026-12-20T00:00:00Z".to_string()),
                        is_stable: true,
                        compatible: true,
                        checked_at: clock_i.now_rfc3339(),
                        error: None,
                    }
                }
            })
            .await;
        assert_eq!(recovered.latest_version.as_deref(), Some("0.181.0"));
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 3);
    }

    #[test]
    fn npm_and_github_payload_validators_reject_tampered_prerelease_and_incompatible() {
        let target = sample_target(OfficialVersionSource::NpmRegistry {
            package: "@openai/codex",
            github_release_repo: None,
        });
        let wrong_pkg = serde_json::json!({
            "name": "@evil/codex",
            "version": "0.180.0",
            "dist": { "integrity": "sha512-0123456789abcdef0123456789" }
        });
        assert_eq!(
            validate_npm_payload(
                &wrong_pkg,
                "@openai/codex",
                &target,
                false,
                "2026-12-20T00:00:00Z"
            )
            .unwrap_err()
            .error
            .as_deref(),
            Some("source_package_mismatch")
        );

        let bad_sig = serde_json::json!({
            "name": "@openai/codex",
            "version": "0.180.0",
            "dist": {
                "integrity": "sha512-0123456789abcdef0123456789",
                "signatures": []
            }
        });
        assert_eq!(
            validate_npm_payload(
                &bad_sig,
                "@openai/codex",
                &target,
                false,
                "2026-12-20T00:00:00Z"
            )
            .unwrap_err()
            .error
            .as_deref(),
            Some("metadata_integrity_failed")
        );

        let prerelease = serde_json::json!({
            "tag_name": "rust-v0.180.0-alpha.1",
            "published_at": "2026-12-19T00:00:00Z",
            "prerelease": true,
            "draft": false
        });
        assert_eq!(
            validate_github_payload(
                &prerelease,
                "openai",
                "codex",
                &["rust-v", "v"],
                &target,
                false,
                "2026-12-20T00:00:00Z"
            )
            .unwrap_err()
            .error
            .as_deref(),
            Some("prerelease_not_eligible")
        );

        let incompatible_major = serde_json::json!({
            "tag_name": "rust-v2.0.0",
            "published_at": "2026-12-19T00:00:00Z",
            "prerelease": false,
            "draft": false
        });
        assert_eq!(
            validate_github_payload(
                &incompatible_major,
                "openai",
                "codex",
                &["rust-v", "v"],
                &target,
                false,
                "2026-12-20T00:00:00Z"
            )
            .unwrap_err()
            .error
            .as_deref(),
            Some("incompatible_release")
        );
    }

    #[tokio::test]
    async fn cli_check_json_handles_valid_failure_malformed_and_timeout_closed() {
        let dir = std::env::temp_dir().join(format!("af-cli-check-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let bin = dir.join("fake-cli");
        let write_script = |body: &str| {
            std::fs::write(&bin, body).expect("write script");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
                    .expect("chmod");
            }
        };
        let mut target = sample_target(OfficialVersionSource::CliCheckJson {
            argv: &["update", "--check", "--json"],
        });
        target.resolved_path = bin.clone();
        target.canonical_path_str = bin.display().to_string();
        let probe_env =
            SetupProbeEnv::for_isolated_path(dir.clone(), dir.clone(), Duration::from_secs(5));
        target.max_compatible_major = None;

        write_script(
            "#!/bin/sh\nprintf '{\"currentVersion\":\"2.0.30\",\"latestVersion\":\"2.0.31\",\"updateAvailable\":true}\\n'\n",
        );
        let ok = fetch_cli_check_json(
            &target,
            &["update", "--check", "--json"],
            &probe_env,
            Duration::from_secs(5),
            "2027-01-02T00:00:00Z".to_string(),
        )
        .await;
        assert!(ok.error.is_none(), "{ok:?}");
        assert_eq!(ok.latest_version.as_deref(), Some("2.0.31"));
        let snap =
            resolve_snapshot_from_remote("grok", &target, Some("2.0.30".to_string()), Some(ok));
        assert_eq!(
            snap.check_status,
            ProviderCliUpdateCheckStatus::UpdateAvailable
        );
        assert_eq!(snap.new_version_available, Some(true));

        write_script("#!/bin/sh\necho 'not json'\n");
        let bad_json = fetch_cli_check_json(
            &target,
            &["update", "--check", "--json"],
            &probe_env,
            Duration::from_secs(5),
            "2027-01-02T00:00:00Z".to_string(),
        )
        .await;
        assert_eq!(bad_json.error.as_deref(), Some("invalid_registry_json"));
        let snap_bad = resolve_snapshot_from_remote(
            "grok",
            &target,
            Some("2.0.30".to_string()),
            Some(bad_json),
        );
        assert_eq!(
            snap_bad.check_status,
            ProviderCliUpdateCheckStatus::Unavailable
        );
        assert_eq!(snap_bad.new_version_available, None);

        write_script("#!/bin/sh\necho 'secret=sk-1234567890' >&2\nexit 1\n");
        let failed = fetch_cli_check_json(
            &target,
            &["update", "--check", "--json"],
            &probe_env,
            Duration::from_secs(5),
            "2027-01-02T00:00:00Z".to_string(),
        )
        .await;
        assert_eq!(failed.error.as_deref(), Some("cli_check_failed"));

        write_script("#!/bin/sh\nprintf '{\"currentVersion\":\"2.0.30\"}\\n'\n");
        let missing = fetch_cli_check_json(
            &target,
            &["update", "--check", "--json"],
            &probe_env,
            Duration::from_secs(5),
            "2027-01-02T00:00:00Z".to_string(),
        )
        .await;
        assert_eq!(missing.error.as_deref(), Some("missing_latest_version"));

        write_script("#!/bin/sh\n/bin/sleep 5\n");
        let timed_out = fetch_cli_check_json(
            &target,
            &["update", "--check", "--json"],
            &probe_env,
            Duration::from_millis(120),
            "2027-01-02T00:00:00Z".to_string(),
        )
        .await;
        assert_eq!(timed_out.error.as_deref(), Some("cli_check_timeout"));
        let snap_timeout = resolve_snapshot_from_remote(
            "grok",
            &target,
            Some("2.0.30".to_string()),
            Some(timed_out),
        );
        assert_eq!(
            snap_timeout.check_status,
            ProviderCliUpdateCheckStatus::Unavailable
        );
        assert_eq!(snap_timeout.new_version_available, None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
